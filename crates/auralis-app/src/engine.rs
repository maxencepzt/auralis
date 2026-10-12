//! Analysis thread: drains everything the capture ring buffer holds as soon as it arrives,
//! runs every analysis and publishes a snapshot (triple buffer) plus spectrogram columns
//! (ring buffer) for the UI.

use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use auralis_audio::NewStream;
use auralis_dsp::level::{MeanSquare, SILENCE_DB, peak};
use auralis_dsp::loudness::Loudness;
use auralis_dsp::pitch::{Algorithm, Pitch, PitchDetector, harmonic_levels};
use auralis_dsp::scope::{Trigger, WaveStats, resample_window, trigger_start, wave_stats};
use auralis_dsp::spectrogram::{ColumnMapper, FreqScale};
use auralis_dsp::spectrum::{
    Averager, FLOOR_DB, LogResampler, OctaveSmoother, PeakHold, SpectrumAnalyzer, apply_slope_db,
    power_to_db,
};
use auralis_dsp::stereo::{BandSplitter, StereoMeter, mid_side};
use auralis_dsp::window::WindowKind;
use triple_buffer::{Output, TripleBuffer};

use crate::recorder::Recorder;

/// Largest block processed at once, and the spectrogram column step unit (5.3 ms at 48 kHz).
pub const HOP: usize = 256;
/// The spectrum is recomputed as soon as this many new frames have arrived.
const SPECTRUM_MIN_FRAMES: u32 = 128;
/// Spectrum averaging rises this fast whatever the averaging setting (fast attack).
const AVERAGING_ATTACK_S: f32 = 0.01;
const RMS_TIME_CONSTANT_S: f32 = 0.3;
/// Correlation / balance / width integration.
const STEREO_TIME_CONSTANT_S: f32 = 0.4;
/// A sample at or above this magnitude counts as clipping.
const CLIP_LEVEL: f32 = 0.999;
const MAX_FFT: usize = 16_384;

/// Display points of the spectrum curves, log-spaced from [`F_MIN`] to [`F_MAX`].
pub const SPECTRUM_POINTS: usize = 1024;
pub const F_MIN: f32 = 20.0;
pub const F_MAX: f32 = 20_000.0;

pub const SPECTROGRAM_ROWS: usize = 512;
/// 60 s of columns at ~94 columns/s, under the 8192 texture limit.
pub const SPECTROGRAM_CAPACITY: u32 = 6000;
const COLUMN_RATE_TARGET: f32 = 90.0;
/// Slow fall so start-up transients and old notes don't stay on screen forever.
const PEAK_RELEASE_DB_PER_S: f32 = 6.0;
const PITCH_EVERY_FRAMES: u32 = 512;
const HARMONICS_EVERY_FRAMES: u32 = 2048;
/// Spectrum used for the tuner's harmonic levels (5.9 Hz bins at 48 kHz).
const HARMONICS_FFT: usize = 8192;

/// Points of each oscilloscope trace in the snapshot.
pub const SCOPE_POINTS: usize = 2048;
pub const SCOPE_DIVISIONS_X: f32 = 10.0;
pub const SCOPE_DIVISIONS_Y: f32 = 8.0;
/// Harmonics H1..H16 shown by the tuner.
pub const HARMONICS: usize = 16;
/// Loudness history: 60 s at 10 points per second, oldest first.
pub const LOUDNESS_HISTORY: usize = 600;
pub const LOUDNESS_HISTORY_HZ: f32 = 10.0;
/// Latest L/R sample pairs for the goniometer.
pub const GONIO_POINTS: usize = 4096;
/// Stereo analysis bands: lows < 200 Hz, mids 200 Hz – 4 kHz, highs > 4 kHz.
pub const BAND_EDGES_HZ: [f32; 2] = [200.0, 4000.0];

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PitchRange {
    #[default]
    Auto,
    /// 30 to 500 Hz.
    Bass,
    /// 80 to 4000 Hz.
    Lead,
}

impl PitchRange {
    pub fn hz(self) -> (f32, f32) {
        match self {
            PitchRange::Auto => (30.0, 4000.0),
            PitchRange::Bass => (30.0, 500.0),
            PitchRange::Lead => (80.0, 4000.0),
        }
    }
}

/// Shared pitch detection (spectrum label, scope trigger, tuner).
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Default)]
#[serde(default)]
pub struct PitchSettings {
    pub algorithm: Algorithm,
    pub range: PitchRange,
    /// `Sum` (L+R), `Left` or `Right`.
    pub channel: ChannelMode,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(default)]
pub struct ScopeSettings {
    pub trigger: Trigger,
    /// Trigger level, linear (−1..1).
    pub level: f32,
    pub ms_per_div: f32,
}

impl Default for ScopeSettings {
    fn default() -> Self {
        Self {
            trigger: Trigger::Note,
            level: 0.0,
            ms_per_div: 2.0,
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ChannelMode {
    /// Average of the L and R power spectra.
    #[default]
    Sum,
    Left,
    Right,
    Mid,
    Side,
}

/// Settings the analysis thread needs; anything purely visual stays in the UI.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(default)]
pub struct AnalysisSettings {
    pub fft_size: usize,
    pub window: WindowKind,
    /// Octave fraction N for 1/N-octave smoothing, `None` = off.
    #[serde(with = "smoothing_as_number")]
    pub smoothing: Option<f32>,
    pub slope_db_per_oct: f32,
    pub channel: ChannelMode,
    pub averaging_ms: f32,
    pub peak_hold: bool,
    pub spectrogram_scale: FreqScale,
    /// Combine 16384 / 4096 / 1024-point FFTs (fine lows, fast highs) instead of `fft_size`.
    pub multi_resolution: bool,
    pub pitch: PitchSettings,
    pub scope: ScopeSettings,
}

impl Default for AnalysisSettings {
    fn default() -> Self {
        Self {
            fft_size: 4096,
            window: WindowKind::Hann,
            smoothing: Some(12.0),
            slope_db_per_oct: 4.5,
            channel: ChannelMode::Sum,
            averaging_ms: 100.0,
            peak_hold: true,
            spectrogram_scale: FreqScale::Log,
            multi_resolution: true,
            pitch: PitchSettings::default(),
            scope: ScopeSettings::default(),
        }
    }
}

pub enum Command {
    Settings(AnalysisSettings),
    ResetPeaks,
    /// Restart integrated loudness, LRA, true peak max and clip counters.
    ResetLoudness,
    /// Write the last 30 s to a WAV file; the result comes back on `Engine::saved`.
    SaveRecording,
}

/// Latest analysis results. Plain data, overwritten in place (no allocation per hop).
#[derive(Clone, Copy, Debug)]
pub struct Snapshot {
    /// Linear sample peak per channel since the UI last read a snapshot.
    pub peak: [f32; 2],
    /// Linear RMS per channel, 300 ms integration.
    pub rms: [f32; 2],
    /// Estimated capture time of the newest analysed sample.
    pub captured_at: Option<Instant>,
    /// Capture to callback delay reported by the driver.
    pub driver_latency_ms: f32,
    pub sample_rate: u32,
    /// Spectrum in dB at [`SPECTRUM_POINTS`] log-spaced frequencies.
    pub spectrum: [f32; SPECTRUM_POINTS],
    pub spectrum_peak: [f32; SPECTRUM_POINTS],
    /// Spectrum of the comparison input ("Entrée 2"), same processing as `spectrum`.
    pub spectrum_compare: [f32; SPECTRUM_POINTS],
    pub compare_active: bool,
    /// Shared pitch detector output, whatever its clarity.
    pub pitch: Option<Pitch>,
    /// Harmonic levels in dB (H1 first) of the detected pitch.
    pub harmonics_db: [f32; HARMONICS],
    /// Oscilloscope window for L and R, [`SCOPE_POINTS`] samples over 10 divisions.
    pub scope: [[f32; SCOPE_POINTS]; 2],
    /// False when the trigger found nothing and the window free-runs.
    pub scope_triggered: bool,
    pub scope_stats: [WaveStats; 2],
    /// Linear sample peak since the last read and 300 ms RMS of Mid and Side.
    pub mid_side_peak: [f32; 2],
    pub mid_side_rms: [f32; 2],
    /// Clip events (entries into |x| ≥ 0.999) per channel since the last loudness reset.
    pub clips: [u32; 2],
    /// LUFS; `None` while gated out or not measured yet.
    pub momentary_lufs: Option<f32>,
    pub short_term_lufs: Option<f32>,
    pub integrated_lufs: Option<f32>,
    pub integrated_s: f32,
    pub loudness_range_lu: Option<f32>,
    pub true_peak_max_db: f32,
    /// Momentary and short-term LUFS history, oldest first, `f32::NAN` where unmeasured.
    pub loudness_history: [[f32; LOUDNESS_HISTORY]; 2],
    /// Whole-signal correlation, balance and width (see `auralis_dsp::stereo`).
    pub correlation: f32,
    pub balance: f32,
    pub width: f32,
    /// Per band (lows, mids, highs).
    pub band_correlation: [f32; 3],
    pub band_width: [f32; 3],
    /// Latest L/R pairs, oldest first.
    pub gonio: [[f32; 2]; GONIO_POINTS],
    /// Bumped whenever previously sent spectrogram columns become invalid.
    pub spectrogram_generation: u32,
    pub columns_per_s: f32,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            peak: [0.0; 2],
            rms: [0.0; 2],
            captured_at: None,
            driver_latency_ms: 0.0,
            sample_rate: 48_000,
            spectrum: [FLOOR_DB; SPECTRUM_POINTS],
            spectrum_peak: [FLOOR_DB; SPECTRUM_POINTS],
            spectrum_compare: [FLOOR_DB; SPECTRUM_POINTS],
            compare_active: false,
            pitch: None,
            harmonics_db: [FLOOR_DB; HARMONICS],
            scope: [[0.0; SCOPE_POINTS]; 2],
            scope_triggered: false,
            scope_stats: [WaveStats::default(); 2],
            mid_side_peak: [0.0; 2],
            mid_side_rms: [0.0; 2],
            clips: [0; 2],
            momentary_lufs: None,
            short_term_lufs: None,
            integrated_lufs: None,
            integrated_s: 0.0,
            loudness_range_lu: None,
            true_peak_max_db: SILENCE_DB,
            loudness_history: [[f32::NAN; LOUDNESS_HISTORY]; 2],
            correlation: 0.0,
            balance: 0.0,
            width: 0.0,
            band_correlation: [0.0; 3],
            band_width: [0.0; 3],
            gonio: [[0.0; 2]; GONIO_POINTS],
            spectrogram_generation: 0,
            columns_per_s: COLUMN_RATE_TARGET,
        }
    }
}

pub struct Engine {
    pub snapshots: Output<Snapshot>,
    /// Spectrogram columns of [`SPECTROGRAM_ROWS`] dB values, oldest first.
    pub columns: rtrb::Consumer<f32>,
    pub commands: mpsc::Sender<Command>,
    /// Results of `Command::SaveRecording`.
    pub saved: mpsc::Receiver<crate::recorder::SaveResult>,
}

pub fn spawn(streams: Receiver<NewStream>, settings: AnalysisSettings) -> std::io::Result<Engine> {
    let (mut input, snapshots) = TripleBuffer::new(&Snapshot::default()).split();
    let (mut column_tx, columns) = rtrb::RingBuffer::new(SPECTROGRAM_ROWS * 64);
    let (commands, command_rx) = mpsc::channel();
    let (saved_tx, saved) = mpsc::channel();
    thread::Builder::new()
        .name("auralis-analysis".into())
        .spawn(move || {
            let mut settings = settings;
            let mut current: Option<NewStream> = None;
            let mut channel = [[0f32; HOP]; 2];
            let mut ms = [MeanSquare::new(RMS_TIME_CONSTANT_S, 48_000.0); 2];
            let mut peak_acc = [0f32; 2];
            let mut history = History::default();
            let mut spectrum = Spectrum::new(settings, 48_000, true);
            // Comparison input ("Entrée 2"): its own history and spectrum, no spectrogram.
            let mut compare: Option<Spectrum> = None;
            let mut history_b = History::default();
            let mut channel_b = [[0f32; HOP]; 2];
            let mut recorder = Recorder::new(48_000);
            let mut pitch = PitchStage::new(settings.pitch, 48_000);
            let mut scope = ScopeStage::new(settings.scope);
            let mut levels = LevelsStage::new(48_000);
            let mut stereo = StereoStage::new(48_000);
            let mut generation = 0;
            loop {
                for cmd in command_rx.try_iter() {
                    match cmd {
                        Command::Settings(new) if new != settings => {
                            // Old columns stay valid unless their rows mean something else now.
                            if (new.fft_size, new.spectrogram_scale)
                                != (settings.fft_size, settings.spectrogram_scale)
                            {
                                generation += 1;
                            }
                            let rate = spectrum.sample_rate;
                            if spectrum_part(&new) != spectrum_part(&settings) {
                                spectrum = Spectrum::new(new, rate, true);
                                if compare.is_some() {
                                    compare = Some(Spectrum::new(new, rate, false));
                                }
                            }
                            if new.pitch != settings.pitch {
                                pitch = PitchStage::new(new.pitch, rate);
                            }
                            scope.settings = new.scope;
                            settings = new;
                        }
                        Command::Settings(_) => {}
                        Command::ResetPeaks => spectrum.peak.reset(),
                        Command::ResetLoudness => levels.reset(),
                        Command::SaveRecording => recorder.save(saved_tx.clone()),
                    }
                }
                match streams.try_recv() {
                    Ok(s) => {
                        let rate = s.info.sample_rate;
                        ms = [MeanSquare::new(RMS_TIME_CONSTANT_S, rate as f32); 2];
                        history = History::default();
                        spectrum = Spectrum::new(settings, rate, true);
                        compare = s
                            .consumer_b
                            .is_some()
                            .then(|| Spectrum::new(settings, rate, false));
                        history_b = History::default();
                        recorder = Recorder::new(rate);
                        pitch = PitchStage::new(settings.pitch, rate);
                        levels = LevelsStage::new(rate);
                        stereo = StereoStage::new(rate);
                        generation += 1;
                        current = Some(s);
                    }
                    Err(TryRecvError::Empty) => {}
                    Err(TryRecvError::Disconnected) => return,
                }
                let Some(s) = current.as_mut() else {
                    thread::sleep(Duration::from_millis(5));
                    continue;
                };
                // Whole stereo frames only (the producer always writes L/R pairs).
                let available = s.consumer.slots() & !1;
                if available == 0 {
                    if s.consumer.is_abandoned() {
                        // Source closed (unplugged): let the meters fall to silence.
                        current = None;
                        *input.input_buffer_mut() = Snapshot::default();
                        input.publish();
                    } else {
                        thread::sleep(Duration::from_millis(1));
                    }
                    continue;
                }

                if input.consumed() {
                    peak_acc = [0.0; 2];
                    levels.mid_side_peak = [0.0; 2];
                }
                let Ok(chunk) = s.consumer.read_chunk(available) else {
                    continue;
                };
                let (first, second) = chunk.as_slices();
                for part in [first, second] {
                    // Capacity and writes are even, so each part holds whole frames.
                    for block in part.chunks(HOP * 2) {
                        let n = block.len() / 2;
                        for (i, frame) in block.as_chunks::<2>().0.iter().enumerate() {
                            channel[0][i] = frame[0];
                            channel[1][i] = frame[1];
                        }
                        for c in 0..2 {
                            ms[c].push_block(&channel[c][..n]);
                            peak_acc[c] = peak_acc[c].max(peak(&channel[c][..n]));
                        }
                        history.push(&channel, n);
                        recorder.push(&channel[0][..n], &channel[1][..n]);
                        levels.process(&channel[0][..n], &channel[1][..n]);
                        stereo.process(&channel[0][..n], &channel[1][..n]);
                        spectrum.advance(n as u32);
                        pitch.advance(n as u32);
                    }
                }
                chunk.commit_all();

                if let (Some(consumer_b), Some(compare)) = (s.consumer_b.as_mut(), compare.as_mut())
                {
                    let available = consumer_b.slots() & !1;
                    if let Ok(chunk) = consumer_b.read_chunk(available) {
                        let (first, second) = chunk.as_slices();
                        for part in [first, second] {
                            for block in part.chunks(HOP * 2) {
                                let n = block.len() / 2;
                                for (i, frame) in block.as_chunks::<2>().0.iter().enumerate() {
                                    channel_b[0][i] = frame[0];
                                    channel_b[1][i] = frame[1];
                                }
                                history_b.push(&channel_b, n);
                                compare.advance(n as u32);
                            }
                        }
                        chunk.commit_all();
                    }
                    compare.process(&history_b, &mut column_tx);
                }

                spectrum.process(&history, &mut column_tx);
                pitch.process(&history);
                scope.process(&history, s.info.sample_rate, pitch.result);
                // The triple buffer rotates three snapshots: every field is rewritten on each
                // publish, otherwise a stale value from two publishes ago would reappear.
                let snap = input.input_buffer_mut();
                spectrum.write(snap);
                snap.compare_active = compare.is_some();
                if let Some(c) = &compare {
                    snap.spectrum_compare = *c.live;
                }
                pitch.write(snap);
                scope.write(snap);
                levels.write(snap);
                stereo.write(snap);
                let rate = f64::from(s.info.sample_rate);
                let driver_s = f64::from(s.input_latency_us.load(Ordering::Relaxed)) / 1e6;
                let backlog_s = (s.consumer.slots() / 2) as f64 / rate;
                snap.peak = peak_acc;
                snap.rms = [ms[0].rms(), ms[1].rms()];
                snap.captured_at =
                    Instant::now().checked_sub(Duration::from_secs_f64(backlog_s + driver_s));
                snap.driver_latency_ms = (driver_s * 1000.0) as f32;
                snap.sample_rate = s.info.sample_rate;
                snap.spectrogram_generation = generation;
                snap.columns_per_s = spectrum.columns_per_s();
                input.publish();
            }
        })?;
    Ok(Engine {
        snapshots,
        columns,
        commands,
        saved,
    })
}

/// Last [`MAX_FFT`] samples of each channel.
struct History {
    channels: [Vec<f32>; 2],
    pos: usize,
}

impl Default for History {
    fn default() -> Self {
        Self {
            channels: [vec![0.0; MAX_FFT], vec![0.0; MAX_FFT]],
            pos: 0,
        }
    }
}

impl History {
    /// Appends the first `n` frames of `block`.
    fn push(&mut self, block: &[[f32; HOP]; 2], n: usize) {
        let first = n.min(MAX_FFT - self.pos);
        for (history, samples) in self.channels.iter_mut().zip(block) {
            history[self.pos..self.pos + first].copy_from_slice(&samples[..first]);
            history[..n - first].copy_from_slice(&samples[first..n]);
        }
        self.pos = (self.pos + n) % MAX_FFT;
    }

    /// Newest `out.len()` samples of `mode` (Left/Right/Mid/Side; Sum falls back to Mid).
    fn latest(&self, mode: ChannelMode, out: &mut [f32]) {
        let start = self.pos + MAX_FFT - out.len();
        let [l, r] = &self.channels;
        for (i, o) in out.iter_mut().enumerate() {
            let j = (start + i) % MAX_FFT;
            *o = match mode {
                ChannelMode::Left => l[j],
                ChannelMode::Right => r[j],
                ChannelMode::Sum | ChannelMode::Mid => 0.5 * (l[j] + r[j]),
                ChannelMode::Side => 0.5 * (l[j] - r[j]),
            };
        }
    }
}

/// One FFT size worth of spectrum processing, down to the display points.
struct Chain {
    n: usize,
    analyzer: SpectrumAnalyzer,
    frame: Vec<f32>,
    power: Vec<f32>,
    power_r: Vec<f32>,
    averager: Averager,
    smoother: Option<OctaveSmoother>,
    smoothed: Vec<f32>,
    db: Vec<f32>,
    resampler: LogResampler,
    points: Box<[f32; SPECTRUM_POINTS]>,
    /// The longest FFTs are refreshed less often: their window barely moves in 128 frames.
    min_frames: u32,
    since: u32,
}

impl Chain {
    fn new(n: usize, settings: &AnalysisSettings, rate: f32) -> Self {
        let bins = n / 2 + 1;
        let bin_hz = rate / n as f32;
        Self {
            n,
            analyzer: SpectrumAnalyzer::new(n, settings.window),
            frame: vec![0.0; n],
            power: vec![0.0; bins],
            power_r: vec![0.0; bins],
            averager: Averager::new(bins, AVERAGING_ATTACK_S, settings.averaging_ms / 1000.0),
            smoother: settings
                .smoothing
                .map(|f| OctaveSmoother::new(bins, bin_hz, f)),
            smoothed: vec![0.0; bins],
            db: vec![0.0; bins],
            resampler: LogResampler::new(
                SPECTRUM_POINTS,
                F_MIN,
                F_MAX.min(rate / 2.0),
                bin_hz,
                bins,
            ),
            points: Box::new([FLOOR_DB; SPECTRUM_POINTS]),
            min_frames: (n as u32 / 32).max(SPECTRUM_MIN_FRAMES),
            since: 0,
        }
    }

    /// Fresh power spectrum of the newest samples (`power` holds it afterwards).
    fn analyze(&mut self, history: &History, channel: ChannelMode) {
        if channel == ChannelMode::Sum {
            history.latest(ChannelMode::Left, &mut self.frame);
            self.analyzer.process(&self.frame, &mut self.power);
            history.latest(ChannelMode::Right, &mut self.frame);
            self.analyzer.process(&self.frame, &mut self.power_r);
            for (p, r) in self.power.iter_mut().zip(&self.power_r) {
                *p = 0.5 * (*p + r);
            }
        } else {
            history.latest(channel, &mut self.frame);
            self.analyzer.process(&self.frame, &mut self.power);
        }
    }

    /// Averaging, smoothing, slope and resampling of `power` onto `points`.
    fn display(&mut self, settings: &AnalysisSettings, rate: f32, dt: f32) {
        self.averager.push(&self.power, dt);
        let averaged = self.averager.values();
        match &mut self.smoother {
            Some(sm) => sm.apply(averaged, &mut self.smoothed),
            None => self.smoothed.copy_from_slice(averaged),
        }
        power_to_db(&self.smoothed, &mut self.db);
        apply_slope_db(
            &mut self.db,
            rate / self.n as f32,
            settings.slope_db_per_oct,
        );
        self.resampler.resample(&self.db, &mut self.points[..]);
    }
}

/// Multi-resolution FFT sizes and the crossover frequencies between them.
const MULTI_FFT: [usize; 3] = [16_384, 4096, 1024];
const MULTI_EDGES_HZ: [f32; 2] = [250.0, 2000.0];
/// Half-width of the crossfade around each edge, in octaves.
const MULTI_FADE_OCT: f32 = 0.25;

/// Spectrum (single or multi-resolution) and spectrogram state, allocated in `new`.
struct Spectrum {
    settings: AnalysisSettings,
    sample_rate: u32,
    chains: Vec<Chain>,
    /// Per chain, the weight of each display point (sums to 1 per point).
    weights: Vec<Box<[f32; SPECTRUM_POINTS]>>,
    /// Chain whose raw spectrum feeds the spectrogram (`fft_size`, or 4096 in multi mode).
    column_chain: usize,
    emit_columns: bool,
    raw_db: Vec<f32>,
    mapper: ColumnMapper,
    column: Vec<f32>,
    hops_per_column: u32,
    since_column: u32,
    /// Peak hold on the display points.
    peak: PeakHold,
    since_peak: u32,
    /// Latest results, copied into every published snapshot.
    live: Box<[f32; SPECTRUM_POINTS]>,
    live_peak: Box<[f32; SPECTRUM_POINTS]>,
}

impl Spectrum {
    /// `emit_columns`: false for the comparison input (only input A feeds the spectrogram).
    fn new(settings: AnalysisSettings, sample_rate: u32, emit_columns: bool) -> Self {
        let rate = sample_rate as f32;
        let sizes: &[usize] = if settings.multi_resolution {
            &MULTI_FFT
        } else {
            std::slice::from_ref(&settings.fft_size)
        };
        let chains: Vec<Chain> = sizes
            .iter()
            .map(|&n| Chain::new(n, &settings, rate))
            .collect();
        let column_chain = if settings.multi_resolution { 1 } else { 0 };
        let column_n = chains[column_chain].n;
        let bins = column_n / 2 + 1;
        let f_max = F_MAX.min(rate / 2.0);
        let scale = settings.spectrogram_scale;
        let f_min_rows = if scale == FreqScale::Linear {
            0.0
        } else {
            F_MIN
        };
        let bin_hz = rate / column_n as f32;
        Self {
            settings,
            sample_rate,
            weights: crossfade_weights(chains.len(), &chains[0].resampler),
            chains,
            column_chain,
            emit_columns,
            raw_db: vec![0.0; bins],
            mapper: ColumnMapper::new(scale, SPECTROGRAM_ROWS, f_min_rows, f_max, bin_hz, bins),
            column: vec![0.0; SPECTROGRAM_ROWS],
            hops_per_column: (rate / HOP as f32 / COLUMN_RATE_TARGET).round().max(1.0) as u32,
            since_column: 0,
            peak: PeakHold::new(SPECTRUM_POINTS),
            since_peak: 0,
            live: Box::new([FLOOR_DB; SPECTRUM_POINTS]),
            live_peak: Box::new([FLOOR_DB; SPECTRUM_POINTS]),
        }
    }

    fn columns_per_s(&self) -> f32 {
        self.sample_rate as f32 / (HOP as u32 * self.hops_per_column) as f32
    }

    fn advance(&mut self, frames: u32) {
        for chain in &mut self.chains {
            chain.since += frames;
        }
        self.since_column += frames;
        self.since_peak += frames;
    }

    fn write(&self, snap: &mut Snapshot) {
        snap.spectrum = *self.live;
        snap.spectrum_peak = *self.live_peak;
    }

    /// Recomputes whatever is due on the newest samples.
    fn process(&mut self, history: &History, columns: &mut rtrb::Producer<f32>) {
        let s = self.settings;
        let rate = self.sample_rate as f32;
        let mut updated = false;
        for (i, chain) in self.chains.iter_mut().enumerate() {
            let column_due = self.emit_columns
                && i == self.column_chain
                && self.since_column >= HOP as u32 * self.hops_per_column;
            if chain.since < chain.min_frames && !column_due {
                continue;
            }
            let dt = chain.since as f32 / rate;
            chain.since = 0;
            chain.analyze(history, s.channel);
            chain.display(&s, rate, dt);
            updated = true;

            // Spectrogram shows the raw (unaveraged, untilted) spectrum, at a fixed column rate.
            if column_due {
                let column_frames = HOP as u32 * self.hops_per_column;
                power_to_db(&chain.power, &mut self.raw_db);
                self.mapper.map(&self.raw_db, &mut self.column);
                while self.since_column >= column_frames {
                    self.since_column -= column_frames;
                    if let Ok(chunk) = columns.write_chunk_uninit(SPECTROGRAM_ROWS) {
                        chunk.fill_from_iter(self.column.iter().copied());
                    }
                }
            }
        }
        if !updated {
            return;
        }

        if self.chains.len() == 1 {
            *self.live = *self.chains[0].points;
        } else {
            for (p, out) in self.live.iter_mut().enumerate() {
                *out = self
                    .chains
                    .iter()
                    .zip(&self.weights)
                    .map(|(c, w)| c.points[p] * w[p])
                    .sum();
            }
        }
        if s.peak_hold {
            let dt = self.since_peak as f32 / rate;
            self.since_peak = 0;
            self.peak.push(&self.live[..], dt, PEAK_RELEASE_DB_PER_S);
            self.live_peak.copy_from_slice(self.peak.values());
        }
    }
}

/// Per-chain display-point weights: each chain owns its band, with smooth (smoothstep)
/// crossfades of ±`MULTI_FADE_OCT` octaves around the edges. One chain → all ones.
fn crossfade_weights(chains: usize, resampler: &LogResampler) -> Vec<Box<[f32; SPECTRUM_POINTS]>> {
    let split = |p: usize| -> [f32; 3] {
        let f = resampler.freq_of_point(p);
        // Share of the band above each edge, 0..1.
        let [lo, hi] = MULTI_EDGES_HZ.map(|edge| {
            let t = ((f / edge).log2() / MULTI_FADE_OCT * 0.5 + 0.5).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        });
        [1.0 - lo, lo * (1.0 - hi), lo * hi]
    };
    (0..chains)
        .map(|c| {
            Box::new(std::array::from_fn(|p| {
                if chains == 1 { 1.0 } else { split(p)[c] }
            }))
        })
        .collect()
}

/// Spectrum-related settings; a change in any of them rebuilds the spectrum stage.
fn spectrum_part(s: &AnalysisSettings) -> impl PartialEq {
    (
        s.fft_size,
        s.multi_resolution,
        s.window,
        s.smoothing,
        s.slope_db_per_oct,
        s.channel,
        s.averaging_ms,
        s.peak_hold,
        s.spectrogram_scale,
    )
}

/// Shared pitch detection and the tuner's harmonic levels.
struct PitchStage {
    channel: ChannelMode,
    detector: PitchDetector,
    frame: Vec<f32>,
    analyzer: SpectrumAnalyzer,
    harmonic_frame: Vec<f32>,
    power: Vec<f32>,
    bin_hz: f32,
    since_pitch: u32,
    since_harmonics: u32,
    result: Option<Pitch>,
    harmonics: [f32; HARMONICS],
}

impl PitchStage {
    fn new(settings: PitchSettings, sample_rate: u32) -> Self {
        let rate = sample_rate as f32;
        let (min_hz, max_hz) = settings.range.hz();
        // Two periods of the lowest note for the time-domain methods; the FFT peak needs
        // finer bins, so it gets a longer window.
        let periods = if settings.algorithm == Algorithm::FftPeak {
            8.0
        } else {
            2.0
        };
        let window = ((periods * rate / min_hz) as usize)
            .next_power_of_two()
            .min(MAX_FFT);
        let channel = match settings.channel {
            ChannelMode::Left | ChannelMode::Right => settings.channel,
            _ => ChannelMode::Mid,
        };
        Self {
            channel,
            detector: PitchDetector::new(settings.algorithm, rate, window, min_hz, max_hz),
            frame: vec![0.0; window],
            analyzer: SpectrumAnalyzer::new(HARMONICS_FFT, WindowKind::FlatTop),
            harmonic_frame: vec![0.0; HARMONICS_FFT],
            power: vec![0.0; HARMONICS_FFT / 2 + 1],
            bin_hz: rate / HARMONICS_FFT as f32,
            since_pitch: 0,
            since_harmonics: 0,
            result: None,
            harmonics: [FLOOR_DB; HARMONICS],
        }
    }

    fn advance(&mut self, frames: u32) {
        self.since_pitch += frames;
        self.since_harmonics += frames;
    }

    fn process(&mut self, history: &History) {
        if self.since_pitch >= PITCH_EVERY_FRAMES {
            self.since_pitch = 0;
            history.latest(self.channel, &mut self.frame);
            self.result = self.detector.detect(&self.frame);
        }
        if self.since_harmonics >= HARMONICS_EVERY_FRAMES {
            self.since_harmonics = 0;
            match self.result {
                Some(p) => {
                    history.latest(self.channel, &mut self.harmonic_frame);
                    self.analyzer.process(&self.harmonic_frame, &mut self.power);
                    harmonic_levels(&self.power, self.bin_hz, p.freq_hz, &mut self.harmonics);
                }
                None => self.harmonics = [FLOOR_DB; HARMONICS],
            }
        }
    }

    fn write(&self, snap: &mut Snapshot) {
        snap.pitch = self.result;
        snap.harmonics_db = self.harmonics;
    }
}

/// Oscilloscope: triggered window of L and R resampled to [`SCOPE_POINTS`].
struct ScopeStage {
    settings: ScopeSettings,
    left: Vec<f32>,
    right: Vec<f32>,
    out: Box<[[f32; SCOPE_POINTS]; 2]>,
    triggered: bool,
    stats: [WaveStats; 2],
}

impl ScopeStage {
    fn new(settings: ScopeSettings) -> Self {
        Self {
            settings,
            left: vec![0.0; MAX_FFT],
            right: vec![0.0; MAX_FFT],
            out: Box::new([[0.0; SCOPE_POINTS]; 2]),
            triggered: false,
            stats: [WaveStats::default(); 2],
        }
    }

    fn process(&mut self, history: &History, sample_rate: u32, pitch: Option<Pitch>) {
        let rate = sample_rate as f32;
        let s = self.settings;
        let window = (s.ms_per_div * SCOPE_DIVISIONS_X / 1000.0 * rate) as usize;
        let period = pitch.map(|p| rate / p.freq_hz);
        // Room to look one period (or a 30 Hz one) back for the trigger.
        let search = period.unwrap_or(rate / 30.0).ceil() as usize + 2;
        let n = (window + search).min(MAX_FFT);
        let window = window.min(n);
        let (left, right) = (&mut self.left[..n], &mut self.right[..n]);
        history.latest(ChannelMode::Left, left);
        history.latest(ChannelMode::Right, right);
        let start = trigger_start(left, window, s.trigger, s.level, period);
        self.triggered = start.is_some();
        let start = start.unwrap_or((n - window) as f64);
        resample_window(left, start, window as f64, &mut self.out[0]);
        resample_window(right, start, window as f64, &mut self.out[1]);
        let first = start as usize;
        let last = (first + window).min(n);
        self.stats = [
            wave_stats(&left[first..last]),
            wave_stats(&right[first..last]),
        ];
    }

    fn write(&self, snap: &mut Snapshot) {
        snap.scope = *self.out;
        snap.scope_triggered = self.triggered;
        snap.scope_stats = self.stats;
    }
}

/// Mid/Side meters, clip counters, loudness and its 60 s history.
struct LevelsStage {
    mid: [f32; HOP],
    side: [f32; HOP],
    mid_side_ms: [MeanSquare; 2],
    /// Max since the UI last read a snapshot (reset by the main loop).
    mid_side_peak: [f32; 2],
    clipping: [bool; 2],
    clips: [u32; 2],
    loudness: Loudness,
    history: Box<[[f32; LOUDNESS_HISTORY]; 2]>,
    /// Next history slot (ring), oldest is `history_pos`.
    history_pos: usize,
    frames_per_point: u32,
    since_point: u32,
}

impl LevelsStage {
    fn new(sample_rate: u32) -> Self {
        let rate = sample_rate as f32;
        Self {
            mid: [0.0; HOP],
            side: [0.0; HOP],
            mid_side_ms: [MeanSquare::new(RMS_TIME_CONSTANT_S, rate); 2],
            mid_side_peak: [0.0; 2],
            clipping: [false; 2],
            clips: [0; 2],
            loudness: Loudness::new(sample_rate),
            history: Box::new([[f32::NAN; LOUDNESS_HISTORY]; 2]),
            history_pos: 0,
            frames_per_point: (rate / LOUDNESS_HISTORY_HZ) as u32,
            since_point: 0,
        }
    }

    fn reset(&mut self) {
        self.loudness.reset();
        self.clips = [0; 2];
    }

    fn process(&mut self, left: &[f32], right: &[f32]) {
        let n = left.len();
        let (mid, side) = (&mut self.mid[..n], &mut self.side[..n]);
        mid_side(left, right, mid, side);
        for (c, block) in [&*mid, &*side].into_iter().enumerate() {
            self.mid_side_ms[c].push_block(block);
            self.mid_side_peak[c] = self.mid_side_peak[c].max(peak(block));
        }
        for (c, block) in [left, right].into_iter().enumerate() {
            for &x in block {
                let clip = x.abs() >= CLIP_LEVEL;
                if clip && !self.clipping[c] {
                    self.clips[c] += 1;
                }
                self.clipping[c] = clip;
            }
        }
        self.loudness.push(left, right);
        self.since_point += n as u32;
        if self.since_point >= self.frames_per_point {
            self.since_point -= self.frames_per_point;
            let i = self.history_pos;
            self.history[0][i] = self.loudness.momentary().unwrap_or(f32::NAN);
            self.history[1][i] = self.loudness.short_term().unwrap_or(f32::NAN);
            self.history_pos = (i + 1) % LOUDNESS_HISTORY;
        }
    }

    fn write(&self, snap: &mut Snapshot) {
        snap.mid_side_peak = self.mid_side_peak;
        snap.mid_side_rms = [self.mid_side_ms[0].rms(), self.mid_side_ms[1].rms()];
        snap.clips = self.clips;
        snap.momentary_lufs = self.loudness.momentary();
        snap.short_term_lufs = self.loudness.short_term();
        snap.integrated_lufs = self.loudness.integrated();
        snap.integrated_s = self.loudness.duration_s() as f32;
        snap.loudness_range_lu = self.loudness.range();
        snap.true_peak_max_db = self.loudness.true_peak_max_db();
        // Unroll the ring so the snapshot is oldest first.
        let pos = self.history_pos;
        for (out, ring) in snap.loudness_history.iter_mut().zip(self.history.iter()) {
            out[..LOUDNESS_HISTORY - pos].copy_from_slice(&ring[pos..]);
            out[LOUDNESS_HISTORY - pos..].copy_from_slice(&ring[..pos]);
        }
    }
}

/// Correlation, balance and width overall and per band, plus goniometer points.
struct StereoStage {
    all: StereoMeter,
    bands: [StereoMeter; 3],
    splitters: [BandSplitter; 2],
    split: [[[f32; HOP]; 3]; 2],
    gonio: Box<[[f32; 2]; GONIO_POINTS]>,
    gonio_pos: usize,
}

impl StereoStage {
    fn new(sample_rate: u32) -> Self {
        let rate = sample_rate as f32;
        let [low, high] = BAND_EDGES_HZ;
        let meter = || StereoMeter::new(STEREO_TIME_CONSTANT_S, rate);
        Self {
            all: meter(),
            bands: [meter(), meter(), meter()],
            splitters: [
                BandSplitter::new(rate, low, high),
                BandSplitter::new(rate, low, high),
            ],
            split: [[[0.0; HOP]; 3]; 2],
            gonio: Box::new([[0.0; 2]; GONIO_POINTS]),
            gonio_pos: 0,
        }
    }

    fn process(&mut self, left: &[f32], right: &[f32]) {
        let n = left.len();
        self.all.push(left, right);
        for (c, input) in [left, right].into_iter().enumerate() {
            let [lo, mi, hi] = &mut self.split[c];
            self.splitters[c].process(input, &mut lo[..n], &mut mi[..n], &mut hi[..n]);
        }
        for (b, meter) in self.bands.iter_mut().enumerate() {
            meter.push(&self.split[0][b][..n], &self.split[1][b][..n]);
        }
        for (&l, &r) in left.iter().zip(right) {
            self.gonio[self.gonio_pos] = [l, r];
            self.gonio_pos = (self.gonio_pos + 1) % GONIO_POINTS;
        }
    }

    fn write(&self, snap: &mut Snapshot) {
        snap.correlation = self.all.correlation();
        snap.balance = self.all.balance();
        snap.width = self.all.width();
        snap.band_correlation = self.bands.each_ref().map(StereoMeter::correlation);
        snap.band_width = self.bands.each_ref().map(StereoMeter::width);
        let pos = self.gonio_pos;
        snap.gonio[..GONIO_POINTS - pos].copy_from_slice(&self.gonio[pos..]);
        snap.gonio[GONIO_POINTS - pos..].copy_from_slice(&self.gonio[..pos]);
    }
}

/// `None` would simply be omitted from TOML and come back as the default on load, so
/// "no smoothing" is written explicitly as 0.
mod smoothing_as_number {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(value: &Option<f32>, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_f32(value.unwrap_or(0.0))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f32>, D::Error> {
        let n = f32::deserialize(d)?;
        Ok((n > 0.0).then_some(n))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_resolution_weights_cover_each_band_and_sum_to_one() {
        let resampler = LogResampler::new(SPECTRUM_POINTS, F_MIN, F_MAX, 48_000.0 / 4096.0, 2049);
        let w = crossfade_weights(3, &resampler);
        for p in 0..SPECTRUM_POINTS {
            let sum: f32 = w.iter().map(|c| c[p]).sum();
            assert!((sum - 1.0).abs() < 1e-5, "point {p}: {sum}");
        }
        let at = |hz: f32| {
            let p = (0..SPECTRUM_POINTS)
                .min_by(|&a, &b| {
                    let d = |i: usize| (resampler.freq_of_point(i) / hz).ln().abs();
                    d(a).total_cmp(&d(b))
                })
                .unwrap();
            [w[0][p], w[1][p], w[2][p]]
        };
        assert_eq!(at(50.0), [1.0, 0.0, 0.0]);
        assert_eq!(at(700.0), [0.0, 1.0, 0.0]);
        assert_eq!(at(10_000.0), [0.0, 0.0, 1.0]);
        let edge = at(250.0);
        assert!((edge[0] - 0.5).abs() < 0.05 && (edge[1] - 0.5).abs() < 0.05);
    }

    /// Writes a real file in the Music folder (then deletes it): run with `-- --ignored`.
    #[test]
    #[ignore = "writes to the user's Music folder"]
    fn save_recording_end_to_end() {
        let selection = auralis_audio::Selection {
            source: auralis_audio::Source::Generator,
            pair: (0, 1),
            buffer_frames: None,
            pair_b: None,
        };
        let (_audio, streams) = auralis_audio::AudioInput::start(selection).unwrap();
        let engine = spawn(streams, AnalysisSettings::default()).unwrap();
        thread::sleep(Duration::from_secs(2));
        engine.commands.send(Command::SaveRecording).unwrap();
        let path = engine
            .saved
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .unwrap();
        let reader = hound::WavReader::open(&path).unwrap();
        let spec = reader.spec();
        let frames = reader.duration();
        drop(reader);
        std::fs::remove_file(&path).unwrap();
        assert_eq!((spec.channels, spec.sample_rate), (2, 48_000));
        // About 2 s were buffered.
        assert!((80_000..=120_000).contains(&frames), "{frames} frames");
    }

}

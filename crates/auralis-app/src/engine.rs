//! Analysis thread: drains the capture ring buffer hop by hop, runs every analysis and
//! publishes a snapshot (triple buffer) plus spectrogram columns (ring buffer) for the UI.

use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use auralis_audio::NewStream;
use auralis_dsp::level::{MeanSquare, peak};
use auralis_dsp::pitch::Yin;
use auralis_dsp::spectrogram::{ColumnMapper, FreqScale};
use auralis_dsp::spectrum::{
    Averager, FLOOR_DB, LogResampler, OctaveSmoother, PeakHold, SpectrumAnalyzer, apply_slope_db,
    power_to_db,
};
use auralis_dsp::window::WindowKind;
use triple_buffer::{Output, TripleBuffer};

/// Analysis step in frames (5.3 ms at 48 kHz).
pub const HOP: usize = 256;
const RMS_TIME_CONSTANT_S: f32 = 0.3;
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
const PITCH_EVERY_HOPS: u32 = 4;
const PITCH_MIN_HZ: f32 = 30.0;
const PITCH_MAX_HZ: f32 = 4000.0;
const PITCH_MIN_CLARITY: f32 = 0.8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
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
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnalysisSettings {
    pub fft_size: usize,
    pub window: WindowKind,
    /// Octave fraction N for 1/N-octave smoothing, `None` = off.
    pub smoothing: Option<f32>,
    pub slope_db_per_oct: f32,
    pub channel: ChannelMode,
    pub averaging_ms: f32,
    pub peak_hold: bool,
    pub spectrogram_scale: FreqScale,
}

impl Default for AnalysisSettings {
    fn default() -> Self {
        Self {
            fft_size: 8192,
            window: WindowKind::Hann,
            smoothing: Some(12.0),
            slope_db_per_oct: 4.5,
            channel: ChannelMode::Sum,
            averaging_ms: 200.0,
            peak_hold: true,
            spectrogram_scale: FreqScale::Log,
        }
    }
}

pub enum Command {
    Settings(AnalysisSettings),
    ResetPeaks,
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
    pub sample_rate: u32,
    /// Spectrum in dB at [`SPECTRUM_POINTS`] log-spaced frequencies.
    pub spectrum: [f32; SPECTRUM_POINTS],
    pub spectrum_peak: [f32; SPECTRUM_POINTS],
    pub fundamental_hz: Option<f32>,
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
            sample_rate: 48_000,
            spectrum: [FLOOR_DB; SPECTRUM_POINTS],
            spectrum_peak: [FLOOR_DB; SPECTRUM_POINTS],
            fundamental_hz: None,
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
}

pub fn spawn(streams: Receiver<NewStream>, settings: AnalysisSettings) -> std::io::Result<Engine> {
    let (mut input, snapshots) = TripleBuffer::new(&Snapshot::default()).split();
    let (mut column_tx, columns) = rtrb::RingBuffer::new(SPECTROGRAM_ROWS * 64);
    let (commands, command_rx) = mpsc::channel();
    thread::Builder::new()
        .name("auralis-analysis".into())
        .spawn(move || {
            let mut settings = settings;
            let mut current: Option<NewStream> = None;
            let mut interleaved = [0f32; HOP * 2];
            let mut channel = [[0f32; HOP]; 2];
            let mut ms = [MeanSquare::new(RMS_TIME_CONSTANT_S, 48_000.0, HOP); 2];
            let mut peak_acc = [0f32; 2];
            let mut history = History::default();
            let mut spectrum = Spectrum::new(settings, 48_000);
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
                            settings = new;
                            spectrum = Spectrum::new(settings, spectrum.sample_rate);
                        }
                        Command::Settings(_) => {}
                        Command::ResetPeaks => spectrum.peak.reset(),
                    }
                }
                match streams.try_recv() {
                    Ok(s) => {
                        let rate = s.info.sample_rate;
                        ms = [MeanSquare::new(RMS_TIME_CONSTANT_S, rate as f32, HOP); 2];
                        history = History::default();
                        spectrum = Spectrum::new(settings, rate);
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
                if s.consumer.slots() < HOP * 2 {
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
                }
                let snap = input.input_buffer_mut();
                while s.consumer.pop_entire_slice(&mut interleaved).is_ok() {
                    for (i, frame) in interleaved.as_chunks::<2>().0.iter().enumerate() {
                        channel[0][i] = frame[0];
                        channel[1][i] = frame[1];
                    }
                    for c in 0..2 {
                        ms[c].push_block(&channel[c]);
                        peak_acc[c] = peak_acc[c].max(peak(&channel[c]));
                    }
                    history.push(&channel);
                    spectrum.process(&history, snap, &mut column_tx);
                }

                let backlog = s.consumer.slots() / 2 + s.info.buffer_frames.unwrap_or(0) as usize;
                let age = Duration::from_secs_f64(backlog as f64 / f64::from(s.info.sample_rate));
                snap.peak = peak_acc;
                snap.rms = [ms[0].rms(), ms[1].rms()];
                snap.captured_at = Instant::now().checked_sub(age);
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
    fn push(&mut self, block: &[[f32; HOP]; 2]) {
        for (history, samples) in self.channels.iter_mut().zip(block) {
            history[self.pos..self.pos + HOP].copy_from_slice(samples);
        }
        self.pos = (self.pos + HOP) % MAX_FFT;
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

/// Spectrum, spectrogram and pitch state. Everything is allocated in `new`.
struct Spectrum {
    settings: AnalysisSettings,
    sample_rate: u32,
    analyzer: SpectrumAnalyzer,
    frame: Vec<f32>,
    power: Vec<f32>,
    power_r: Vec<f32>,
    raw_db: Vec<f32>,
    averager: Averager,
    smoother: Option<OctaveSmoother>,
    smoothed: Vec<f32>,
    db: Vec<f32>,
    peak: PeakHold,
    resampler: LogResampler,
    mapper: ColumnMapper,
    column: Vec<f32>,
    hops_per_column: u32,
    hop_count: u32,
    yin: Yin,
    pitch_frame: Vec<f32>,
}

impl Spectrum {
    fn new(settings: AnalysisSettings, sample_rate: u32) -> Self {
        let rate = sample_rate as f32;
        let n = settings.fft_size;
        let bins = n / 2 + 1;
        let bin_hz = rate / n as f32;
        let hop_s = HOP as f32 / rate;
        let f_max = F_MAX.min(rate / 2.0);
        let scale = settings.spectrogram_scale;
        let f_min_rows = if scale == FreqScale::Linear {
            0.0
        } else {
            F_MIN
        };
        let pitch_window = ((2.0 * rate / PITCH_MIN_HZ) as usize).next_power_of_two();
        Self {
            settings,
            sample_rate,
            analyzer: SpectrumAnalyzer::new(n, settings.window),
            frame: vec![0.0; n],
            power: vec![0.0; bins],
            power_r: vec![0.0; bins],
            raw_db: vec![0.0; bins],
            averager: Averager::new(bins, settings.averaging_ms / 1000.0, hop_s),
            smoother: settings
                .smoothing
                .map(|f| OctaveSmoother::new(bins, bin_hz, f)),
            smoothed: vec![0.0; bins],
            db: vec![0.0; bins],
            peak: PeakHold::new(bins),
            resampler: LogResampler::new(SPECTRUM_POINTS, F_MIN, f_max, bin_hz, bins),
            mapper: ColumnMapper::new(scale, SPECTROGRAM_ROWS, f_min_rows, f_max, bin_hz, bins),
            column: vec![0.0; SPECTROGRAM_ROWS],
            hops_per_column: (rate / HOP as f32 / COLUMN_RATE_TARGET).round().max(1.0) as u32,
            hop_count: 0,
            yin: Yin::new(rate, pitch_window, PITCH_MIN_HZ, PITCH_MAX_HZ),
            pitch_frame: vec![0.0; pitch_window],
        }
    }

    fn columns_per_s(&self) -> f32 {
        self.sample_rate as f32 / (HOP as u32 * self.hops_per_column) as f32
    }

    fn process(
        &mut self,
        history: &History,
        snap: &mut Snapshot,
        columns: &mut rtrb::Producer<f32>,
    ) {
        let s = self.settings;
        let bin_hz = self.sample_rate as f32 / s.fft_size as f32;
        self.hop_count = self.hop_count.wrapping_add(1);

        if s.channel == ChannelMode::Sum {
            history.latest(ChannelMode::Left, &mut self.frame);
            self.analyzer.process(&self.frame, &mut self.power);
            history.latest(ChannelMode::Right, &mut self.frame);
            self.analyzer.process(&self.frame, &mut self.power_r);
            for (p, r) in self.power.iter_mut().zip(&self.power_r) {
                *p = 0.5 * (*p + r);
            }
        } else {
            history.latest(s.channel, &mut self.frame);
            self.analyzer.process(&self.frame, &mut self.power);
        }

        // Spectrogram shows the raw (unaveraged, untilted) spectrum.
        if self.hop_count.is_multiple_of(self.hops_per_column) {
            power_to_db(&self.power, &mut self.raw_db);
            self.mapper.map(&self.raw_db, &mut self.column);
            if let Ok(chunk) = columns.write_chunk_uninit(SPECTROGRAM_ROWS) {
                chunk.fill_from_iter(self.column.iter().copied());
            }
        }

        self.averager.push(&self.power);
        let averaged = self.averager.values();
        match &mut self.smoother {
            Some(sm) => sm.apply(averaged, &mut self.smoothed),
            None => self.smoothed.copy_from_slice(averaged),
        }
        power_to_db(&self.smoothed, &mut self.db);
        apply_slope_db(&mut self.db, bin_hz, s.slope_db_per_oct);
        self.resampler.resample(&self.db, &mut snap.spectrum);
        if s.peak_hold {
            let dt = HOP as f32 / self.sample_rate as f32;
            self.peak.push(&self.db, dt, PEAK_RELEASE_DB_PER_S);
            self.resampler
                .resample(self.peak.values(), &mut snap.spectrum_peak);
        }

        if self.hop_count.is_multiple_of(PITCH_EVERY_HOPS) {
            history.latest(ChannelMode::Mid, &mut self.pitch_frame);
            snap.fundamental_hz = self
                .yin
                .detect(&self.pitch_frame)
                .filter(|p| p.clarity >= PITCH_MIN_CLARITY)
                .map(|p| p.freq_hz);
        }
    }
}

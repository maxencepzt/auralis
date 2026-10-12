//! Built-in test signal generator, fed through the same ring buffer as a real device.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rtrb::RingBuffer;

use crate::{NewStream, StreamInfo, ring_capacity};

pub const GENERATOR_RATE: u32 = 48_000;
/// Frames per simulated callback.
pub const GENERATOR_BLOCK: u32 = 256;
const SWEEP_SECONDS: f32 = 10.0;
/// Comparison signal: a perfect fifth above the main one, 6 dB lower.
const B_FREQ_RATIO: f32 = 1.5;
const B_GAIN: f32 = 0.501_187_2; // -6 dB

#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Waveform {
    #[default]
    Sine,
    Saw,
    Square,
    PinkNoise,
    Sweep,
}

impl Waveform {
    pub const ALL: [Waveform; 5] = [
        Waveform::Sine,
        Waveform::Saw,
        Waveform::Square,
        Waveform::PinkNoise,
        Waveform::Sweep,
    ];
}

/// Live generator settings, shared lock-free with the UI.
#[derive(Debug)]
pub struct GeneratorParams {
    waveform: AtomicU8,
    freq_hz: AtomicU32,
    level_db: AtomicU32,
}

impl Default for GeneratorParams {
    fn default() -> Self {
        Self {
            waveform: AtomicU8::new(0),
            freq_hz: AtomicU32::new(440f32.to_bits()),
            level_db: AtomicU32::new((-12f32).to_bits()),
        }
    }
}

impl GeneratorParams {
    pub fn waveform(&self) -> Waveform {
        Waveform::ALL[usize::from(self.waveform.load(Ordering::Relaxed)).min(4)]
    }
    pub fn set_waveform(&self, w: Waveform) {
        let i = Waveform::ALL.iter().position(|&x| x == w).unwrap_or(0);
        self.waveform.store(i as u8, Ordering::Relaxed);
    }
    pub fn freq_hz(&self) -> f32 {
        f32::from_bits(self.freq_hz.load(Ordering::Relaxed))
    }
    pub fn set_freq_hz(&self, f: f32) {
        self.freq_hz
            .store(f.clamp(10.0, 20_000.0).to_bits(), Ordering::Relaxed);
    }
    /// Peak level in dBFS.
    pub fn level_db(&self) -> f32 {
        f32::from_bits(self.level_db.load(Ordering::Relaxed))
    }
    pub fn set_level_db(&self, db: f32) {
        self.level_db
            .store(db.clamp(-96.0, 0.0).to_bits(), Ordering::Relaxed);
    }
}

/// Oscillator state; one sample per call.
pub struct Synth {
    rate: f32,
    phase: f32,
    sweep_t: f32,
    rng: u32,
    pink: [f32; 7],
}

impl Synth {
    pub fn new(rate: f32) -> Self {
        Self {
            rate,
            phase: 0.0,
            sweep_t: 0.0,
            rng: 0x9E37_79B9,
            pink: [0.0; 7],
        }
    }

    pub fn next(&mut self, waveform: Waveform, freq: f32, amplitude: f32) -> f32 {
        let freq = if waveform == Waveform::Sweep {
            // Log sweep 20 Hz → 20 kHz, then restart.
            self.sweep_t = (self.sweep_t + 1.0 / self.rate) % SWEEP_SECONDS;
            20.0 * 1000f32.powf(self.sweep_t / SWEEP_SECONDS)
        } else {
            freq
        };
        let dt = freq / self.rate;
        let p = self.phase;
        self.phase = (p + dt).fract();
        let x = match waveform {
            Waveform::Sine | Waveform::Sweep => (std::f32::consts::TAU * p).sin(),
            Waveform::Saw => 2.0 * p - 1.0 - poly_blep(p, dt),
            Waveform::Square => {
                let naive = if p < 0.5 { 1.0 } else { -1.0 };
                naive + poly_blep(p, dt) - poly_blep((p + 0.5).fract(), dt)
            }
            Waveform::PinkNoise => self.pink_sample(),
        };
        amplitude * x
    }

    fn white(&mut self) -> f32 {
        // xorshift32
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        self.rng as f32 / u32::MAX as f32 * 2.0 - 1.0
    }

    /// Paul Kellet's refined pink filter, scaled to peak around ±1.
    fn pink_sample(&mut self) -> f32 {
        let w = self.white();
        let b = &mut self.pink;
        b[0] = 0.99886 * b[0] + w * 0.0555179;
        b[1] = 0.99332 * b[1] + w * 0.0750759;
        b[2] = 0.96900 * b[2] + w * 0.153_852;
        b[3] = 0.86650 * b[3] + w * 0.3104856;
        b[4] = 0.55000 * b[4] + w * 0.5329522;
        b[5] = -0.7616 * b[5] - w * 0.0168980;
        let out = b[0] + b[1] + b[2] + b[3] + b[4] + b[5] + b[6] + w * 0.5362;
        b[6] = w * 0.115926;
        (out * 0.2).clamp(-1.0, 1.0)
    }
}

/// Band-limited step correction for saw/square (removes most aliasing).
fn poly_blep(t: f32, dt: f32) -> f32 {
    if t < dt {
        let t = t / dt;
        t + t - t * t - 1.0
    } else if t > 1.0 - dt {
        let t = (t - 1.0) / dt;
        t * t + t + t + 1.0
    } else {
        0.0
    }
}

pub(crate) struct GeneratorThread {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl Drop for GeneratorThread {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

/// `with_b` also feeds `NewStream::consumer_b`, frame-aligned with the main signal.
pub(crate) fn start(
    params: Arc<GeneratorParams>,
    with_b: bool,
) -> std::io::Result<(GeneratorThread, NewStream)> {
    let (mut producer, consumer) = RingBuffer::new(ring_capacity(GENERATOR_RATE));
    let (mut producer_b, consumer_b) = if with_b {
        let (p, c) = RingBuffer::new(ring_capacity(GENERATOR_RATE));
        (Some(p), Some(c))
    } else {
        (None, None)
    };
    let stop = Arc::new(AtomicBool::new(false));
    let stop_flag = stop.clone();
    let handle = thread::Builder::new()
        .name("auralis-generator".into())
        .spawn(move || {
            let mut synth = Synth::new(GENERATOR_RATE as f32);
            let mut synth_b = Synth::new(GENERATOR_RATE as f32);
            let start = Instant::now();
            let mut produced: u64 = 0;
            while !stop_flag.load(Ordering::Relaxed) {
                // Emit whole blocks when they are due, like a sound card callback would.
                let due = (start.elapsed().as_secs_f64() * f64::from(GENERATOR_RATE)) as u64;
                while produced + u64::from(GENERATOR_BLOCK) <= due {
                    let (w, f) = (params.waveform(), params.freq_hz());
                    let amp = 10f32.powf(params.level_db() / 20.0);
                    let slots_b = producer_b.as_ref().map_or(usize::MAX, |p| p.slots());
                    let n = (GENERATOR_BLOCK as usize)
                        .min(producer.slots() / 2)
                        .min(slots_b / 2);
                    // B first: once a reader sees N frames in the main ring, B already holds them too.
                    if let Some(pb) = &mut producer_b
                        && let Ok(chunk) = pb.write_chunk_uninit(n * 2)
                    {
                        chunk.fill_from_iter((0..n).flat_map(|_| {
                            let s = synth_b.next(w, f * B_FREQ_RATIO, amp * B_GAIN);
                            [s, s]
                        }));
                    }
                    if let Ok(chunk) = producer.write_chunk_uninit(n * 2) {
                        chunk.fill_from_iter((0..n).flat_map(|_| {
                            let s = synth.next(w, f, amp);
                            [s, s]
                        }));
                    }
                    produced += u64::from(GENERATOR_BLOCK);
                }
                thread::sleep(Duration::from_millis(1));
            }
        })?;
    let info = StreamInfo {
        device_name: "Générateur de test".into(),
        sample_rate: GENERATOR_RATE,
        buffer_frames: Some(GENERATOR_BLOCK),
        channels: 2,
    };
    Ok((
        GeneratorThread {
            stop,
            handle: Some(handle),
        },
        NewStream {
            consumer_b,
            consumer,
            info,
            input_latency_us: Arc::new(AtomicU32::new(0)),
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peak_of(w: Waveform, freq: f32) -> f32 {
        let mut s = Synth::new(48_000.0);
        (0..48_000).fold(0f32, |m, _| m.max(s.next(w, freq, 0.1).abs()))
    }

    #[test]
    fn sine_respects_peak_level() {
        assert!((peak_of(Waveform::Sine, 1000.0) - 0.1).abs() < 1e-3);
    }

    #[test]
    fn band_limited_shapes_stay_near_level() {
        for w in [
            Waveform::Saw,
            Waveform::Square,
            Waveform::PinkNoise,
            Waveform::Sweep,
        ] {
            let p = peak_of(w, 440.0);
            assert!(p > 0.05 && p <= 0.13, "{w:?} peak {p}");
        }
    }

    #[test]
    fn b_signal_only_when_requested() {
        let (_t, s) = start(Arc::new(GeneratorParams::default()), false).unwrap();
        assert!(s.consumer_b.is_none());
        let (_t, s) = start(Arc::new(GeneratorParams::default()), true).unwrap();
        assert!(s.consumer_b.is_some());
    }

    #[test]
    fn b_is_frame_aligned_and_6db_lower() {
        let params = Arc::new(GeneratorParams::default());
        let (thread, mut s) = start(params.clone(), true).unwrap();
        let mut b = s.consumer_b.take().unwrap();
        let mut seen = 0;
        while seen < 4 * GENERATOR_BLOCK as usize * 2 {
            let a = s.consumer.slots();
            // B is written first, so it never lags behind what A shows.
            assert!(b.slots() >= a, "B {} < A {a}", b.slots());
            seen = a;
            thread::sleep(Duration::from_millis(5));
        }
        drop(thread);
        let (a, bs) = (s.consumer.slots(), b.slots());
        assert_eq!(a, bs);
        assert_eq!(a % 2, 0);

        let peak = |c: &mut rtrb::Consumer<f32>| {
            let chunk = c.read_chunk(a).unwrap();
            let (x, y) = chunk.as_slices();
            x.iter().chain(y).fold(0f32, |m, v| m.max(v.abs()))
        };
        let amp = 10f32.powf(params.level_db() / 20.0);
        assert!((peak(&mut s.consumer) - amp).abs() < 1e-3);
        assert!((peak(&mut b) - amp * B_GAIN).abs() < 1e-3);
    }
}

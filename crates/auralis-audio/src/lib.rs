//! Audio capture for Auralis.
//!
//! A supervisor thread owns the active source (cpal device or test generator), reopens it
//! when the selection changes or the device comes back, and hands each new stream's
//! ring-buffer consumer (interleaved stereo f32) to the analysis side.

mod device;
mod generator;

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

pub use device::{
    InputDevice, asio_available, asio_enabled, buffer_size_range, list_input_devices,
    set_asio_enabled,
};
pub use generator::{GENERATOR_BLOCK, GENERATOR_RATE, GeneratorParams, Synth, Waveform};

const RETRY_INTERVAL: Duration = Duration::from_millis(500);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    Generator,
    /// `id` from [`InputDevice::id`]; `name` is only for display while it is missing.
    Device {
        id: String,
        name: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    pub source: Source,
    /// 0-based channels sent to L and R.
    pub pair: (u16, u16),
    /// Requested frames per callback (ASIO); None = driver default.
    pub buffer_frames: Option<u32>,
    /// Second channel pair captured alongside for comparison ("Entrée 2"), same device.
    pub pair_b: Option<(u16, u16)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamInfo {
    pub device_name: String,
    pub sample_rate: u32,
    /// Frames per callback, when the backend reports it.
    pub buffer_frames: Option<u32>,
    /// Channels exposed by the device.
    pub channels: u16,
}

/// A freshly opened stream for the analysis thread.
pub struct NewStream {
    pub consumer: rtrb::Consumer<f32>,
    pub info: StreamInfo,
    /// Capture → callback delay reported by the driver, in µs, updated every callback (0 when unknown / generator).
    pub input_latency_us: Arc<AtomicU32>,
    /// Interleaved stereo of `Selection::pair_b`, frame-aligned with `consumer`; `None` when
    /// no second pair is selected. The generator provides a different test signal here.
    pub consumer_b: Option<rtrb::Consumer<f32>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Starting,
    Running(StreamInfo),
    /// Device missing or failed; the supervisor keeps retrying.
    Disconnected {
        name: String,
        reason: String,
    },
}

/// Handle to the capture supervisor. Dropping it stops capture.
pub struct AudioInput {
    commands: mpsc::Sender<Selection>,
    status: Arc<Mutex<Status>>,
    pub generator: Arc<GeneratorParams>,
    /// Frames lost because the analysis thread fell behind.
    pub dropped_frames: Arc<AtomicU64>,
}

impl AudioInput {
    /// Starts capturing `initial`. New streams arrive on the returned receiver.
    pub fn start(initial: Selection) -> std::io::Result<(Self, mpsc::Receiver<NewStream>)> {
        let (commands, command_rx) = mpsc::channel();
        let (stream_tx, stream_rx) = mpsc::channel();
        let status = Arc::new(Mutex::new(Status::Starting));
        let generator = Arc::new(GeneratorParams::default());
        let dropped_frames = Arc::new(AtomicU64::new(0));
        let ctx = Supervisor {
            status: status.clone(),
            generator: generator.clone(),
            dropped: dropped_frames.clone(),
            streams: stream_tx,
        };
        thread::Builder::new()
            .name("auralis-audio-supervisor".into())
            .spawn(move || ctx.run(initial, command_rx))?;
        Ok((
            Self {
                commands,
                status,
                generator,
                dropped_frames,
            },
            stream_rx,
        ))
    }

    pub fn select(&self, selection: Selection) {
        let _ = self.commands.send(selection);
    }

    pub fn status(&self) -> Status {
        self.status
            .lock()
            .map(|s| s.clone())
            .unwrap_or(Status::Starting)
    }
}

enum Active {
    // Fields are held only so dropping `Active` stops the source.
    Device(#[allow(dead_code)] cpal::Stream, Arc<AtomicBool>),
    Generator(#[allow(dead_code)] generator::GeneratorThread),
}

struct Supervisor {
    status: Arc<Mutex<Status>>,
    generator: Arc<GeneratorParams>,
    dropped: Arc<AtomicU64>,
    streams: mpsc::Sender<NewStream>,
}

impl Supervisor {
    fn run(self, mut wanted: Selection, commands: mpsc::Receiver<Selection>) {
        let mut active: Option<Active> = None;
        let mut needs_open = true;
        loop {
            if needs_open {
                // Release the old device before reopening; ASIO teardown must not race enumeration.
                let old = active.take();
                let guard = device::host_lock();
                drop(old);
                drop(guard);
                match self.open(&wanted) {
                    Ok((a, stream)) => {
                        tracing::info!(device = %stream.info.device_name, rate = stream.info.sample_rate, "stream opened");
                        self.set_status(Status::Running(stream.info.clone()));
                        if self.streams.send(stream).is_err() {
                            return; // analysis side is gone: app is shutting down
                        }
                        active = Some(a);
                        needs_open = false;
                    }
                    Err(reason) => {
                        let name = match &wanted.source {
                            Source::Device { name, .. } => name.clone(),
                            Source::Generator => "Générateur de test".into(),
                        };
                        self.set_status(Status::Disconnected { name, reason });
                    }
                }
            }

            match commands.recv_timeout(RETRY_INTERVAL) {
                Ok(sel) => {
                    // Keep only the latest of a burst of selections.
                    wanted = commands.try_iter().last().unwrap_or(sel);
                    needs_open = true;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }

            if let Some(Active::Device(_, alive)) = &active
                && !alive.load(Ordering::Relaxed)
            {
                tracing::warn!("input device lost, will retry");
                needs_open = true;
            }
        }
    }

    fn open(&self, sel: &Selection) -> Result<(Active, NewStream), String> {
        match &sel.source {
            Source::Generator => generator::start(self.generator.clone(), sel.pair_b.is_some())
                .map(|(t, s)| (Active::Generator(t), s))
                .map_err(|e| e.to_string()),
            Source::Device { id, .. } => {
                let alive = Arc::new(AtomicBool::new(true));
                device::open(
                    id,
                    sel.pair,
                    sel.pair_b,
                    sel.buffer_frames,
                    alive.clone(),
                    self.dropped.clone(),
                )
                .map(|(stream, s)| (Active::Device(stream, alive), s))
                .map_err(|e| e.to_string())
            }
        }
    }

    fn set_status(&self, new: Status) {
        if let Ok(mut s) = self.status.lock()
            && *s != new
        {
            if let Status::Disconnected { reason, .. } = &new {
                tracing::warn!(%reason, "input unavailable");
            }
            *s = new;
        }
    }
}

/// Room for ~0.5 s of stereo audio: absorbs analysis-thread hiccups.
fn ring_capacity(sample_rate: u32) -> usize {
    sample_rate as usize
}

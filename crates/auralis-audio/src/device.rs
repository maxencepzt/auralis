//! Input device enumeration and cpal stream setup.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, ErrorKind, FromSample, SampleFormat, SizedSample, SupportedBufferSize};
use rtrb::{Producer, RingBuffer};

use crate::{NewStream, StreamInfo, ring_capacity};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputDevice {
    /// Stable cpal device id (`host:id`), safe to persist.
    pub id: String,
    pub name: String,
    pub channels: u16,
    /// "WASAPI", "ASIO", "CoreAudio", "ALSA"… (cpal HostId name)
    pub host: &'static str,
}

/// Serialises every host/driver call of this crate: ASIO drivers are not thread-safe and
/// concurrent enumeration corrupts the heap (seen with ASIO4ALL + FL Studio ASIO).
pub(crate) fn host_lock() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Off by default: listing or opening ASIO loads every installed ASIO driver into the
/// process, and a faulty driver can take the app down.
static ASIO_ENABLED: AtomicBool = AtomicBool::new(false);

/// Whether this build can talk to ASIO drivers (Windows with the `asio` feature).
pub const fn asio_available() -> bool {
    cfg!(all(windows, feature = "asio"))
}

/// Lets the user opt in to ASIO drivers; no effect when [`asio_available`] is false.
pub fn set_asio_enabled(enabled: bool) {
    ASIO_ENABLED.store(enabled, Ordering::Relaxed);
}

pub fn asio_enabled() -> bool {
    asio_available() && ASIO_ENABLED.load(Ordering::Relaxed)
}

/// Inputs of the default host, then of ASIO when available and enabled.
pub fn list_input_devices() -> Vec<InputDevice> {
    let _guard = host_lock();
    #[cfg(all(windows, feature = "asio"))]
    let asio = asio_enabled()
        .then(|| cpal::host_from_id(cpal::HostId::Asio).ok())
        .flatten();
    #[cfg(not(all(windows, feature = "asio")))]
    let asio = None;
    [Some(cpal::default_host()), asio]
        .iter()
        .flatten()
        .filter_map(|h| h.input_devices().ok())
        .flatten()
        .filter_map(|d| {
            let id = d.id().ok()?;
            let channels = d.default_input_config().ok()?.channels();
            let name = d
                .description()
                .map(|desc| desc.name().to_owned())
                .unwrap_or_else(|_| id.to_string());
            Some(InputDevice {
                host: id.host().name(),
                id: id.to_string(),
                name,
                channels,
            })
        })
        .collect()
}

/// Supported fixed buffer sizes for a device, e.g. Some((min, max)) from SupportedBufferSize::Range; None if unknown.
pub fn buffer_size_range(device_id: &str) -> Option<(u32, u32)> {
    let _guard = host_lock();
    let (device, _) = find(device_id).ok()?;
    fixed_range(&device, &device.default_input_config().ok()?)
}

/// Looks `id` up in its own host (WASAPI, ASIO…), not just the default one.
fn find(id: &str) -> Result<(cpal::Device, cpal::DeviceId), cpal::Error> {
    let id: cpal::DeviceId = id.parse()?;
    // A remembered ASIO device must not load drivers while ASIO is switched off.
    if id.host().name() == "ASIO" && !asio_enabled() {
        return Err(cpal::Error::with_message(
            ErrorKind::DeviceNotAvailable,
            "pilotes ASIO désactivés dans les réglages",
        ));
    }
    let device = cpal::host_from_id(id.host())?
        .device_by_id(&id)
        .ok_or(cpal::Error::from(ErrorKind::DeviceNotAvailable))?;
    Ok((device, id))
}

/// Range a `BufferSize::Fixed` request may use. None on WASAPI: in shared mode Windows fixes
/// the callback period anyway (cpal reports it as a one-value range).
fn fixed_range(device: &cpal::Device, config: &cpal::SupportedStreamConfig) -> Option<(u32, u32)> {
    let wasapi = device.id().is_ok_and(|id| id.host().name() == "WASAPI");
    match config.buffer_size() {
        SupportedBufferSize::Range { min, max } if !wasapi => Some((*min, *max)),
        _ => None,
    }
}

/// Opens `id` and streams channels `pair` (0-based, clamped to the device) as interleaved
/// stereo f32, plus `pair_b` into a second, frame-aligned ring when given. `alive` is cleared
/// when the device goes away.
pub(crate) fn open(
    id: &str,
    pair: (u16, u16),
    pair_b: Option<(u16, u16)>,
    buffer_frames: Option<u32>,
    alive: Arc<AtomicBool>,
    dropped: Arc<AtomicU64>,
) -> Result<(cpal::Stream, NewStream), cpal::Error> {
    let _guard = host_lock();
    let (device, id) = find(id)?;
    let supported = device.default_input_config()?;
    let config = supported.config();
    let channels = usize::from(config.channels.max(1));
    let last = channels - 1;
    let clamp = |(l, r): (u16, u16)| (usize::from(l).min(last), usize::from(r).min(last));
    let pick = clamp(pair);
    let pick_b = pair_b.map(clamp);
    let input_latency_us = Arc::new(AtomicU32::new(0));

    let try_build = |config: cpal::StreamConfig| {
        let (producer, consumer) = RingBuffer::new(ring_capacity(config.sample_rate));
        let (b, consumer_b) = match pick_b {
            Some(pick_b) => {
                let (p, c) = RingBuffer::new(ring_capacity(config.sample_rate));
                (Some((p, pick_b)), Some(c))
            }
            None => (None, None),
        };
        let args = (
            producer,
            channels,
            pick,
            b,
            dropped.clone(),
            input_latency_us.clone(),
        );
        let alive = alive.clone();
        let on_error = move |e: cpal::Error| {
            if matches!(
                e.kind(),
                ErrorKind::DeviceNotAvailable
                    | ErrorKind::StreamInvalidated
                    | ErrorKind::DeviceChanged
            ) {
                alive.store(false, Ordering::Relaxed);
            }
        };
        let stream = match supported.sample_format() {
            SampleFormat::F32 => build::<f32>(&device, config, args, on_error),
            SampleFormat::F64 => build::<f64>(&device, config, args, on_error),
            SampleFormat::I8 => build::<i8>(&device, config, args, on_error),
            SampleFormat::I16 => build::<i16>(&device, config, args, on_error),
            SampleFormat::I24 => build::<cpal::I24>(&device, config, args, on_error),
            SampleFormat::I32 => build::<i32>(&device, config, args, on_error),
            SampleFormat::U8 => build::<u8>(&device, config, args, on_error),
            SampleFormat::U16 => build::<u16>(&device, config, args, on_error),
            _ => Err(ErrorKind::UnsupportedConfig.into()),
        }?;
        Ok::<_, cpal::Error>((stream, consumer, consumer_b))
    };

    let fixed = buffer_frames
        .zip(fixed_range(&device, &supported))
        .map(|(n, (min, max))| cpal::StreamConfig {
            buffer_size: BufferSize::Fixed(n.clamp(min, max)),
            ..config
        });
    // ASIO drivers may also require a step cpal does not expose: fall back to the default size.
    let (stream, consumer, consumer_b) = match fixed.map(try_build) {
        Some(Ok(built)) => built,
        Some(Err(e)) => {
            tracing::warn!(%e, "buffer size refused, using the driver default");
            try_build(config)?
        }
        None => try_build(config)?,
    };
    stream.play()?;

    let info = StreamInfo {
        device_name: device
            .description()
            .map(|d| d.name().to_owned())
            .unwrap_or_else(|_| id.to_string()),
        sample_rate: config.sample_rate,
        buffer_frames: stream.buffer_size().ok(),
        channels: config.channels,
    };
    Ok((
        stream,
        NewStream {
            consumer_b,
            consumer,
            info,
            input_latency_us,
        },
    ))
}

type CallbackArgs = (
    Producer<f32>,
    usize,
    (usize, usize),
    Option<(Producer<f32>, (usize, usize))>,
    Arc<AtomicU64>,
    Arc<AtomicU32>,
);

fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    (mut producer, channels, (l, r), mut b, dropped, latency_us): CallbackArgs,
    on_error: impl FnMut(cpal::Error) + Send + 'static,
) -> Result<cpal::Stream, cpal::Error>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    device.build_input_stream::<T, _, _>(
        config,
        // Real-time thread: no allocation, lock, log or panic below.
        move |data: &[T], info: &cpal::InputCallbackInfo| {
            let ts = info.timestamp();
            // Saturates to 0 (unknown) where cpal's WASAPI `callback` instant precedes `capture`.
            let delay = ts.callback.duration_since(ts.capture).as_micros();
            latency_us.store(u32::try_from(delay).unwrap_or(u32::MAX), Ordering::Relaxed);
            let frames = data.len() / channels;
            let slots_b = b.as_ref().map_or(usize::MAX, |(p, _)| p.slots());
            let n = frames.min(producer.slots() / 2).min(slots_b / 2);
            if n < frames {
                dropped.fetch_add((frames - n) as u64, Ordering::Relaxed);
            }
            // B first: once a reader sees N frames in the main ring, B already holds them too.
            if let Some((pb, (bl, br))) = &mut b
                && let Ok(chunk) = pb.write_chunk_uninit(n * 2)
            {
                chunk.fill_from_iter(
                    data.chunks_exact(channels)
                        .flat_map(|f| [f[*bl].to_sample::<f32>(), f[*br].to_sample::<f32>()]),
                );
            }
            if let Ok(chunk) = producer.write_chunk_uninit(n * 2) {
                chunk.fill_from_iter(
                    data.chunks_exact(channels)
                        .flat_map(|f| [f[l].to_sample::<f32>(), f[r].to_sample::<f32>()]),
                );
            }
        },
        on_error,
        None,
    )
}

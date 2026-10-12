//! Input device enumeration and cpal stream setup.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{ErrorKind, FromSample, SampleFormat, SizedSample};
use rtrb::{Producer, RingBuffer};

use crate::{NewStream, StreamInfo, ring_capacity};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputDevice {
    /// Stable cpal device id (`host:id`), safe to persist.
    pub id: String,
    pub name: String,
    pub channels: u16,
}

pub fn list_input_devices() -> Vec<InputDevice> {
    let Ok(devices) = cpal::default_host().input_devices() else {
        return Vec::new();
    };
    devices
        .filter_map(|d| {
            let id = d.id().ok()?.to_string();
            let channels = d.default_input_config().ok()?.channels();
            let name = d
                .description()
                .map(|desc| desc.name().to_owned())
                .unwrap_or_else(|_| id.clone());
            Some(InputDevice { id, name, channels })
        })
        .collect()
}

/// Opens `id` and streams channels `pair` (0-based, clamped to the device) as interleaved
/// stereo f32. `alive` is cleared when the device goes away.
pub(crate) fn open(
    id: &str,
    pair: (u16, u16),
    alive: Arc<AtomicBool>,
    dropped: Arc<AtomicU64>,
) -> Result<(cpal::Stream, NewStream), cpal::Error> {
    let id: cpal::DeviceId = id.parse()?;
    let device = cpal::default_host()
        .device_by_id(&id)
        .ok_or(cpal::Error::from(ErrorKind::DeviceNotAvailable))?;
    let supported = device.default_input_config()?;
    let config = supported.config();
    let channels = usize::from(config.channels.max(1));
    let last = channels - 1;
    let pick = (usize::from(pair.0).min(last), usize::from(pair.1).min(last));
    let (producer, consumer) = RingBuffer::new(ring_capacity(config.sample_rate));

    let on_error = move |e: cpal::Error| {
        if matches!(
            e.kind(),
            ErrorKind::DeviceNotAvailable | ErrorKind::StreamInvalidated | ErrorKind::DeviceChanged
        ) {
            alive.store(false, Ordering::Relaxed);
        }
    };

    let args = (producer, channels, pick, dropped);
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
    Ok((stream, NewStream { consumer, info }))
}

type CallbackArgs = (Producer<f32>, usize, (usize, usize), Arc<AtomicU64>);

fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    (mut producer, channels, (l, r), dropped): CallbackArgs,
    on_error: impl FnMut(cpal::Error) + Send + 'static,
) -> Result<cpal::Stream, cpal::Error>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    device.build_input_stream::<T, _, _>(
        config,
        // Real-time thread: no allocation, lock, log or panic below.
        move |data: &[T], _| {
            let frames = data.len() / channels;
            let n = frames.min(producer.slots() / 2);
            if n < frames {
                dropped.fetch_add((frames - n) as u64, Ordering::Relaxed);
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

//! Analysis thread: drains the capture ring buffer hop by hop and publishes snapshots.

use std::sync::mpsc::{Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use ondes_audio::NewStream;
use ondes_dsp::level::{MeanSquare, peak};
use triple_buffer::{Output, TripleBuffer};

/// Analysis step in frames (5.3 ms at 48 kHz).
pub const HOP: usize = 256;
const RMS_TIME_CONSTANT_S: f32 = 0.3;

/// Latest analysis results. Plain data, overwritten in place (no allocation per hop).
#[derive(Clone, Copy, Debug, Default)]
pub struct Snapshot {
    /// Linear sample peak per channel since the UI last read a snapshot.
    pub peak: [f32; 2],
    /// Linear RMS per channel, 300 ms integration.
    pub rms: [f32; 2],
    /// Estimated capture time of the newest analysed sample.
    pub captured_at: Option<Instant>,
}

pub fn spawn(streams: Receiver<NewStream>) -> std::io::Result<Output<Snapshot>> {
    let (mut input, output) = TripleBuffer::new(&Snapshot::default()).split();
    thread::Builder::new()
        .name("ondes-analysis".into())
        .spawn(move || {
            let mut current: Option<NewStream> = None;
            let mut interleaved = [0f32; HOP * 2];
            let mut channel = [[0f32; HOP]; 2];
            let mut ms = [MeanSquare::new(RMS_TIME_CONSTANT_S, 48_000.0, HOP); 2];
            let mut peak_acc = [0f32; 2];
            loop {
                match streams.try_recv() {
                    Ok(s) => {
                        let rate = s.info.sample_rate as f32;
                        ms = [MeanSquare::new(RMS_TIME_CONSTANT_S, rate, HOP); 2];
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
                while s.consumer.pop_entire_slice(&mut interleaved).is_ok() {
                    for (i, frame) in interleaved.as_chunks::<2>().0.iter().enumerate() {
                        channel[0][i] = frame[0];
                        channel[1][i] = frame[1];
                    }
                    for c in 0..2 {
                        ms[c].push_block(&channel[c]);
                        peak_acc[c] = peak_acc[c].max(peak(&channel[c]));
                    }
                }

                let backlog = s.consumer.slots() / 2 + s.info.buffer_frames.unwrap_or(0) as usize;
                let age = Duration::from_secs_f64(backlog as f64 / f64::from(s.info.sample_rate));
                let snap = input.input_buffer_mut();
                snap.peak = peak_acc;
                snap.rms = [ms[0].rms(), ms[1].rms()];
                snap.captured_at = Instant::now().checked_sub(age);
                input.publish();
            }
        })?;
    Ok(output)
}

//! Needs a real input device: `cargo test -p auralis-audio -- --ignored`.

use std::time::{Duration, Instant};

use auralis_audio::{AudioInput, Selection, Source, Status, list_input_devices};

#[test]
#[ignore = "requires an audio input device"]
fn first_input_device_streams_samples() {
    let devices = list_input_devices();
    println!("{devices:#?}");
    let d = devices.first().expect("no input device");
    let (audio, streams) = AudioInput::start(Selection {
        source: Source::Device {
            id: d.id.clone(),
            name: d.name.clone(),
        },
        pair: (0, 1),
    })
    .unwrap();
    let mut stream = streams.recv_timeout(Duration::from_secs(5)).unwrap();
    println!("{:?}", stream.info);

    let start = Instant::now();
    let mut samples = 0;
    while start.elapsed() < Duration::from_millis(500) {
        samples += stream.consumer.slots();
        if let Ok(chunk) = stream.consumer.read_chunk(stream.consumer.slots()) {
            chunk.commit_all();
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let expected = stream.info.sample_rate as usize; // 0.5 s of stereo
    assert!(samples > expected / 2, "only {samples} samples in 0.5 s");
    assert!(matches!(audio.status(), Status::Running(_)));
}

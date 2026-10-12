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
        pair_b: None,
        buffer_frames: None,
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
    println!(
        "input latency: {} µs",
        stream
            .input_latency_us
            .load(std::sync::atomic::Ordering::Relaxed)
    );
    assert!(samples > expected / 2, "only {samples} samples in 0.5 s");
    assert!(matches!(audio.status(), Status::Running(_)));
}

#[test]
#[ignore = "requires an audio input device"]
fn comparison_pair_is_frame_aligned() {
    let d = list_input_devices()
        .into_iter()
        .next()
        .expect("no input device");
    let (audio, streams) = AudioInput::start(Selection {
        source: Source::Device {
            id: d.id,
            name: d.name,
        },
        pair: (0, 1),
        pair_b: Some((0, 1)),
        buffer_frames: None,
    })
    .unwrap();
    let mut stream = streams.recv_timeout(Duration::from_secs(5)).unwrap();
    let mut b = stream.consumer_b.take().expect("no B consumer");

    let drain = |c: &mut rtrb::Consumer<f32>| {
        let n = c.slots();
        c.read_chunk(n).unwrap().commit_all();
        n
    };
    let (mut total_a, mut total_b) = (0, 0);
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(500) {
        total_a += drain(&mut stream.consumer);
        total_b += drain(&mut b);
        std::thread::sleep(Duration::from_millis(10));
    }
    // Stop the stream, then collect what is left in both rings.
    drop(audio);
    std::thread::sleep(Duration::from_millis(300));
    total_a += drain(&mut stream.consumer);
    total_b += drain(&mut b);
    println!("A {total_a} samples, B {total_b} samples");
    assert!(total_a > 0);
    assert_eq!(total_a, total_b);
}

#[cfg(all(windows, feature = "asio"))]
#[test]
#[ignore = "requires an ASIO driver"]
fn lists_asio_devices() {
    // Opt-in: nothing from ASIO (no driver loaded) until the user enables it.
    auralis_audio::set_asio_enabled(false);
    assert!(list_input_devices().iter().all(|d| d.host != "ASIO"));
    auralis_audio::set_asio_enabled(true);
    let asio: Vec<_> = list_input_devices()
        .into_iter()
        .filter(|d| d.host == "ASIO")
        .collect();
    for d in &asio {
        println!(
            "{d:?} buffer range {:?}",
            auralis_audio::buffer_size_range(&d.id)
        );
    }
    println!("{} ASIO input(s)", asio.len());
}

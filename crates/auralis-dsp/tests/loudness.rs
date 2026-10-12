use auralis_dsp::level::{SILENCE_DB, peak, to_db};
use auralis_dsp::loudness::Loudness;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::f64::consts::{FRAC_PI_4, TAU};

/// Counts allocations of the current thread only, so parallel tests don't interfere.
struct CountingAlloc;

thread_local! {
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.with(|a| a.set(a.get() + 1));
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

/// Computed in f64: f32 phase error over seconds of signal would blur the exact sample peaks.
fn sine(freq: f64, peak_db: f64, rate: u32, seconds: f64, phase: f64) -> Vec<f32> {
    let amplitude = 10f64.powf(peak_db / 20.0);
    (0..(f64::from(rate) * seconds) as usize)
        .map(|n| (amplitude * (TAU * freq * n as f64 / f64::from(rate) + phase).sin()) as f32)
        .collect()
}

fn reference_sine_reads_minus_23_lufs(rate: u32) {
    let s = sine(1000.0, -23.0, rate, 12.0, 0.0);
    let mut l = Loudness::new(rate);
    for block in s.chunks(rate as usize / 100) {
        l.push(block, block);
    }
    let integrated = l.integrated().unwrap();
    assert!((integrated + 23.0).abs() <= 0.1, "integrated {integrated}");
    let momentary = l.momentary().unwrap();
    assert!((momentary + 23.0).abs() <= 0.2, "momentary {momentary}");
    let short_term = l.short_term().unwrap();
    assert!((short_term + 23.0).abs() <= 0.2, "short-term {short_term}");
    assert!((l.duration_s() - 12.0).abs() < 1e-6);
    assert!((l.true_peak_max_db() + 23.0).abs() < 0.1);
    // A steady sine has no loudness range.
    assert!(l.range().unwrap() < 0.5);
}

#[test]
fn stereo_1khz_sine_at_minus_23_dbfs_reads_minus_23_lufs_at_48k() {
    reference_sine_reads_minus_23_lufs(48_000);
}

#[test]
fn stereo_1khz_sine_at_minus_23_dbfs_reads_minus_23_lufs_at_44k1() {
    reference_sine_reads_minus_23_lufs(44_100);
}

#[test]
fn silence_has_no_loudness_and_silent_true_peak() {
    let s = vec![0.0; 48_000 * 4];
    let mut l = Loudness::new(48_000);
    l.push(&s, &s);
    assert_eq!(l.momentary(), None);
    assert_eq!(l.short_term(), None);
    assert_eq!(l.integrated(), None);
    assert_eq!(l.true_peak_max_db(), SILENCE_DB);
}

#[test]
fn momentary_is_none_until_its_window_is_filled() {
    let s = sine(1000.0, -23.0, 48_000, 0.3, 0.0);
    let mut l = Loudness::new(48_000);
    l.push(&s, &s);
    assert_eq!(l.momentary(), None);
}

#[test]
fn true_peak_catches_the_inter_sample_peak_of_a_quarter_rate_sine() {
    // fs/4 at 45°: every sample lands at ±0.707 (−3.01 dBFS) while the wave peaks at 0 dBFS.
    let s = sine(12_000.0, 0.0, 48_000, 1.0, FRAC_PI_4);
    let sample_peak_db = to_db(peak(&s));
    assert!((sample_peak_db + 3.01).abs() < 0.01);
    let mut l = Loudness::new(48_000);
    l.push(&s, &s);
    let true_peak = l.true_peak_max_db();
    assert!(true_peak >= sample_peak_db + 0.5, "true peak {true_peak}");
    assert!(true_peak.abs() < 0.5, "true peak {true_peak}");
}

#[test]
fn true_peak_is_the_max_over_both_channels() {
    let loud = sine(1000.0, -6.0, 48_000, 1.0, 0.0);
    let quiet = sine(1000.0, -20.0, 48_000, 1.0, 0.0);
    let mut l = Loudness::new(48_000);
    l.push(&quiet, &loud);
    assert!((l.true_peak_max_db() + 6.0).abs() < 0.1);
}

#[test]
fn reset_clears_integrated_true_peak_and_duration() {
    let s = sine(1000.0, -10.0, 48_000, 5.0, 0.0);
    let mut l = Loudness::new(48_000);
    l.push(&s, &s);
    assert!(l.integrated().is_some());

    l.reset();
    assert_eq!(l.integrated(), None);
    assert_eq!(l.range(), None);
    assert_eq!(l.true_peak_max_db(), SILENCE_DB);
    assert_eq!(l.duration_s(), 0.0);
    // Live windows keep reading the signal across a reset.
    assert!((l.momentary().unwrap() + 10.0).abs() < 0.2);
    assert!((l.short_term().unwrap() + 10.0).abs() < 0.2);

    let quieter = sine(1000.0, -30.0, 48_000, 1.0, 0.0);
    l.push(&quieter, &quieter);
    assert!((l.duration_s() - 1.0).abs() < 1e-6);
    assert!((l.integrated().unwrap() + 30.0).abs() < 0.1);
    assert!((l.true_peak_max_db() + 30.0).abs() < 0.1);
}

#[test]
fn integrated_is_independent_of_block_sizes() {
    let mut s = sine(1000.0, -18.0, 48_000, 4.0, 0.0);
    s.extend(sine(440.0, -30.0, 48_000, 4.0, 0.0));
    let mut whole = Loudness::new(48_000);
    whole.push(&s, &s);

    let mut ragged = Loudness::new(48_000);
    let sizes = [1, 7, 480, 4096, 333, 64, 19_200, 2];
    let (mut start, mut i) = (0, 0);
    while start < s.len() {
        let end = (start + sizes[i % sizes.len()]).min(s.len());
        ragged.push(&s[start..end], &s[start..end]);
        (start, i) = (end, i + 1);
    }

    let (a, b) = (whole.integrated().unwrap(), ragged.integrated().unwrap());
    assert!((a - b).abs() <= 0.01, "{a} vs {b}");
    assert_eq!(whole.duration_s(), ragged.duration_s());
}

#[test]
fn push_does_not_allocate() {
    let s = sine(1000.0, -20.0, 48_000, 5.0, 0.0);
    let mut l = Loudness::new(48_000);
    l.push(&s[..480], &s[..480]);
    let before = ALLOCATIONS.with(Cell::get);
    for block in s.chunks(480) {
        l.push(block, block);
    }
    assert_eq!(ALLOCATIONS.with(Cell::get), before);
}

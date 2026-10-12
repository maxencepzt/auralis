//! Retroactive recorder: the analysis thread keeps the last 30 s of stereo audio; on request
//! a copy is written to a WAV file on a background thread.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{SystemTime, UNIX_EPOCH};

pub const RECORD_SECONDS: f32 = 30.0;

/// Path of the written file, or a French error message for the UI.
pub type SaveResult = Result<PathBuf, String>;

/// Ring of the last [`RECORD_SECONDS`] of stereo audio. `push` never allocates.
pub struct Recorder {
    sample_rate: u32,
    left: Vec<f32>,
    right: Vec<f32>,
    /// Next frame to overwrite.
    pos: usize,
    /// Valid frames, up to the ring length.
    filled: usize,
}

impl Recorder {
    pub fn new(sample_rate: u32) -> Self {
        let len = ((RECORD_SECONDS * sample_rate as f32) as usize).max(1);
        Self {
            sample_rate,
            left: vec![0.0; len],
            right: vec![0.0; len],
            pos: 0,
            filled: 0,
        }
    }

    /// Planar stereo block of any length.
    pub fn push(&mut self, left: &[f32], right: &[f32]) {
        let n = left.len().min(right.len());
        let cap = self.left.len();
        write_ring(&mut self.left, self.pos, &left[..n]);
        write_ring(&mut self.right, self.pos, &right[..n]);
        self.pos = (self.pos + n) % cap;
        self.filled = (self.filled + n).min(cap);
    }

    /// Copies what is buffered (oldest first; less than 30 s right after start) and writes it
    /// to a new timestamped 32-bit float WAV in [`output_dir`] on a background thread; the
    /// result is sent on `done`. Allocates (it is called on a user click, not per block).
    pub fn save(&self, done: mpsc::Sender<SaveResult>) {
        let samples = self.interleaved();
        let sample_rate = self.sample_rate;
        let on_spawn_error = done.clone();
        let spawned = std::thread::Builder::new()
            .name("auralis-recorder".into())
            .spawn(move || {
                let path = unique_path(&output_dir());
                let result = write_wav(&path, sample_rate, &samples).map(|()| path);
                let _ = done.send(result);
            });
        if let Err(e) = spawned {
            let _ =
                on_spawn_error.send(Err(format!("Impossible de lancer l'enregistrement : {e}")));
        }
    }

    /// Buffered frames, oldest first, as interleaved L/R.
    fn interleaved(&self) -> Vec<f32> {
        let cap = self.left.len();
        let start = (self.pos + cap - self.filled) % cap;
        let mut out = Vec::with_capacity(self.filled * 2);
        for i in 0..self.filled {
            let j = (start + i) % cap;
            out.push(self.left[j]);
            out.push(self.right[j]);
        }
        out
    }
}

/// Writes `src` into `ring` starting at `pos`, wrapping; only the tail is kept if `src` is
/// longer than the ring (it then lands where a sequence of shorter pushes would put it).
fn write_ring(ring: &mut [f32], pos: usize, src: &[f32]) {
    let cap = ring.len();
    let skip = src.len().saturating_sub(cap);
    let src = &src[skip..];
    let pos = (pos + skip) % cap;
    let first = src.len().min(cap - pos);
    ring[pos..pos + first].copy_from_slice(&src[..first]);
    ring[..src.len() - first].copy_from_slice(&src[first..]);
}

/// The user's Music folder + "Auralis" (created if needed), or the OS config dir as fallback.
pub fn output_dir() -> PathBuf {
    let dir = directories::UserDirs::new()
        .and_then(|u| u.audio_dir().map(|d| d.join("Auralis")))
        .or_else(|| {
            directories::ProjectDirs::from("app", "Auralis", "Auralis")
                .map(|p| p.config_dir().join("recordings"))
        })
        .unwrap_or_else(|| PathBuf::from("Auralis"));
    // A failure here surfaces as a write error in `write_wav`.
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// `dir/Auralis YYYY-MM-DD HHhMMmSS.wav`, with a " (n)" suffix if that name is taken.
fn unique_path(dir: &Path) -> PathBuf {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let stamp = format_timestamp(secs);
    let mut path = dir.join(format!("Auralis {stamp}.wav"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("Auralis {stamp} ({n}).wav"));
        n += 1;
    }
    path
}

/// `YYYY-MM-DD HHhMMmSS` in UTC.
// shortcut: UTC, not local time (no tz database without chrono); upgrade if users complain.
fn format_timestamp(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}h{:02}m{:02}",
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    )
}

/// 32-bit float stereo WAV of interleaved samples.
fn write_wav(path: &Path, sample_rate: u32, interleaved: &[f32]) -> Result<(), String> {
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let err = |e: hound::Error| format!("Impossible d'écrire {} : {e}", path.display());
    let mut writer = hound::WavWriter::create(path, spec).map_err(err)?;
    for &s in interleaved {
        writer.write_sample(s).map_err(err)?;
    }
    writer.finalize().map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp(from: usize, n: usize) -> Vec<f32> {
        (from..from + n).map(|i| i as f32).collect()
    }

    fn deinterleave(v: &[f32]) -> (Vec<f32>, Vec<f32>) {
        (
            v.iter().step_by(2).copied().collect(),
            v.iter().skip(1).step_by(2).copied().collect(),
        )
    }

    #[test]
    fn wrap_around_keeps_newest_in_order() {
        let sr = 100;
        let cap = (RECORD_SECONDS * sr as f32) as usize;
        let mut r = Recorder::new(sr);
        let total = cap * 2 + 37;
        let all = ramp(0, total);
        let neg: Vec<f32> = all.iter().map(|x| -x).collect();
        for (l, rr) in all.chunks(64).zip(neg.chunks(64)) {
            r.push(l, rr);
        }
        let (l, rr) = deinterleave(&r.interleaved());
        assert_eq!(l, ramp(total - cap, cap));
        assert_eq!(rr, l.iter().map(|x| -x).collect::<Vec<_>>());
    }

    #[test]
    fn partial_fill_saves_only_pushed() {
        let mut r = Recorder::new(100);
        r.push(&ramp(0, 50), &ramp(1000, 50));
        r.push(&ramp(50, 25), &ramp(1050, 25));
        let (l, rr) = deinterleave(&r.interleaved());
        assert_eq!(l, ramp(0, 75));
        assert_eq!(rr, ramp(1000, 75));
    }

    #[test]
    fn block_larger_than_ring_keeps_tail() {
        let sr = 10;
        let cap = (RECORD_SECONDS * sr as f32) as usize;
        let mut r = Recorder::new(sr);
        r.push(&ramp(0, 7), &ramp(0, 7)); // offset the write position first
        let big = ramp(7, cap * 3 + 5);
        r.push(&big, &big);
        r.push(&ramp(7 + cap * 3 + 5, 3), &ramp(7 + cap * 3 + 5, 3));
        let (l, _) = deinterleave(&r.interleaved());
        let end = 7 + cap * 3 + 5 + 3;
        assert_eq!(l, ramp(end - cap, cap));
    }

    #[test]
    fn wav_round_trip() {
        let mut r = Recorder::new(48_000);
        r.push(&[0.5, -0.25, 1.0], &[0.125, 0.0, -1.0]);
        let dir = std::env::temp_dir().join(format!("auralis-recorder-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = unique_path(&dir);
        let samples = r.interleaved();
        write_wav(&path, 48_000, &samples).unwrap();

        let mut reader = hound::WavReader::open(&path).unwrap();
        let spec = reader.spec();
        assert_eq!(spec.sample_rate, 48_000);
        assert_eq!(spec.channels, 2);
        assert_eq!(spec.sample_format, hound::SampleFormat::Float);
        let read: Vec<f32> = reader.samples::<f32>().map(Result::unwrap).collect();
        assert_eq!(read, samples);
        drop(reader);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn timestamp_format() {
        assert_eq!(format_timestamp(0), "1970-01-01 00h00m00");
        assert_eq!(format_timestamp(1_700_000_000), "2023-11-14 22h13m20");
        assert_eq!(format_timestamp(951_782_400), "2000-02-29 00h00m00");
    }
}

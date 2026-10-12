//! Sample peak, RMS and meter ballistics.

/// Floor used for silence so meters and math never see `-inf`.
pub const SILENCE_DB: f32 = -120.0;

pub fn to_db(amplitude: f32) -> f32 {
    if amplitude > 1e-6 {
        20.0 * amplitude.log10()
    } else {
        SILENCE_DB
    }
}

pub fn peak(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0, |m, s| m.max(s.abs()))
}

/// Unweighted RMS (a full-scale sine reads −3.01 dBFS, no AES-17 offset).
pub fn rms(samples: &[f32]) -> f32 {
    mean_square(samples).sqrt()
}

fn mean_square(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum / samples.len() as f64) as f32
}

/// Exponentially smoothed mean square, updated once per block (meter RMS integration).
#[derive(Clone, Copy, Debug)]
pub struct MeanSquare {
    alpha: f32,
    value: f32,
}

impl MeanSquare {
    pub fn new(time_constant_s: f32, sample_rate: f32, block_len: usize) -> Self {
        let alpha = 1.0 - (-(block_len as f32) / (time_constant_s * sample_rate)).exp();
        Self { alpha, value: 0.0 }
    }

    pub fn push_block(&mut self, block: &[f32]) {
        self.value += self.alpha * (mean_square(block) - self.value);
    }

    pub fn rms(&self) -> f32 {
        self.value.sqrt()
    }

    pub fn reset(&mut self) {
        self.value = 0.0;
    }
}

/// Display smoothing in dB: instant rise, linear fall.
#[derive(Clone, Debug)]
pub struct Ballistics {
    fall_db_per_s: f32,
    value: f32,
}

impl Ballistics {
    pub fn new(fall_db_per_s: f32) -> Self {
        Self {
            fall_db_per_s,
            value: SILENCE_DB,
        }
    }

    pub fn update(&mut self, target_db: f32, dt_s: f32) -> f32 {
        self.value = target_db.max(self.value - self.fall_db_per_s * dt_s);
        self.value
    }
}

//! What is done to speech on its way to the speakers: S sounds are softened, and
//! it is brought to the device's own rate.

use std::collections::VecDeque;
use std::f32::consts::PI;

/// Where the hiss of an S begins.
const HISS_FROM: f32 = 4_000.0;
/// Hiss is let through whole up to this much of what is below it. Vowels stay under it.
const HISS_ALLOWED: f32 = 0.5;
/// The most that is taken off: half, 6 dB. More, and it starts to lisp.
const HISS_LEAST: f32 = 0.5;

/// Turns the top of the sound down while an S is being said, and only then.
pub struct Softener {
    split: f32,
    low: f32,
    attack: f32,
    release: f32,
    body: f32,
    hiss: f32,
}

impl Softener {
    pub fn new(rate: u32) -> Self {
        let rate = rate as f32;
        let g = (PI * HISS_FROM / rate).tan();
        let per_sample = |seconds: f32| 1.0 - (-1.0 / (seconds * rate)).exp();
        Self { split: g / (1.0 + g), low: 0.0, attack: per_sample(0.001), release: per_sample(0.015), body: 0.0, hiss: 0.0 }
    }

    pub fn soften(&mut self, sample: f32) -> f32 {
        let step = (sample - self.low) * self.split;
        let body = self.low + step;
        self.low = body + step;
        let hiss = sample - body;
        for (level, now) in [(&mut self.body, body.abs()), (&mut self.hiss, hiss.abs())] {
            *level += (now - *level) * if now > *level { self.attack } else { self.release };
        }
        let gain = (self.body * HISS_ALLOWED / self.hiss.max(1e-6)).clamp(HISS_LEAST, 1.0);
        // Next to silence there is nothing to soften.
        if self.hiss < 1e-4 { sample } else { body + hiss * gain }
    }
}

/// Input samples each output sample is made from.
const TAPS: usize = 48;

/// Changes the sample rate with a windowed sinc. Rodio would draw straight lines
/// between the samples, which mirrors every S above 12 kHz as a harsh hiss.
pub struct Resampler {
    /// One set of weights for each place an output sample can have between two input samples.
    weights: Vec<[f32; TAPS]>,
    recent: VecDeque<f32>,
    step: usize,
    at: usize,
}

impl Resampler {
    pub fn new(from: u32, to: u32) -> Self {
        let (mut a, mut b) = (from, to);
        while b != 0 {
            (a, b) = (b, a % b);
        }
        let places = (to / a) as usize;
        let cutoff = (to as f32 / from as f32).min(1.0);
        let weights = (0..places).map(|place| Self::weigh(place as f32 / places as f32, cutoff)).collect();
        Self { weights, recent: vec![0.0; TAPS].into(), step: (from / a) as usize, at: 0 }
    }

    fn weigh(between: f32, cutoff: f32) -> [f32; TAPS] {
        let half = (TAPS / 2) as f32;
        let mut weights = std::array::from_fn(|i| {
            let x = i as f32 - (half - 1.0) - between;
            let sinc = if x == 0.0 { 1.0 } else { (PI * x * cutoff).sin() / (PI * x * cutoff) };
            // Blackman
            let window = 0.42 + 0.5 * (PI * x / half).cos() + 0.08 * (2.0 * PI * x / half).cos();
            sinc * window
        });
        let sum: f32 = weights.iter().sum();
        weights.iter_mut().for_each(|w| *w /= sum);
        weights
    }

    /// The next output sample, taking as much from `input` as it needs.
    pub fn next(&mut self, mut input: impl FnMut() -> f32) -> f32 {
        let sample = self.recent.iter().zip(&self.weights[self.at]).map(|(s, w)| s * w).sum();
        self.at += self.step;
        while self.at >= self.weights.len() {
            self.at -= self.weights.len();
            self.recent.pop_front();
            self.recent.push_back(input());
        }
        sample
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(frequency: f32, rate: u32, samples: usize) -> Vec<f32> {
        (0..samples).map(|i| (2.0 * PI * frequency * i as f32 / rate as f32).sin() * 0.5).collect()
    }

    /// How much of `frequency` there is in `sound`.
    fn amount(sound: &[f32], frequency: f32, rate: u32) -> f32 {
        let (mut re, mut im) = (0.0, 0.0);
        for (i, s) in sound.iter().enumerate() {
            let angle = 2.0 * std::f64::consts::PI * frequency as f64 * i as f64 / rate as f64;
            re += *s as f64 * angle.cos();
            im += *s as f64 * angle.sin();
        }
        (2.0 * re.hypot(im) / sound.len() as f64) as f32
    }

    #[test]
    fn a_new_rate_keeps_the_sound_and_adds_no_mirror_of_it() {
        for rate in [44_100, 48_000, 96_000] {
            for frequency in [400.0, 9_000.0] {
                let mut input = tone(frequency, 24_000, 30_000).into_iter();
                let mut resampler = Resampler::new(24_000, rate);
                let out: Vec<f32> = (0..rate).map(|_| resampler.next(|| input.next().unwrap())).collect();
                let out = &out[rate as usize / 10..];
                assert!((amount(out, frequency, rate) - 0.5).abs() < 0.01, "{frequency} at {rate}");
                assert!(amount(out, 24_000.0 - frequency, rate) < 0.001, "the mirror of {frequency} at {rate}");
            }
        }
        let mut input = tone(400.0, 24_000, 200).into_iter();
        let mut same = Resampler::new(24_000, 24_000);
        let out: Vec<f32> = (0..150).map(|_| same.next(|| input.next().unwrap())).collect();
        let late = TAPS / 2 + 1;
        assert!(out[late..].iter().zip(tone(400.0, 24_000, 200)).all(|(a, b)| (a - b).abs() < 1e-4));
    }

    #[test]
    fn only_hiss_is_softened() {
        let soften = |sound: &[f32]| {
            let mut softener = Softener::new(24_000);
            sound.iter().map(|&s| softener.soften(s)).collect::<Vec<_>>()
        };
        let vowel = tone(300.0, 24_000, 24_000);
        // Any sound that starts at once starts with a click, which is hiss too.
        assert!(soften(&vowel).iter().zip(&vowel).skip(100).all(|(a, b)| (a - b).abs() < 0.01));
        let hiss = amount(&soften(&tone(8_000.0, 24_000, 24_000)), 8_000.0, 24_000);
        assert!((0.24..0.36).contains(&hiss), "{hiss}");
    }
}

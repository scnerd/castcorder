use std::f64::consts::PI;

/// Changes the sample rate of one channel. It takes pieces of any size and gives the same result.
pub struct Resampler {
    from: u64,
    to: u64,
    /// Filter weights for every place an output sample can fall between two input samples.
    weights: Vec<Vec<f64>>,
    /// How many input samples on each side an output sample is made from.
    reach: usize,
    /// Input still needed. Starts with quiet, as if that came before the file.
    held: Vec<f64>,
    /// Input samples dropped from the front of `held`.
    dropped: u64,
    /// Real input samples so far.
    taken: u64,
    /// Output samples so far.
    given: u64,
}

impl Resampler {
    /// From one rate to another, in samples a second.
    pub fn new(from: u32, to: u32) -> Self {
        /// Zero crossings of the filter on each side: enough that speech is not coloured.
        const CROSSINGS: f64 = 16.0;
        let shared = gcd(from.into(), to.into());
        let (from, to) = (u64::from(from) / shared, u64::from(to) / shared);
        // A little under the highest pitch both rates can hold, as a share of the input rate.
        let cutoff = 0.46 * (to as f64 / from as f64).min(1.0);
        let half = CROSSINGS / (2.0 * cutoff);
        let reach = half.ceil() as usize;
        let weights = (0..to)
            .map(|phase| {
                let between = phase as f64 / to as f64;
                let mut weights: Vec<f64> = (0..2 * reach)
                    .map(|i| {
                        let x = i as f64 - (reach as f64 - 1.0) - between;
                        let window = 0.5 + 0.5 * (PI * (x / half).clamp(-1.0, 1.0)).cos();
                        sinc(2.0 * cutoff * x) * window
                    })
                    .collect();
                let sum: f64 = weights.iter().sum();
                weights.iter_mut().for_each(|w| *w /= sum);
                weights
            })
            .collect();
        Self {
            from,
            to,
            weights,
            reach,
            held: vec![0.0; reach - 1],
            dropped: 0,
            taken: 0,
            given: 0,
        }
    }

    /// Takes the next input and adds what it completes to `out`.
    pub fn push(&mut self, input: &[f64], out: &mut Vec<f32>) {
        self.taken += input.len() as u64;
        self.held.extend_from_slice(input);
        self.give(out);
    }

    /// Adds the last of the output, as if quiet came after the input.
    pub fn finish(mut self, out: &mut Vec<f32>) {
        self.held.resize(self.held.len() + self.reach, 0.0);
        self.give(out);
    }

    fn give(&mut self, out: &mut Vec<f32>) {
        loop {
            let place = self.given * self.from;
            if place >= self.taken * self.to {
                break;
            }
            let start = (place / self.to - self.dropped) as usize;
            let Some(window) = self.held.get(start..start + 2 * self.reach) else {
                break;
            };
            let weights = &self.weights[(place % self.to) as usize];
            let sample: f64 = window.iter().zip(weights).map(|(s, w)| s * w).sum();
            out.push(sample as f32);
            self.given += 1;
        }
        let done = (self.given * self.from / self.to - self.dropped) as usize;
        let done = done.min(self.held.len());
        self.held.drain(..done);
        self.dropped += done as u64;
    }
}

fn sinc(x: f64) -> f64 {
    if x == 0.0 {
        1.0
    } else {
        (PI * x).sin() / (PI * x)
    }
}

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 { a } else { gcd(b, a % b) }
}

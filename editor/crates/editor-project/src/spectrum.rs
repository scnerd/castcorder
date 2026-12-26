use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};
use std::sync::Arc;

/// How many rows a picture of the frequencies has.
pub const ROWS: usize = 96;

/// The lowest and the highest frequency in it, in Hz.
const LOW: f64 = 60.0;
const HIGH: f64 = 12_000.0;

/// How much quieter than the loudest something can be and still be seen, in dB.
const RANGE: f64 = 65.0;

/// Which frequencies a sound is made of, as loud as they are to an ear (V2).
pub struct Spectrum {
    fft: Arc<dyn Fft<f64>>,
    window: Vec<f64>,
    /// The bins of each row, and how much more or less the ear hears of them.
    rows: Vec<(usize, usize, f64)>,
    held: Vec<Complex<f64>>,
}

impl Spectrum {
    /// For sound with `rate` samples a second.
    pub fn new(rate: u32) -> Self {
        // About 25 ms: long enough to tell voices apart, and short enough to see a click.
        let size = (rate / 60).next_power_of_two().max(64) as usize;
        let turn = std::f64::consts::TAU / size as f64;
        let window = (0..size).map(|i| 0.5 - 0.5 * (turn * i as f64).cos());
        let mel = |hz: f64| (1.0 + hz / 700.0).ln();
        let high = HIGH.min(f64::from(rate) / 2.0);
        let edge = |row: usize| {
            let at = mel(LOW) + (mel(high) - mel(LOW)) * row as f64 / ROWS as f64;
            700.0 * (at.exp() - 1.0)
        };
        let bin = |hz: f64| (hz / f64::from(rate) * size as f64).round() as usize;
        let rows = (0..ROWS).map(|row| {
            let (from, to) = (edge(row), edge(row + 1));
            let first = bin(from).min(size / 2 - 1);
            (
                first,
                bin(to).clamp(first + 1, size / 2),
                ear(f64::midpoint(from, to)),
            )
        });
        Self {
            fft: FftPlanner::new().plan_fft_forward(size),
            window: window.collect(),
            rows: rows.collect(),
            held: Vec::new(),
        }
    }

    /// How many samples one look takes.
    pub fn size(&self) -> usize {
        self.window.len()
    }

    /// How loud each row is in one look, in dB, the lowest frequency first.
    pub fn look(&mut self, samples: &[f64], loud: &mut [f64; ROWS]) {
        self.held.clear();
        let shaped = samples.iter().zip(&self.window).map(|(s, w)| s * w);
        self.held.extend(shaped.map(|re| Complex { re, im: 0.0 }));
        self.held.resize(self.window.len(), Complex::default());
        self.fft.process(&mut self.held);
        // A full tone comes to 0 dB.
        let whole = 4.0 / self.window.len() as f64;
        for (out, (from, to, ear)) in loud.iter_mut().zip(&self.rows) {
            let power = self.held[*from..*to].iter().map(Complex::norm_sqr);
            let top = power.fold(0.0, f64::max).sqrt() * whole;
            *out = 20.0 * top.max(1e-9).log10() + ear;
        }
    }
}

/// How much louder or quieter than a tone of 1 kHz one of `hz` seems, in dB (the A-weighting).
fn ear(hz: f64) -> f64 {
    let f = hz * hz;
    let top = 12_194.0_f64.powi(2) * f * f;
    let low = (f + 20.6_f64.powi(2)) * (f + 12_194.0_f64.powi(2));
    let mid = ((f + 107.7_f64.powi(2)) * (f + 737.9_f64.powi(2))).sqrt();
    20.0 * (top / (low * mid)).log10() + 2.0
}

/// A shade for how loud something is, if `loudest` is the brightest there is.
pub fn shade(loud: f64, loudest: f64) -> u8 {
    (((loud - loudest) / RANGE + 1.0) * 255.0).clamp(0.0, 255.0) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(spectrum: &mut Spectrum, hz: f64) -> (usize, f64) {
        let turn = std::f64::consts::TAU * hz / 48_000.0;
        let tone: Vec<f64> = (0..spectrum.size())
            .map(|i| (turn * i as f64).sin())
            .collect();
        let mut loud = [0.0; ROWS];
        spectrum.look(&tone, &mut loud);
        let top = (0..ROWS)
            .max_by(|a, b| loud[*a].total_cmp(&loud[*b]))
            .unwrap();
        (top, loud[top])
    }

    #[test]
    fn a_tone_is_at_its_height_and_as_loud_as_it_seems() {
        let mut spectrum = Spectrum::new(48_000);
        assert_eq!(spectrum.size(), 1024);
        let (low, deep) = row(&mut spectrum, 100.0);
        let (mid, plain) = row(&mut spectrum, 1000.0);
        let (high, _) = row(&mut spectrum, 8000.0);
        assert!(low < mid && mid < high && high < ROWS);
        assert!(plain.abs() < 2.0, "{plain}");
        assert!((deep + 19.0).abs() < 4.0, "{deep}");
    }

    #[test]
    fn silence_is_dark() {
        let mut loud = [0.0; ROWS];
        Spectrum::new(16_000).look(&[0.0; 512], &mut loud);
        assert!(loud.iter().all(|l| shade(*l, -20.0) == 0));
        assert_eq!(shade(-20.0, -20.0), 255);
    }
}

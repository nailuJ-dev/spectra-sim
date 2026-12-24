//! CP-OFDM with Gray-mapped QAM, its demodulator and bit error rates.
//!
//! The constellations are those of 3GPP TS 38.211 clause 5.1, except BPSK,
//! which is the real antipodal pair. Subcarrier `k` of `n` sits at
//! `(k - n / 2) * spacing` (integer division), so the useful symbol of length
//! `1 / spacing` is periodic and its tail is a true cyclic prefix.

use serde::{Deserialize, Serialize};

use crate::{db_to_linear, Complex64, DeterministicRng, Result, SimError};

const MAX_BER_BITS: usize = 20_000_000;

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Modulation {
    Bpsk,
    Qpsk,
    Qam16,
    Qam64,
    Qam256,
}

impl Modulation {
    pub const ALL: [Modulation; 5] = [
        Self::Bpsk,
        Self::Qpsk,
        Self::Qam16,
        Self::Qam64,
        Self::Qam256,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Bpsk => "bpsk",
            Self::Qpsk => "qpsk",
            Self::Qam16 => "qam16",
            Self::Qam64 => "qam64",
            Self::Qam256 => "qam256",
        }
    }

    pub fn bits_per_symbol(self) -> u32 {
        match self {
            Self::Bpsk => 1,
            Self::Qpsk => 2,
            Self::Qam16 => 4,
            Self::Qam64 => 6,
            Self::Qam256 => 8,
        }
    }

    /// Bits carried by one of the I or Q axes.
    fn axis_bits(self) -> u32 {
        (self.bits_per_symbol() / 2).max(1)
    }

    /// Factor that gives the constellation a unit mean power.
    fn scale(self) -> f64 {
        let levels = f64::from(1_u32 << self.axis_bits());
        match self {
            Self::Bpsk => 1.0,
            _ => (3.0 / (2.0 * (levels * levels - 1.0))).sqrt(),
        }
    }

    /// Unscaled amplitude of an axis; bit `i` of `bits` is its `i`-th bit.
    fn level(self, bits: u32) -> f64 {
        let count = self.axis_bits();
        let sign = |i: u32| if (bits >> i) & 1 == 0 { 1 } else { -1 };
        // Nested form of TS 38.211: (1-2b0)(2^(n-1) - (1-2b1)(... - (1-2b(n-1)))).
        let mut inner = 1_i32;
        for i in (1..count).rev() {
            inner = (1 << (count - i)) - sign(i) * inner;
        }
        f64::from(sign(0) * inner)
    }

    /// Constellation point of the low `bits_per_symbol` bits of `bits`. Even
    /// bits go to the I axis and odd bits to the Q axis, as in TS 38.211.
    pub fn symbol(self, bits: u32) -> Complex64 {
        if self == Self::Bpsk {
            return Complex64::new(self.level(bits & 1), 0.0);
        }
        let (mut i, mut q) = (0, 0);
        for n in 0..self.axis_bits() {
            i |= ((bits >> (2 * n)) & 1) << n;
            q |= ((bits >> (2 * n + 1)) & 1) << n;
        }
        let scale = self.scale();
        Complex64::new(self.level(i) * scale, self.level(q) * scale)
    }

    /// Bits of the nearest constellation point.
    pub fn hard_decision(self, value: Complex64) -> u32 {
        if self == Self::Bpsk {
            return u32::from(value.re < 0.0);
        }
        let nearest = |x: f64| {
            (0..1_u32 << self.axis_bits())
                .min_by(|a, b| {
                    let distance = |v: u32| (x - self.level(v) * self.scale()).abs();
                    distance(*a).total_cmp(&distance(*b))
                })
                .unwrap_or(0)
        };
        let (i, q) = (nearest(value.re), nearest(value.im));
        (0..self.axis_bits()).fold(0, |bits, n| {
            bits | (((i >> n) & 1) << (2 * n)) | (((q >> n) & 1) << (2 * n + 1))
        })
    }

    /// Exact bit error rate of the Gray-mapped constellation in additive white
    /// Gaussian noise, for `eb_n0_db` per information bit (cyclic prefix
    /// energy not counted).
    pub fn theoretical_ber(self, eb_n0_db: f64) -> Result<f64> {
        if !eb_n0_db.is_finite() {
            return Err(SimError::NonFinite);
        }
        let es_n0 = db_to_linear(eb_n0_db) * f64::from(self.bits_per_symbol());
        // Each axis is a PAM signal in noise of variance N0 / 2.
        let sigma = (0.5 / es_n0).sqrt();
        let count = 1_u32 << self.axis_bits();
        let scale = self.scale();
        let mut levels: Vec<(f64, u32)> = (0..count)
            .map(|bits| (self.level(bits) * scale, bits))
            .collect();
        levels.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut errors = 0.0;
        for (sent, sent_bits) in &levels {
            for (j, (_, decided)) in levels.iter().enumerate() {
                let wrong = (sent_bits ^ decided).count_ones();
                if wrong == 0 {
                    continue;
                }
                let low = if j == 0 {
                    f64::NEG_INFINITY
                } else {
                    0.5 * (levels[j - 1].0 + levels[j].0)
                };
                let high = levels
                    .get(j + 1)
                    .map_or(f64::INFINITY, |next| 0.5 * (levels[j].0 + next.0));
                // Probability that the noise falls in the decision region.
                let tail = |edge: f64| q_function((edge - sent) / sigma);
                let probability = if low >= *sent {
                    tail(low) - tail(high)
                } else {
                    q_function((sent - high) / sigma) - q_function((sent - low) / sigma)
                };
                errors += probability * f64::from(wrong);
            }
        }
        Ok(errors / f64::from(count * self.axis_bits()))
    }
}

/// Gaussian tail probability `Q(x)`. Fractional error below 1.2e-7
/// (Chebyshev fit of erfc, Press et al., Numerical Recipes, 6.2).
pub fn q_function(x: f64) -> f64 {
    let z = (x / std::f64::consts::SQRT_2).abs();
    let t = 1.0 / (1.0 + 0.5 * z);
    let polynomial = [
        -1.265_512_23,
        1.000_023_68,
        0.374_091_96,
        0.096_784_18,
        -0.186_288_06,
        0.278_868_07,
        -1.135_203_98,
        1.488_515_87,
        -0.822_152_23,
        0.170_872_77,
    ]
    .iter()
    .rev()
    .fold(0.0, |sum, c| sum * t + c);
    let erfc = t * (-z * z + polynomial).exp();
    if x >= 0.0 {
        0.5 * erfc
    } else {
        1.0 - 0.5 * erfc
    }
}

/// Data bits of subcarrier `k` of symbol `m`.
fn data_bits(seed: u64, m: u64, k: usize) -> u32 {
    let key = seed
        ^ m.wrapping_mul(0xD6E8_FEB8_6659_FD93)
        ^ (k as u64).wrapping_mul(0xA076_1D64_78BD_642F);
    (DeterministicRng::new(key).next_u64() >> 32) as u32
}

/// Parameters of a CP-OFDM signal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OfdmSignal {
    pub subcarriers: usize,
    pub subcarrier_spacing_hz: f64,
    /// Cyclic prefix duration divided by the useful symbol duration.
    pub cyclic_prefix_fraction: f64,
    pub modulation: Modulation,
    pub data_seed: u64,
}

impl OfdmSignal {
    fn frequency_hz(&self, k: usize) -> f64 {
        (k as f64 - (self.subcarriers / 2) as f64) * self.subcarrier_spacing_hz
    }

    /// Baseband sample at time `t_s`, with unit mean power. Symbol `m` starts
    /// with its cyclic prefix at `m` symbol durations.
    pub fn sample(&self, t_s: f64) -> Complex64 {
        let useful_s = self.subcarrier_spacing_hz.recip();
        let symbol_s = useful_s * (1.0 + self.cyclic_prefix_fraction);
        let m = (t_s / symbol_s + 1.0e-9).floor();
        let tau = t_s - m * symbol_s - useful_s * self.cyclic_prefix_fraction;
        let mut value = Complex64::ZERO;
        for k in 0..self.subcarriers {
            let bits = data_bits(self.data_seed, m as u64, k);
            let carrier =
                Complex64::from_polar(1.0, std::f64::consts::TAU * self.frequency_hz(k) * tau);
            value = value + self.modulation.symbol(bits) * carrier;
        }
        value.scale((self.subcarriers as f64).sqrt().recip())
    }

    /// Bits carried by symbol `m`, one entry per subcarrier.
    pub fn bits(&self, m: u64) -> Vec<u32> {
        let mask = (1_u32 << self.modulation.bits_per_symbol()) - 1;
        (0..self.subcarriers)
            .map(|k| data_bits(self.data_seed, m, k) & mask)
            .collect()
    }

    /// Subcarrier values of one useful symbol (cyclic prefix already removed),
    /// by a discrete Fourier transform over its `useful.len()` samples.
    pub fn demodulate(&self, useful: &[Complex64]) -> Result<Vec<Complex64>> {
        let size = useful.len();
        if size < self.subcarriers || self.subcarriers == 0 {
            return Err(SimError::InvalidArgument(
                "demodulation needs at least one sample per subcarrier".into(),
            ));
        }
        let gain = (self.subcarriers as f64).sqrt() / size as f64;
        Ok((0..self.subcarriers)
            .map(|k| {
                let bin = k as f64 - (self.subcarriers / 2) as f64;
                let step = -std::f64::consts::TAU * bin / size as f64;
                useful
                    .iter()
                    .enumerate()
                    .fold(Complex64::ZERO, |sum, (n, v)| {
                        sum + *v * Complex64::from_polar(1.0, step * n as f64)
                    })
                    .scale(gain)
            })
            .collect())
    }
}

/// One point of a bit error rate curve.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BerPoint {
    pub modulation: Modulation,
    pub eb_n0_db: f64,
    pub bits: usize,
    pub errors: usize,
    pub simulated: f64,
    pub theoretical: f64,
}

/// Measures the bit error rate through the whole chain: CP-OFDM samples, white
/// noise, cyclic prefix removal, transform and hard decisions. Synchronization
/// is ideal and the channel is flat.
pub fn simulate_ofdm_ber(
    modulation: Modulation,
    eb_n0_db: f64,
    bits: usize,
    seed: u64,
) -> Result<BerPoint> {
    if bits == 0 || bits > MAX_BER_BITS {
        return Err(SimError::DimensionLimit {
            actual: bits,
            max: MAX_BER_BITS,
        });
    }
    let theoretical = modulation.theoretical_ber(eb_n0_db)?;
    const SIZE: usize = 64;
    let signal = OfdmSignal {
        subcarriers: SIZE,
        // One sample per second and per subcarrier bin.
        subcarrier_spacing_hz: 1.0 / SIZE as f64,
        cyclic_prefix_fraction: 0.25,
        modulation,
        data_seed: seed,
    };
    let prefix = SIZE / 4;
    // The transform gives unit symbols. With noise of variance s^2 per sample,
    // N0 / Es on a subcarrier equals s^2.
    let es_n0 = db_to_linear(eb_n0_db) * f64::from(modulation.bits_per_symbol());
    let noise_std = (0.5 / es_n0).sqrt();
    let mut rng = DeterministicRng::new(seed ^ 0x4F46_444D_4E4F_4953);
    let per_symbol = SIZE * modulation.bits_per_symbol() as usize;
    let symbols = bits.div_ceil(per_symbol);
    // The same subcarrier tones for every symbol, built once.
    let tones: Vec<Vec<Complex64>> = (0..SIZE)
        .map(|k| {
            let step = std::f64::consts::TAU * signal.frequency_hz(k);
            (0..SIZE + prefix)
                .map(|n| Complex64::from_polar(1.0, step * (n as f64 - prefix as f64)))
                .collect()
        })
        .collect();
    let mut errors = 0;
    for m in 0..symbols as u64 {
        let sent = signal.bits(m);
        let mut samples = vec![Complex64::ZERO; SIZE + prefix];
        for (bits, tone) in sent.iter().zip(&tones) {
            let symbol = modulation.symbol(*bits);
            for (sample, carrier) in samples.iter_mut().zip(tone) {
                *sample = *sample + symbol * *carrier;
            }
        }
        for sample in &mut samples {
            *sample = sample.scale((SIZE as f64).sqrt().recip());
            sample.re += rng.normal(0.0, noise_std)?;
            sample.im += rng.normal(0.0, noise_std)?;
        }
        for (value, bits) in signal.demodulate(&samples[prefix..])?.into_iter().zip(sent) {
            errors += (modulation.hard_decision(value) ^ bits).count_ones() as usize;
        }
    }
    let total = symbols * per_symbol;
    Ok(BerPoint {
        modulation,
        eb_n0_db,
        bits: total,
        errors,
        simulated: errors as f64 / total as f64,
        theoretical,
    })
}

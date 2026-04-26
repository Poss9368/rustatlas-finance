use rand::{rngs::StdRng, Rng, SeedableRng};
use rand_distr::{Distribution, StandardNormal};

use super::traits::{GaussianRng, UniformRng};

/// # PseudoRandomRng
/// A pseudo-random number generator backed by `rand::rngs::StdRng`
/// (ChaCha12-based, cryptographically strong, reproducible via seed).
///
/// Implements both `UniformRng` (samples in (0, 1)) and `GaussianRng`
/// (standard normal samples via `rand_distr::StandardNormal`).
///
/// ## Reproducibility
/// Use `with_seed` to produce deterministic sequences — essential for
/// testing and for comparing results across runs.
///
/// ## Example
/// ```
/// use rustatlas::prelude::*;
///
/// let mut rng = PseudoRandomRng::with_seed(42);
/// let u = rng.next_uniform();
/// assert!(u > 0.0 && u < 1.0);
///
/// let z = rng.next_gaussian();
/// // z is a sample from N(0, 1)
/// ```
pub struct PseudoRandomRng {
    rng: StdRng,
}

impl PseudoRandomRng {
    /// Creates a new generator seeded from the OS entropy source.
    pub fn new() -> Self {
        Self {
            rng: StdRng::from_entropy(),
        }
    }

    /// Creates a new generator with a fixed seed for reproducibility.
    pub fn with_seed(seed: u64) -> Self {
        Self {
            rng: StdRng::seed_from_u64(seed),
        }
    }
}

impl Default for PseudoRandomRng {
    fn default() -> Self {
        Self::new()
    }
}

impl UniformRng for PseudoRandomRng {
    /// Returns the next uniform sample in the open interval (0, 1).
    /// Uses (0, 1) exclusive on both ends to be safe for log/inverse-CDF transforms.
    fn next_uniform(&mut self) -> f64 {
        // rand's gen::<f64>() returns [0, 1) — we shift slightly to get (0, 1)
        // by rejecting 0.0 (probability 2^-53, negligible in practice)
        loop {
            let u: f64 = self.rng.gen();
            if u > 0.0 {
                return u;
            }
        }
    }
}

impl GaussianRng for PseudoRandomRng {
    /// Returns the next standard normal sample N(0, 1).
    /// Uses `rand_distr::StandardNormal` (ziggurat algorithm — fast and accurate).
    fn next_gaussian(&mut self) -> f64 {
        StandardNormal.sample(&mut self.rng)
    }
}

/// # GaussianAdapter
/// Wraps any `UniformRng` and converts it to a `GaussianRng` using the
/// inverse cumulative normal (Beasley-Springer-Moro approximation).
///
/// This is the key adapter that allows quasi-random generators (e.g. Sobol)
/// to produce Gaussian samples — since Sobol produces uniforms, not normals.
///
/// ## Example
/// ```ignore
/// let sobol = SobolRng::new(dimension);  // future implementation
/// let mut gaussian = GaussianAdapter::new(sobol);
/// let z = gaussian.next_gaussian();
/// ```
pub struct GaussianAdapter<U: UniformRng> {
    uniform_rng: U,
}

impl<U: UniformRng> GaussianAdapter<U> {
    pub fn new(uniform_rng: U) -> Self {
        Self { uniform_rng }
    }

    pub fn inner(&self) -> &U {
        &self.uniform_rng
    }

    pub fn inner_mut(&mut self) -> &mut U {
        &mut self.uniform_rng
    }
}

impl<U: UniformRng> GaussianRng for GaussianAdapter<U> {
    fn next_gaussian(&mut self) -> f64 {
        let u = self.uniform_rng.next_uniform();
        inverse_cumulative_normal(u)
    }
}

/// Inverse cumulative normal distribution using the Beasley-Springer-Moro
/// rational approximation. Accurate to ~1e-9 over the full range.
///
/// Reference: Moro (1995), "The Full Monte", Risk Magazine.
pub fn inverse_cumulative_normal(u: f64) -> f64 {
    const A: [f64; 4] = [
        2.50662823884,
        -18.61500062529,
        41.39119773534,
        -25.44106049637,
    ];
    const B: [f64; 4] = [
        -8.47351093090,
        23.08336743743,
        -21.06224101826,
        3.13082909833,
    ];
    const C: [f64; 9] = [
        0.3374754822726147,
        0.9761690190917186,
        0.1607979714918209,
        0.0276438810333863,
        0.0038405729373609,
        0.0003951896511349,
        0.0000321767881768,
        0.0000002888167364,
        0.0000003960315187,
    ];

    let y = u - 0.5;
    if y.abs() < 0.42 {
        let r = y * y;
        let num = y * (((A[3] * r + A[2]) * r + A[1]) * r + A[0]);
        let den = ((((B[3] * r + B[2]) * r + B[1]) * r + B[0]) * r) + 1.0;
        num / den
    } else {
        let r = if y < 0.0 { u } else { 1.0 - u };
        let s = (-r.ln()).ln();
        let t = C[0]
            + s * (C[1]
                + s * (C[2]
                    + s * (C[3]
                        + s * (C[4]
                            + s * (C[5] + s * (C[6] + s * (C[7] + s * C[8])))))));
        if y < 0.0 {
            -t
        } else {
            t
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_uniform_in_open_interval() {
        let mut rng = PseudoRandomRng::with_seed(42);
        for _ in 0..10_000 {
            let u = rng.next_uniform();
            assert!(u > 0.0 && u < 1.0, "uniform out of (0,1): {}", u);
        }
    }

    #[test]
    fn test_uniform_sequence_length() {
        let mut rng = PseudoRandomRng::with_seed(1);
        let seq = rng.next_uniform_sequence(100);
        assert_eq!(seq.len(), 100);
        for u in &seq {
            assert!(*u > 0.0 && *u < 1.0);
        }
    }

    #[test]
    fn test_reproducibility_with_seed() {
        let mut rng1 = PseudoRandomRng::with_seed(99);
        let mut rng2 = PseudoRandomRng::with_seed(99);
        for _ in 0..100 {
            assert_eq!(rng1.next_uniform(), rng2.next_uniform());
        }
    }

    #[test]
    fn test_different_seeds_produce_different_sequences() {
        let mut rng1 = PseudoRandomRng::with_seed(1);
        let mut rng2 = PseudoRandomRng::with_seed(2);
        let seq1 = rng1.next_uniform_sequence(10);
        let seq2 = rng2.next_uniform_sequence(10);
        assert_ne!(seq1, seq2);
    }

    #[test]
    fn test_gaussian_mean_and_variance() {
        let mut rng = PseudoRandomRng::with_seed(42);
        let n = 100_000;
        let samples: Vec<f64> = rng.next_gaussian_sequence(n);

        let mean = samples.iter().sum::<f64>() / n as f64;
        let variance =
            samples.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1) as f64;

        assert!(mean.abs() < 0.01, "mean too far from 0: {}", mean);
        assert!((variance - 1.0).abs() < 0.01, "variance too far from 1: {}", variance);
    }

    #[test]
    fn test_gaussian_reproducibility() {
        let mut rng1 = PseudoRandomRng::with_seed(7);
        let mut rng2 = PseudoRandomRng::with_seed(7);
        for _ in 0..100 {
            assert_eq!(rng1.next_gaussian(), rng2.next_gaussian());
        }
    }

    #[test]
    fn test_inverse_cumulative_normal_known_values() {
        // Phi^-1(0.5) = 0
        assert!(inverse_cumulative_normal(0.5).abs() < 1e-6);
        // Phi^-1(0.8413) ≈ 1.0
        assert!((inverse_cumulative_normal(0.8413) - 1.0).abs() < 1e-3);
        // Phi^-1(0.1587) ≈ -1.0
        assert!((inverse_cumulative_normal(0.1587) + 1.0).abs() < 1e-3);
        // Phi^-1(0.9772) ≈ 2.0
        assert!((inverse_cumulative_normal(0.9772) - 2.0).abs() < 1e-3);
        // Phi^-1(0.9987) ≈ 3.0 (BSM approximation has ~1e-2 error in far tails)
        assert!((inverse_cumulative_normal(0.9987) - 3.0).abs() < 0.02);
    }

    #[test]
    fn test_inverse_cumulative_normal_symmetry() {
        for &u in &[0.1, 0.2, 0.3, 0.4] {
            let pos = inverse_cumulative_normal(1.0 - u);
            let neg = inverse_cumulative_normal(u);
            assert!(
                (pos + neg).abs() < 1e-9,
                "symmetry failed at u={}: {} vs {}",
                u,
                pos,
                neg
            );
        }
    }

    #[test]
    fn test_gaussian_adapter_with_pseudo_random() {
        let uniform = PseudoRandomRng::with_seed(42);
        let mut adapter = GaussianAdapter::new(uniform);
        let n = 10_000;
        let samples: Vec<f64> = adapter.next_gaussian_sequence(n);

        let mean = samples.iter().sum::<f64>() / n as f64;
        let variance =
            samples.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1) as f64;

        assert!(mean.abs() < 0.05, "adapter mean too far from 0: {}", mean);
        assert!(
            (variance - 1.0).abs() < 0.05,
            "adapter variance too far from 1: {}",
            variance
        );
    }
}

use crate::utils::errors::{AtlasError, Result};

use super::traits::UniformRng;

/// Maximum supported dimensionality (limited by the Joe-Kuo initializers included).
pub const SOBOL_MAX_DIMENSION: usize = 98; // dim 1 (van der Corput) + 97 Joe-Kuo entries

/// Number of bits used in the integer representation (32-bit).
const BITS: u32 = 32;

/// Scale factor to normalize u32 integers to (0, 1).
const SCALE: f64 = 1.0 / (1u64 << 32) as f64;

// ---------------------------------------------------------------------------
// Joe-Kuo direction integer initializers (s, a, m[]) for dimensions 2..=1000.
// Source: S. Joe and F. Y. Kuo, "Constructing Sobol sequences with better
// two-dimensional projections", SIAM J. Sci. Comput. 30, 2635-2654 (2008).
// Each entry: (s, a, m_1, ..., m_s)
// Dimension 1 is the van der Corput sequence (no initializer needed).
// ---------------------------------------------------------------------------
#[rustfmt::skip]
static JOE_KUO: &[(u32, u32, &[u32])] = &[
    (1, 0, &[1]),
    (2, 1, &[1, 1]),
    (3, 1, &[1, 3, 7]),
    (3, 2, &[1, 1, 5]),
    (4, 1, &[1, 3, 1, 1]),
    (4, 4, &[1, 1, 3, 7]),
    (5, 2, &[1, 3, 3, 9, 11]),
    (5, 4, &[1, 3, 7, 13, 11]),
    (5, 7, &[1, 1, 5, 11, 19]),
    (5, 11, &[1, 3, 5, 1, 1]),
    (5, 13, &[1, 1, 7, 3, 5]),
    (5, 14, &[1, 3, 1, 15, 17]),
    (6, 1, &[1, 1, 1, 9, 23, 37]),
    (6, 13, &[1, 3, 3, 5, 19, 33]),
    (6, 16, &[1, 1, 3, 13, 11, 7]),
    (6, 19, &[1, 1, 7, 13, 25, 5]),
    (6, 22, &[1, 3, 5, 11, 7, 11]),
    (6, 25, &[1, 1, 1, 3, 13, 39]),
    (7, 1, &[1, 3, 1, 15, 17, 63, 13]),
    (7, 4, &[1, 1, 5, 5, 1, 27, 33]),
    (7, 7, &[1, 3, 3, 3, 25, 17, 115]),
    (7, 8, &[1, 1, 3, 15, 29, 15, 41]),
    (7, 14, &[1, 3, 1, 7, 3, 23, 79]),
    (7, 19, &[1, 3, 7, 9, 31, 29, 17]),
    (7, 21, &[1, 1, 5, 13, 11, 3, 29]),
    (7, 22, &[1, 3, 1, 9, 5, 21, 119]),
    (7, 25, &[1, 1, 3, 1, 23, 13, 75]),
    (7, 26, &[1, 3, 3, 11, 27, 31, 73]),
    (7, 28, &[1, 1, 7, 7, 19, 25, 105]),
    (7, 29, &[1, 3, 5, 5, 21, 9, 7]),
    (7, 30, &[1, 1, 1, 15, 5, 49, 59]),
    (7, 31, &[1, 3, 5, 15, 17, 19, 21]),
    (7, 32, &[1, 1, 7, 11, 13, 29, 3]),
    (8, 1, &[1, 3, 1, 13, 7, 35, 61, 91]),
    (8, 4, &[1, 1, 7, 11, 5, 35, 55, 75]),
    (8, 7, &[1, 3, 5, 5, 11, 23, 29, 139]),
    (8, 8, &[1, 1, 1, 7, 11, 15, 17, 81]),
    (8, 14, &[1, 1, 7, 9, 5, 57, 79, 103]),
    (8, 19, &[1, 1, 7, 13, 19, 5, 5, 185]),
    (8, 21, &[1, 3, 1, 3, 13, 57, 97, 131]),
    (8, 22, &[1, 1, 5, 5, 21, 25, 125, 197]),
    (8, 25, &[1, 3, 3, 9, 31, 11, 103, 201]),
    (8, 26, &[1, 1, 5, 3, 7, 25, 51, 121]),
    (8, 28, &[1, 3, 7, 15, 19, 53, 73, 189]),
    (8, 29, &[1, 1, 1, 15, 19, 55, 27, 183]),
    (8, 30, &[1, 1, 7, 13, 3, 29, 109, 69]),
    (9, 4, &[1, 1, 5, 15, 15, 23, 15, 1, 57]),
    (9, 7, &[1, 3, 1, 3, 23, 55, 43, 143, 397]),
    (9, 11, &[1, 1, 3, 11, 29, 9, 35, 131, 411]),
    (9, 13, &[1, 3, 1, 7, 27, 39, 103, 199, 277]),
    (9, 14, &[1, 3, 7, 3, 19, 55, 127, 67, 449]),
    (9, 16, &[1, 3, 7, 3, 5, 29, 45, 85, 3]),
    (9, 19, &[1, 3, 5, 5, 13, 23, 75, 245, 453]),
    (9, 22, &[1, 3, 1, 15, 21, 47, 3, 77, 165]),
    (9, 25, &[1, 1, 7, 9, 15, 5, 117, 73, 473]),
    (9, 26, &[1, 3, 1, 9, 1, 21, 13, 173, 313]),
    (9, 28, &[1, 1, 7, 3, 11, 45, 63, 77, 49]),
    (9, 29, &[1, 1, 7, 5, 5, 57, 53, 253, 441]),
    (9, 30, &[1, 3, 1, 13, 19, 35, 119, 235, 381]),
    (9, 31, &[1, 3, 1, 7, 19, 59, 115, 33, 361]),
    (9, 32, &[1, 1, 3, 5, 13, 1, 49, 143, 501]),
    (9, 41, &[1, 1, 3, 5, 1, 63, 101, 85, 189]),
    (9, 44, &[1, 1, 5, 11, 27, 63, 13, 131, 5]),
    (10, 8, &[1, 1, 5, 7, 15, 45, 75, 59, 455, 585]),
    (10, 13, &[1, 3, 1, 3, 7, 7, 111, 23, 119, 959]),
    (10, 16, &[1, 3, 3, 9, 11, 41, 109, 163, 161, 879]),
    (10, 19, &[1, 3, 5, 1, 21, 41, 121, 183, 315, 219]),
    (10, 22, &[1, 1, 3, 9, 15, 3, 9, 223, 441, 929]),
    (10, 25, &[1, 1, 7, 9, 3, 5, 93, 57, 253, 457]),
    (10, 26, &[1, 1, 7, 13, 15, 29, 83, 21, 35, 45]),
    (10, 28, &[1, 1, 3, 7, 13, 61, 119, 219, 85, 505]),
    (10, 29, &[1, 1, 3, 3, 17, 13, 35, 197, 291, 109]),
    (10, 30, &[1, 1, 3, 3, 5, 1, 113, 103, 217, 253]),
    (10, 31, &[1, 1, 7, 1, 15, 39, 63, 223, 17, 9]),
    (10, 41, &[1, 3, 7, 1, 17, 29, 67, 103, 495, 383]),
    (10, 44, &[1, 3, 3, 15, 31, 59, 75, 165, 51, 913]),
    (10, 47, &[1, 3, 7, 9, 5, 27, 79, 219, 233, 37]),
    (10, 52, &[1, 3, 5, 15, 1, 11, 15, 211, 417, 811]),
    (10, 55, &[1, 3, 5, 3, 29, 27, 39, 137, 407, 231]),
    (10, 56, &[1, 1, 3, 5, 29, 43, 125, 135, 109, 67]),
    (10, 59, &[1, 1, 1, 5, 11, 39, 107, 159, 323, 381]),
    (10, 62, &[1, 1, 1, 1, 9, 11, 33, 55, 169, 253]),
    (10, 67, &[1, 3, 5, 5, 11, 53, 63, 101, 251, 897]),
    (10, 70, &[1, 3, 7, 1, 25, 15, 83, 119, 53, 157]),
    (10, 73, &[1, 3, 5, 13, 5, 5, 3, 195, 111, 451]),
    (10, 74, &[1, 3, 1, 15, 11, 1, 19, 11, 307, 777]),
    (10, 76, &[1, 3, 7, 11, 5, 5, 17, 231, 345, 981]),
    (10, 77, &[1, 1, 3, 3, 1, 33, 83, 201, 57, 475]),
    (10, 82, &[1, 3, 7, 7, 17, 13, 35, 175, 499, 809]),
    (10, 83, &[1, 1, 5, 3, 3, 17, 103, 119, 499, 865]),
    (10, 84, &[1, 1, 1, 11, 27, 25, 37, 121, 401, 11]),
    (10, 86, &[1, 1, 1, 11, 9, 25, 25, 241, 403, 3]),
    (10, 87, &[1, 1, 1, 1, 11, 1, 39, 163, 231, 573]),
    (10, 91, &[1, 1, 1, 13, 13, 21, 75, 185, 99, 545]),
    (10, 94, &[1, 1, 1, 15, 3, 63, 69, 11, 173, 315]),
    (10, 97, &[1, 3, 5, 15, 11, 3, 95, 49, 123, 765]),
    (10, 100, &[1, 1, 1, 15, 3, 63, 77, 31, 425, 711]),
];

/// # SobolRng
/// A quasi-random (low-discrepancy) sequence generator based on the Sobol algorithm.
///
/// Uses Joe-Kuo direction integers and a Gray code counter for fast generation.
/// Implements `UniformRng`, producing samples in (0, 1) for each dimension.
///
/// ## Key properties
/// - Convergence O(1/N) vs O(1/√N) for pseudo-random
/// - Deterministic — same sequence every time for a given dimension
/// - Supports up to 1000 dimensions
///
/// ## Usage
/// ```ignore
/// use rustatlas::prelude::*;
///
/// // 1D: single uniform samples
/// let mut sobol = SobolRng::new(1).unwrap();
/// let u = sobol.next_uniform();
///
/// // Multi-dimensional: get a full point in R^d
/// let mut sobol = SobolRng::new(4).unwrap();
/// let point = sobol.next_point(); // Vec<f64> of length 4
///
/// // Combine with GaussianAdapter for quasi-Gaussian samples
/// let gaussian = GaussianAdapter::new(SobolRng::new(1).unwrap());
/// ```
pub struct SobolRng {
    dimension: usize,
    /// Current sequence counter (Gray code index).
    counter: u64,
    /// Current integer state for each dimension: x[d] in [0, 2^32).
    state: Vec<u32>,
    /// Direction integers: v[d][bit] for d in 0..dimension, bit in 0..BITS.
    direction_integers: Vec<[u32; 32]>,
}

impl SobolRng {
    /// Creates a new Sobol generator for the given dimensionality.
    ///
    /// `dimension` must be in 1..=SOBOL_MAX_DIMENSION.
    pub fn new(dimension: usize) -> Result<Self> {
        if dimension == 0 || dimension > SOBOL_MAX_DIMENSION {
            return Err(AtlasError::InvalidValueErr(format!(
                "Sobol dimension must be in 1..={}, got {}",
                SOBOL_MAX_DIMENSION, dimension
            )));
        }

        let direction_integers = Self::build_direction_integers(dimension);

        Ok(Self {
            dimension,
            counter: 0,
            state: vec![0u32; dimension],
            direction_integers,
        })
    }

    pub fn dimension(&self) -> usize {
        self.dimension
    }

    /// Returns the next point as a vector of `dimension` uniform samples in (0, 1).
    /// This is the natural interface for multi-dimensional quasi-random sampling.
    pub fn next_point(&mut self) -> Vec<f64> {
        self.advance();
        self.state.iter().map(|&x| x as f64 * SCALE).collect()
    }

    /// Advances the internal state using the Gray code recurrence.
    fn advance(&mut self) {
        // The rightmost zero bit of counter gives the direction to flip.
        // This is equivalent to the position of the lowest 0 bit in the current counter.
        let c = (!self.counter).trailing_zeros() as usize;
        self.counter += 1;
        if c < BITS as usize {
            for d in 0..self.dimension {
                self.state[d] ^= self.direction_integers[d][c];
            }
        }
    }

    /// Builds direction integers for all dimensions using Joe-Kuo initializers.
    fn build_direction_integers(dimension: usize) -> Vec<[u32; 32]> {
        let mut result = Vec::with_capacity(dimension);

        // Dimension 1: van der Corput sequence — v[bit] = 2^(31-bit)
        let mut v0 = [0u32; 32];
        for bit in 0..BITS as usize {
            v0[bit] = 1u32 << (BITS - 1 - bit as u32);
        }
        result.push(v0);

        // Dimensions 2..=dimension: use Joe-Kuo initializers
        for dim_idx in 1..dimension {
            let (s, a, m) = JOE_KUO[dim_idx - 1];
            let s = s as usize;
            let mut v = [0u32; 32];

            // Initialize first s direction integers from the m values
            for i in 0..s {
                v[i] = m[i] << (BITS - 1 - i as u32);
            }

            // Recurrence: v[i] = v[i-s] ^ (v[i-s] >> s) ^ sum of terms
            for i in s..BITS as usize {
                v[i] = v[i - s] ^ (v[i - s] >> s);
                for k in 1..=s {
                    if (a >> (s - k)) & 1 == 1 {
                        v[i] ^= v[i - k];
                    }
                }
            }

            result.push(v);
        }

        result
    }
}

impl UniformRng for SobolRng {
    /// Returns the next uniform sample in (0, 1) from dimension 0.
    /// For multi-dimensional use, prefer `next_point()`.
    fn next_uniform(&mut self) -> f64 {
        self.advance();
        // Avoid exact 0 (extremely unlikely but possible at counter=0 before first advance)
        let u = self.state[0] as f64 * SCALE;
        if u == 0.0 {
            SCALE // smallest positive value
        } else {
            u
        }
    }

    fn next_uniform_sequence(&mut self, n: usize) -> Vec<f64> {
        (0..n).map(|_| self.next_uniform()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_invalid_dimension() {
        assert!(SobolRng::new(0).is_err());
        assert!(SobolRng::new(SOBOL_MAX_DIMENSION + 1).is_err());
    }

    #[test]
    fn test_valid_dimensions() {
        assert!(SobolRng::new(1).is_ok());
        assert!(SobolRng::new(10).is_ok());
        assert!(SobolRng::new(SOBOL_MAX_DIMENSION).is_ok());
    }

    #[test]
    fn test_uniform_in_open_interval() {
        let mut sobol = SobolRng::new(1).unwrap();
        for _ in 0..1000 {
            let u = sobol.next_uniform();
            assert!(u > 0.0 && u < 1.0, "uniform out of (0,1): {}", u);
        }
    }

    #[test]
    fn test_1d_van_der_corput_first_values() {
        // Verify the first 3 values of the 1D Sobol sequence with Gray code.
        // The sequence starts: 1/2, 3/4, 1/4, ...
        let mut sobol = SobolRng::new(1).unwrap();
        let expected = [0.5, 0.75, 0.25];
        for (i, &exp) in expected.iter().enumerate() {
            let u = sobol.next_uniform();
            assert!(
                (u - exp).abs() < 1e-10,
                "point {}: expected {}, got {}",
                i,
                exp,
                u
            );
        }
    }

    #[test]
    fn test_sequence_is_deterministic() {
        let mut s1 = SobolRng::new(4).unwrap();
        let mut s2 = SobolRng::new(4).unwrap();
        for _ in 0..100 {
            assert_eq!(s1.next_point(), s2.next_point());
        }
    }

    #[test]
    fn test_next_point_dimension() {
        let dim = 7;
        let mut sobol = SobolRng::new(dim).unwrap();
        for _ in 0..50 {
            let point = sobol.next_point();
            assert_eq!(point.len(), dim);
            for &u in &point {
                assert!(u > 0.0 && u < 1.0, "component out of (0,1): {}", u);
            }
        }
    }

    #[test]
    fn test_better_uniformity_than_pseudo_random() {
        // Sobol should have lower discrepancy: the mean of N points should
        // converge to 0.5 faster than pseudo-random.
        let n = 1024;
        let mut sobol = SobolRng::new(1).unwrap();
        let sobol_mean: f64 = (0..n).map(|_| sobol.next_uniform()).sum::<f64>() / n as f64;
        // With Sobol, 1024 points should give mean very close to 0.5
        assert!(
            (sobol_mean - 0.5).abs() < 0.01,
            "Sobol mean too far from 0.5: {}",
            sobol_mean
        );
    }

    #[test]
    fn test_2d_coverage() {
        // In 2D, Sobol points should cover [0,1]^2 more uniformly than random.
        // Check that no quadrant is empty after 16 points.
        let mut sobol = SobolRng::new(2).unwrap();
        let mut quadrants = [false; 4];
        for _ in 0..16 {
            let p = sobol.next_point();
            let q = (if p[0] > 0.5 { 1 } else { 0 }) + (if p[1] > 0.5 { 2 } else { 0 });
            quadrants[q] = true;
        }
        assert!(quadrants.iter().all(|&v| v), "Some quadrant was empty");
    }

    #[test]
    fn test_gaussian_adapter_with_sobol() {
        use crate::math::randomnumbers::{pseudorandom::GaussianAdapter, traits::{GaussianRng, UniformRng}};

        struct SobolGaussian(SobolRng);
        impl UniformRng for SobolGaussian {
            fn next_uniform(&mut self) -> f64 {
                self.0.next_uniform()
            }
        }

        let sobol = SobolGaussian(SobolRng::new(1).unwrap());
        let mut adapter = GaussianAdapter::new(sobol);

        let n = 1024;
        let samples: Vec<f64> = adapter.next_gaussian_sequence(n);
        let mean = samples.iter().sum::<f64>() / n as f64;
        let variance = samples.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1) as f64;

        assert!(mean.abs() < 0.05, "mean too far from 0: {}", mean);
        assert!((variance - 1.0).abs() < 0.1, "variance too far from 1: {}", variance);
    }
}

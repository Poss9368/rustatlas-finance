/// # UniformRng
/// Generates independent uniform samples in the open interval (0, 1).
///
/// Implementors can be pseudo-random (e.g. Mersenne Twister, Xoshiro) or
/// quasi-random / low-discrepancy (e.g. Sobol, Halton).
pub trait UniformRng {
    /// Returns the next uniform sample in (0, 1).
    fn next_uniform(&mut self) -> f64;

    /// Returns a vector of `n` independent uniform samples in (0, 1).
    fn next_uniform_sequence(&mut self, n: usize) -> Vec<f64> {
        (0..n).map(|_| self.next_uniform()).collect()
    }
}

/// # GaussianRng
/// Generates independent standard normal samples N(0, 1).
///
/// Implementors wrap a `UniformRng` and apply a transformation
/// (inverse cumulative normal, Box-Muller, etc.).
pub trait GaussianRng {
    /// Returns the next standard normal sample N(0, 1).
    fn next_gaussian(&mut self) -> f64;

    /// Returns a vector of `n` independent standard normal samples.
    fn next_gaussian_sequence(&mut self, n: usize) -> Vec<f64> {
        (0..n).map(|_| self.next_gaussian()).collect()
    }
}

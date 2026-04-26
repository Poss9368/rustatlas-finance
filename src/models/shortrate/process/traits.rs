/// # StochasticProcess
/// Describes a 1-dimensional Itô diffusion:
///   dX(t) = a(X, t) dt + b(X, t) dW(t)
///
/// This trait is intentionally general — it is not tied to interest rates.
/// The same interface covers short-rate models (Vasicek, CIR, Hull-White),
/// equity models (GBM), and stochastic volatility models (Heston factor).
///
/// ## Associated type
/// - `Parameters` — the model parameters type (e.g. `VasicekParameters`).
///   Must be `Clone` so `ScenarioGenerator` can store a copy in `SimulationResult`.
///
/// ## Required methods
/// - `parameters`    — returns a clone of the model parameters.
/// - `initial_value` — X(0), the starting state.
/// - `drift`         — the deterministic coefficient a(X, t).
/// - `diffusion`     — the stochastic coefficient b(X, t), which multiplies dW.
///
/// ## Default method
/// - `evolve` — advances X(t) → X(t+dt) given a N(0,1) draw `dw`.
///   The default uses **Euler-Maruyama**:
///     X(t+dt) ≈ X(t) + a(X(t), t)·dt + b(X(t), t)·√dt·dw
///   Implementors with a known closed-form transition density (Vasicek, CIR, GBM)
///   should override this for exact simulation regardless of step size.
pub trait StochasticProcess: Send + Sync {
    /// The model parameters type.
    type Parameters: Clone;

    /// Returns a clone of the model parameters.
    fn parameters(&self) -> Self::Parameters;

    /// Initial value X(0) of the process.
    fn initial_value(&self) -> f64;

    /// Drift coefficient a(X, t) in dX = a(X,t) dt + b(X,t) dW.
    fn drift(&self, x: f64, t: f64) -> f64;

    /// Diffusion coefficient b(X, t) in dX = a(X,t) dt + b(X,t) dW.
    fn diffusion(&self, x: f64, t: f64) -> f64;

    /// Advances the state from X(t) to X(t+dt) given a standard normal draw `dw ~ N(0,1)`.
    ///
    /// Default: Euler-Maruyama
    ///   X(t+dt) ≈ X(t) + a(X(t), t)·dt + b(X(t), t)·√dt·dw
    ///
    /// Override with the exact transition sampler when the SDE has a closed-form
    /// solution (e.g. Vasicek, CIR, GBM). Exact samplers eliminate discretization
    /// bias and allow arbitrarily large time steps without accuracy loss.
    fn evolve(&self, x: f64, t: f64, dt: f64, dw: f64) -> f64 {
        x + self.drift(x, t) * dt + self.diffusion(x, t) * dt.sqrt() * dw
    }
}

use crate::models::shortrate::parameters::vasicekparameters::VasicekParameters;

use super::traits::StochasticProcess;

/// # VasicekProcess
/// Exact sampler for the Vasicek short-rate SDE:
///   dr(t) = a(b - r(t)) dt + σ dW(t)
///
/// Implements `StochasticProcess` with the **closed-form transition** instead of
/// Euler-Maruyama. The Vasicek SDE has a Gaussian transition density, so the
/// exact sampler is:
///   r(t+dt) = r(t)·e^{-a·dt} + b·(1 - e^{-a·dt}) + σ·√((1 - e^{-2a·dt})/(2a))·dw
///
/// Also exposes `discount_factor` as a standalone method (not part of the
/// `StochasticProcess` trait) for use by `ScenarioGenerator` when building
/// discount factor paths.
#[derive(Clone, Copy, Debug)]
pub struct VasicekProcess {
    params: VasicekParameters,
}

impl VasicekProcess {
    pub fn new(params: VasicekParameters) -> Self {
        Self { params }
    }

    pub fn params(&self) -> VasicekParameters {
        self.params
    }

    /// Zero-coupon bond price P(t, t+dt) given r(t) = x, using the
    /// analytical Vasicek formula:
    ///   P(t, t+dt) = exp(A(0, dt) - B(0, dt) · x)
    ///
    /// This is exact — no discretization error.
    pub fn discount_factor(&self, x: f64, dt: f64) -> f64 {
        self.params.discount_bond(0.0, dt, x)
    }
}

impl StochasticProcess for VasicekProcess {
    type Parameters = VasicekParameters;

    fn parameters(&self) -> VasicekParameters {
        self.params
    }

    fn initial_value(&self) -> f64 {
        self.params.r0
    }

    /// Drift of the Ornstein-Uhlenbeck process: a(b - r).
    /// Time-homogeneous — does not depend on t.
    fn drift(&self, x: f64, _t: f64) -> f64 {
        self.params.a * (self.params.b - x)
    }

    /// Diffusion of the Vasicek model: constant σ.
    /// Time-homogeneous and state-independent.
    fn diffusion(&self, _x: f64, _t: f64) -> f64 {
        self.params.sigma
    }

    /// Exact Vasicek transition sampler.
    ///
    /// The conditional distribution r(t+dt) | r(t) = x is Gaussian:
    ///   mean = x·e^{-a·dt} + b·(1 - e^{-a·dt})
    ///   var  = σ²·(1 - e^{-2a·dt}) / (2a)
    ///
    /// Limit as a → 0: var → σ²·dt  (standard Brownian motion with drift b).
    fn evolve(&self, x: f64, _t: f64, dt: f64, dw: f64) -> f64 {
        let a = self.params.a;
        let b = self.params.b;
        let sigma = self.params.sigma;

        let e = (-a * dt).exp();
        let mean = x * e + b * (1.0 - e);
        let std_dev = if a.abs() < 1e-10 {
            sigma * dt.sqrt()
        } else {
            sigma * ((1.0 - (-2.0 * a * dt).exp()) / (2.0 * a)).sqrt()
        };
        mean + std_dev * dw
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process() -> VasicekProcess {
        VasicekProcess::new(VasicekParameters::new(0.03, 0.1, 0.05, 0.01))
    }

    #[test]
    fn test_initial_value() {
        assert!((process().initial_value() - 0.03).abs() < 1e-12);
    }

    #[test]
    fn test_drift_pulls_toward_mean() {
        let p = process();
        assert!(p.drift(0.01, 0.0) > 0.0);
        assert!(p.drift(0.08, 0.0) < 0.0);
        assert!(p.drift(0.05, 0.0).abs() < 1e-12);
    }

    #[test]
    fn test_diffusion_constant() {
        let p = process();
        assert!((p.diffusion(0.03, 0.0) - 0.01).abs() < 1e-12);
        assert!((p.diffusion(0.10, 5.0) - 0.01).abs() < 1e-12);
    }

    #[test]
    fn test_evolve_zero_noise_converges_to_mean() {
        let p = process();
        let mut r = 0.03_f64;
        for _ in 0..1000 {
            r = p.evolve(r, 0.0, 0.1, 0.0);
        }
        assert!((r - 0.05).abs() < 1e-6, "r={}", r);
    }

    #[test]
    fn test_evolve_mean_is_exact_conditional_mean() {
        let p = process();
        let r0 = 0.03;
        let dt = 0.25;
        let a = p.params().a;
        let b = p.params().b;
        let expected_mean = r0 * (-a * dt).exp() + b * (1.0 - (-a * dt).exp());
        assert!((p.evolve(r0, 0.0, dt, 0.0) - expected_mean).abs() < 1e-12);
    }

    #[test]
    fn test_discount_factor_at_zero_dt_is_one() {
        assert!((process().discount_factor(0.03, 0.0) - 1.0).abs() < 1e-10);
    }

    #[test]
    fn test_discount_factor_positive_and_less_than_one() {
        let p = process();
        for dt in [0.25, 0.5, 1.0, 5.0] {
            let df = p.discount_factor(0.03, dt);
            assert!(df > 0.0 && df < 1.0, "df={} at dt={}", df, dt);
        }
    }

    #[test]
    fn test_discount_factor_consistent_with_params() {
        let p = process();
        let r = 0.04;
        let dt = 2.0;
        assert!((p.discount_factor(r, dt) - p.params().discount_bond(0.0, dt, r)).abs() < 1e-12);
    }

    #[test]
    fn test_discount_factor_higher_rate_lower_df() {
        let p = process();
        assert!(p.discount_factor(0.08, 1.0) < p.discount_factor(0.02, 1.0));
    }
}

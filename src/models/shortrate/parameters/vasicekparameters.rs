/// # VasicekParameters
/// Analytical formulas for the Vasicek short-rate model.
///
/// The short rate follows: dr = a(b - r)dt + σ dW
///
/// The zero-coupon bond price is: P(t,T) = exp(A(t,T) - B(t,T) * r(t))
///
/// ## Formulas
///
/// ```text
/// B(t,T) = (1 - exp(-a·τ)) / a,   τ = T - t
///
/// A(t,T) = (b - σ²/(2a²))·(B(t,T) - τ) - σ²·B(t,T)² / (4a)
/// ```
///
/// Reference: Vasicek (1977), Brigo & Mercurio (2006) eq. 3.10,
///            QuantLib `VasicekModel::A` and `VasicekModel::B`.
///
/// ## Convention
/// All parameters are in **continuously-compounded annual** units:
/// - `r0`, `b` — continuously-compounded annual rates (e.g. 0.05 = 5% p.a.)
/// - `a`       — mean-reversion speed in 1/year (e.g. 0.1 → half-life ≈ 6.9 years)
/// - `sigma`   — instantaneous volatility in rate/√year (e.g. 0.01 = 100 bps/√year)
/// - `t`, `T`  — year fractions from the day counter used by the caller
///
/// Conversion to other compounding conventions happens at the reporting layer
/// (`VasicekTermStructure`, `VasicekScenarioModel`), not here.
///
/// ## Parameters
/// * `r0`    - Initial short rate (continuously-compounded, annual)
/// * `a`     - Mean reversion speed (1/year, must be positive)
/// * `b`     - Long-term mean rate (continuously-compounded, annual)
/// * `sigma` - Instantaneous volatility (rate/√year)
#[derive(Clone, Copy, Debug)]
pub struct VasicekParameters {
    pub r0: f64,
    pub a: f64,
    pub b: f64,
    pub sigma: f64,
}

impl VasicekParameters {
    pub fn new(r0: f64, a: f64, b: f64, sigma: f64) -> Self {
        Self { r0, a, b, sigma }
    }

    /// B(t,T) = (1 - exp(-a·τ)) / a
    ///
    /// Limit as a → 0: B → τ
    pub fn b_coefficient(&self, t: f64, big_t: f64) -> f64 {
        let tau = big_t - t;
        if self.a.abs() < 1e-10 {
            tau
        } else {
            (1.0 - (-self.a * tau).exp()) / self.a
        }
    }

    /// A(t,T) = (b - σ²/(2a²))·(B(t,T) - τ) - σ²·B(t,T)² / (4a)
    ///
    /// Limit as a → 0: A → -σ²·τ³/6
    /// (Ho-Lee degenerate case, derived by L'Hôpital on the full expression)
    pub fn a_coefficient(&self, t: f64, big_t: f64) -> f64 {
        let tau = big_t - t;
        let sigma2 = self.sigma * self.sigma;

        if self.a.abs() < 1e-10 {
            // lim(a→0) A(t,T) = -σ²·τ³/6
            return -sigma2 * tau * tau * tau / 6.0;
        }

        let b_val = self.b_coefficient(t, big_t);
        let a2 = self.a * self.a;

        (self.b - sigma2 / (2.0 * a2)) * (b_val - tau) - sigma2 * b_val * b_val / (4.0 * self.a)
    }

    /// Zero-coupon bond price P(t, T) given short rate r at time t.
    ///
    /// P(t,T) = exp(A(t,T) - B(t,T)·r)
    pub fn discount_bond(&self, t: f64, big_t: f64, r: f64) -> f64 {
        if (big_t - t).abs() < 1e-14 {
            return 1.0;
        }
        (self.a_coefficient(t, big_t) - self.b_coefficient(t, big_t) * r).exp()
    }

    /// Continuously-compounded zero rate R(0,τ) implied by P(0,τ):
    ///   R(0,τ) = -ln P(0,τ) / τ
    pub fn zero_rate(&self, tau: f64) -> f64 {
        if tau <= 0.0 {
            return self.r0;
        }
        let df = self.discount_bond(0.0, tau, self.r0);
        -df.ln() / tau
    }

    /// Asymptotic long-term zero rate as τ → ∞:
    ///   R(∞) = b - σ²/(2a²)
    ///
    /// This is the yield of an infinitely-lived bond under Vasicek.
    pub fn long_term_zero_rate(&self) -> f64 {
        if self.a.abs() < 1e-10 {
            return self.b;
        }
        self.b - self.sigma * self.sigma / (2.0 * self.a * self.a)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params() -> VasicekParameters {
        // r0=0.03, a=0.1, b=0.05, σ=0.01
        VasicekParameters::new(0.03, 0.1, 0.05, 0.01)
    }

    // --- B coefficient ---

    #[test]
    fn test_b_coefficient_known_value() {
        let p = params();
        // B(0,1) = (1 - exp(-0.1)) / 0.1
        let expected = (1.0 - (-0.1_f64).exp()) / 0.1;
        assert!((p.b_coefficient(0.0, 1.0) - expected).abs() < 1e-12);
    }

    #[test]
    fn test_b_coefficient_zero_mean_reversion() {
        let p = VasicekParameters::new(0.03, 1e-12, 0.05, 0.01);
        assert!((p.b_coefficient(0.0, 2.0) - 2.0).abs() < 1e-6);
    }

    #[test]
    fn test_b_coefficient_at_zero_tau_is_zero() {
        let p = params();
        assert!(p.b_coefficient(1.0, 1.0).abs() < 1e-14);
    }

    // --- A coefficient ---

    #[test]
    fn test_a_coefficient_known_value() {
        let p = params();
        // Manual: A(0,1) with r0=0.03, a=0.1, b=0.05, σ=0.01
        // B = 0.951626, τ = 1
        // A = (0.05 - 0.01²/(2·0.01)) · (B - 1) - 0.01²·B²/(4·0.1)
        //   = (0.05 - 0.005) · (0.951626 - 1) - 0.0001·0.905392/0.4
        //   = 0.045 · (-0.048374) - 0.000226348
        //   = -0.002176830 - 0.000226348
        //   = -0.002403178
        let b = p.b_coefficient(0.0, 1.0);
        let expected = (0.05 - 0.0001 / 0.02) * (b - 1.0) - 0.0001 * b * b / 0.4;
        assert!((p.a_coefficient(0.0, 1.0) - expected).abs() < 1e-10);
    }

    #[test]
    fn test_a_coefficient_zero_mean_reversion_limit() {
        // lim(a→0) A(0,τ) = -σ²·τ³/6
        let p = VasicekParameters::new(0.03, 1e-12, 0.05, 0.01);
        let tau = 3.0;
        let expected = -0.01_f64 * 0.01 * tau * tau * tau / 6.0;
        assert!((p.a_coefficient(0.0, tau) - expected).abs() < 1e-6);
    }

    // --- discount_bond ---

    #[test]
    fn test_discount_bond_at_zero_maturity() {
        let p = params();
        assert!((p.discount_bond(0.0, 0.0, p.r0) - 1.0).abs() < 1e-10);
    }

    #[test]
    fn test_discount_bond_known_value() {
        let p = params();
        // P(0,1) = exp(A(0,1) - B(0,1)·r0)
        //        = exp(-0.002403 - 0.951626·0.03)
        //        = exp(-0.030952)
        //        ≈ 0.96954
        let df = p.discount_bond(0.0, 1.0, 0.03);
        assert!((df - 0.96954).abs() < 1e-4, "df={}", df);
    }

    #[test]
    fn test_discount_bond_positive_and_less_than_one() {
        let p = params();
        for t in [1.0, 2.0, 5.0, 10.0] {
            let df = p.discount_bond(0.0, t, p.r0);
            assert!(df > 0.0 && df < 1.0, "df={} for T={}", df, t);
        }
    }

    #[test]
    fn test_discount_bond_monotonically_decreasing() {
        let p = params();
        let mut prev = 1.0;
        for t in [1.0, 2.0, 5.0, 10.0, 20.0] {
            let df = p.discount_bond(0.0, t, p.r0);
            assert!(df < prev, "not decreasing at T={}", t);
            prev = df;
        }
    }

    #[test]
    fn test_discount_bond_higher_rate_lower_price() {
        let p = params();
        let df_low = p.discount_bond(0.0, 5.0, 0.01);
        let df_high = p.discount_bond(0.0, 5.0, 0.08);
        assert!(df_high < df_low);
    }

    /// Verify against QuantLib's formula directly:
    /// P(0,T) = exp(A - B·r) where A and B match QuantLib's VasicekModel.
    #[test]
    fn test_discount_bond_matches_quantlib_formula() {
        // Parameters from QuantLib test suite: a=0.1, b=0.05, σ=0.01, r0=0.03
        let p = params();
        let tau = 5.0_f64;
        let b = (1.0 - (-0.1 * tau).exp()) / 0.1;
        let sigma2 = 0.01_f64 * 0.01;
        let a2 = 0.1_f64 * 0.1;
        // QuantLib: value = (B-τ)·(a²b - σ²/2)/a² - 0.25·(σ·B)²/a
        let a_ql = (b - tau) * (a2 * 0.05 - sigma2 / 2.0) / a2 - 0.25 * sigma2 * b * b / 0.1;
        let p_ql = (a_ql - b * 0.03_f64).exp();
        let p_impl = p.discount_bond(0.0, tau, 0.03);
        assert!((p_impl - p_ql).abs() < 1e-12, "impl={} ql={}", p_impl, p_ql);
    }

    // --- zero_rate ---

    #[test]
    fn test_zero_rate_at_zero() {
        let p = params();
        assert!((p.zero_rate(0.0) - p.r0).abs() < 1e-10);
    }

    #[test]
    fn test_zero_rate_converges_to_long_term_mean() {
        let p = params();
        // R(0,τ) → b - σ²/(2a²) as τ → ∞.
        // Convergence is slow when a is small (half-life = ln2/a).
        // With a=0.1 and τ=10_000 the B/τ term is ~1e-5, negligible.
        let r_long = p.zero_rate(10_000.0);
        let expected = p.long_term_zero_rate();
        assert!(
            (r_long - expected).abs() < 1e-4,
            "r_long={} expected={}",
            r_long,
            expected
        );
    }

    #[test]
    fn test_zero_rate_consistent_with_discount_bond() {
        let p = params();
        for tau in [1.0, 2.0, 5.0, 10.0] {
            let df = p.discount_bond(0.0, tau, p.r0);
            let r = p.zero_rate(tau);
            let df_from_rate = (-r * tau).exp();
            assert!((df - df_from_rate).abs() < 1e-12, "tau={}", tau);
        }
    }

    // --- long_term_zero_rate ---

    #[test]
    fn test_long_term_zero_rate() {
        let p = params();
        // b - σ²/(2a²) = 0.05 - 0.0001/(2·0.01) = 0.05 - 0.005 = 0.045
        assert!((p.long_term_zero_rate() - 0.045).abs() < 1e-12);
    }

    #[test]
    fn test_long_term_zero_rate_less_than_b() {
        // The convexity adjustment σ²/(2a²) is always positive, so R(∞) < b
        let p = params();
        assert!(p.long_term_zero_rate() < p.b);
    }
}

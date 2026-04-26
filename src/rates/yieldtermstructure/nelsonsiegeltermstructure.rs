use std::sync::Arc;

use crate::{
    rates::{
        enums::Compounding,
        interestrate::{InterestRate, RateDefinition},
        traits::{HasReferenceDate, YieldProvider},
    },
    time::{
        date::Date,
        daycounter::DayCounter,
        enums::{Frequency, TimeUnit},
        period::Period,
    },
    utils::errors::{AtlasError, Result},
};

use super::traits::{AdvanceTermStructureInTime, YieldTermStructureTrait};

/// # NelsonSiegelTermStructure
/// A yield term structure based on the Nelson-Siegel parametric model.
///
/// The zero rate as a function of time-to-maturity `t` is:
///
/// ```text
/// r(t) = beta0
///      + beta1 * [(1 - exp(-t/tau)) / (t/tau)]
///      + beta2 * [(1 - exp(-t/tau)) / (t/tau) - exp(-t/tau)]
/// ```
///
/// where:
/// - `beta0`: long-term rate level (limit as `t → ∞`)
/// - `beta1`: short-term component (slope); `r(0) = beta0 + beta1`
/// - `beta2`: medium-term component (curvature / hump)
/// - `tau`:   decay factor — controls the location of the hump (must be > 0)
///
/// ## Advancing in time
/// Advancing **never changes** `beta0`, `beta1`, `beta2`, or `tau`. The curve shape is
/// preserved. Only `df_t0 = P(t0_original, t_new)` is updated so that
/// `discount_factor(T)` correctly returns `P(t_new, T)` for any future `T`.
/// Chained advances `t0 → t1 → t2` produce the same result as a single `t0 → t2` advance.
///
/// ## Accessors
/// - `zero_rate(t)` — raw NS zero rate for year-fraction `t` (useful for calibration/fitting).
/// - `beta0()`, `beta1()`, `beta2()`, `tau()` — model parameters.
/// - `rate_definition()` — compounding convention used to convert zero rates to DFs.
///
/// ## Constraints
/// - `tau` must be strictly positive; `new` returns `Err` otherwise.
///
/// # Example
/// ```
/// use rustatlas::prelude::*;
///
/// let ref_date = Date::new(2024, 1, 1);
/// let rate_def = RateDefinition::new(DayCounter::Actual365, Compounding::Continuous, Frequency::Annual);
/// let ns = NelsonSiegelTermStructure::new(ref_date, 0.05, -0.02, 0.01, 1.5, rate_def).unwrap();
/// let df = ns.discount_factor(Date::new(2025, 1, 1)).unwrap();
/// assert!(df > 0.0 && df < 1.0);
/// ```
#[derive(Clone, Copy)]
pub struct NelsonSiegelTermStructure {
    reference_date: Date,
    beta0: f64,
    beta1: f64,
    beta2: f64,
    tau: f64,
    rate_definition: RateDefinition,
    df_t0: f64,
    init_reference_date: Date,
}

impl NelsonSiegelTermStructure {
    pub fn new(
        reference_date: Date,
        beta0: f64,
        beta1: f64,
        beta2: f64,
        tau: f64,
        rate_definition: RateDefinition,
    ) -> Result<Self> {
        if tau <= 0.0 {
            return Err(AtlasError::InvalidValueErr(
                "Nelson-Siegel tau must be positive".to_string(),
            ));
        }
        Ok(Self {
            reference_date,
            beta0,
            beta1,
            beta2,
            tau,
            rate_definition,
            df_t0: 1.0,
            init_reference_date: reference_date,
        })
    }

    fn with_df_t0(mut self, df_t0: f64) -> Self {
        self.df_t0 = df_t0;
        self
    }

    fn with_reference_date(mut self, reference_date: Date) -> Self {
        self.reference_date = reference_date;
        self
    }

    fn with_init_reference_date(mut self, init_reference_date: Date) -> Self {
        self.init_reference_date = init_reference_date;
        self
    }
    pub fn beta0(&self) -> f64 {
        self.beta0
    }

    pub fn beta1(&self) -> f64 {
        self.beta1
    }

    pub fn beta2(&self) -> f64 {
        self.beta2
    }

    pub fn tau(&self) -> f64 {
        self.tau
    }

    pub fn rate_definition(&self) -> RateDefinition {
        self.rate_definition
    }

    fn df_t0(&self) -> f64 {
        self.df_t0
    }

    fn init_reference_date(&self) -> Date {
        self.init_reference_date
    }

    /// Returns the Nelson-Siegel zero rate for year-fraction `t`.
    ///
    /// This is the raw parametric value — useful for calibration and diagnostics.
    /// For pricing, prefer `discount_factor` or `forward_rate`.
    /// At `t == 0` returns the instantaneous short rate `beta0 + beta1`.
    pub fn zero_rate(&self, t: f64) -> f64 {
        if t <= 0.0 {
            return self.beta0 + self.beta1;
        }
        let x = t / self.tau;
        let exp_x = (-x).exp();
        let factor = (1.0 - exp_x) / x;
        self.beta0 + self.beta1 * factor + self.beta2 * (factor - exp_x)
    }
}

impl HasReferenceDate for NelsonSiegelTermStructure {
    fn reference_date(&self) -> Date {
        self.reference_date
    }
}

impl YieldProvider for NelsonSiegelTermStructure {
    fn discount_factor(&self, date: Date) -> Result<f64> {
        if date < self.reference_date {
            return Err(AtlasError::InvalidValueErr(format!(
                "Date {:?} is before reference date {:?}",
                date, self.reference_date
            )));
        }
        if date == self.reference_date {
            return Ok(1.0);
        }
        let yf = self
            .rate_definition
            .day_counter()
            .year_fraction(self.init_reference_date(), date);
        let rate = self.zero_rate(yf);
        let ir = InterestRate::from_rate_definition(rate, self.rate_definition);
        let df_t0 = self.df_t0();
        let df_t0_t = 1.0 / ir.compound_factor_from_yf(yf);
        Ok(df_t0_t / df_t0)
    }

    fn discount_factor_between_dates(&self, start_date: Date, end_date: Date) -> Result<f64> {
        let df_start = self.discount_factor(start_date)?;
        let df_end = self.discount_factor(end_date)?;
        Ok(df_end / df_start)
    }

    fn forward_rate(
        &self,
        start_date: Date,
        end_date: Date,
        comp: Compounding,
        freq: Frequency,
        day_counter: DayCounter,
    ) -> Result<f64> {
        let comp_factor = 1.0 / self.discount_factor_between_dates(start_date, end_date)?;
        let yf = day_counter.year_fraction(start_date, end_date);
        let rate_definition = RateDefinition::new(day_counter, comp, freq);
        Ok(rate_definition.implied_rate(comp_factor, yf)?.rate())
    }
}

impl AdvanceTermStructureInTime for NelsonSiegelTermStructure {
    fn advance_to_period(&self, period: Period) -> Result<Arc<dyn YieldTermStructureTrait>> {
        if period.length() < 0 {
            return Err(AtlasError::InvalidValueErr(format!(
                "Period length must be non-negative, got {}",
                period.length()
            )));
        }
        let new_reference_date = self.reference_date + period;
        // Compute P(init_reference_date, new_reference_date) directly from the model,
        // bypassing the df_t0 normalisation to avoid any circular dependency.
        let yf = self
            .rate_definition
            .day_counter()
            .year_fraction(self.init_reference_date, new_reference_date);
        let new_df_t0 = {
            let ir = InterestRate::from_rate_definition(self.zero_rate(yf), self.rate_definition);
            1.0 / ir.compound_factor_from_yf(yf)
        };
        Ok(Arc::new(
            NelsonSiegelTermStructure::new(
                new_reference_date,
                self.beta0,
                self.beta1,
                self.beta2,
                self.tau,
                self.rate_definition,
            )?
            .with_df_t0(new_df_t0)
            .with_init_reference_date(self.init_reference_date)
            .with_reference_date(new_reference_date),
        ))
    }

    fn advance_to_date(&self, date: Date) -> Result<Arc<dyn YieldTermStructureTrait>> {
        let days = (date - self.reference_date) as i32;
        if days < 0 {
            return Err(AtlasError::InvalidValueErr(format!(
                "Date {:?} is before reference date {:?}",
                date, self.reference_date
            )));
        }
        let period = Period::new(days, TimeUnit::Days);
        self.advance_to_period(period)
    }
}

impl YieldTermStructureTrait for NelsonSiegelTermStructure {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::daycounter::DayCounter;

    fn make_ns() -> NelsonSiegelTermStructure {
        let ref_date = Date::new(2024, 1, 1);
        let rate_def = RateDefinition::new(
            DayCounter::Actual365,
            Compounding::Continuous,
            Frequency::Annual,
        );
        NelsonSiegelTermStructure::new(ref_date, 0.05, -0.02, 0.01, 1.5, rate_def).unwrap()
    }

    #[test]
    fn test_tau_must_be_positive() {
        let ref_date = Date::new(2024, 1, 1);
        let rate_def = RateDefinition::default();
        let result = NelsonSiegelTermStructure::new(ref_date, 0.05, -0.02, 0.01, 0.0, rate_def);
        assert!(result.is_err());

        let result = NelsonSiegelTermStructure::new(ref_date, 0.05, -0.02, 0.01, -1.0, rate_def);
        assert!(result.is_err());
    }

    #[test]
    fn test_instantaneous_rate() {
        let ns = make_ns();
        let r0 = ns.zero_rate(0.0);
        assert!((r0 - (0.05 - 0.02)).abs() < 1e-12);
    }

    #[test]
    fn test_long_term_rate() {
        let ns = make_ns();
        // As t -> infinity, (1-exp(-t/tau))/(t/tau) -> 0 and exp(-t/tau) -> 0,
        // so r(t) -> beta0. Verify the trend: r at t=50 is closer to beta0 than r at t=1.
        let r_short = ns.zero_rate(1.0);
        let r_long = ns.zero_rate(50.0);
        assert!(
            (r_long - ns.beta0()).abs() < (r_short - ns.beta0()).abs(),
            "curve should converge to beta0: r_short={} r_long={} beta0={}",
            r_short,
            r_long,
            ns.beta0()
        );
        assert!((r_long - ns.beta0()).abs() < 1e-3);
    }

    #[test]
    fn test_advance_negative_period_fails() {
        let ns = make_ns();
        assert!(ns
            .advance_to_period(Period::new(-1, TimeUnit::Days))
            .is_err());
    }

    #[test]
    fn test_double_advance_no_error_accumulation() -> Result<()> {
        let ns = make_ns();
        let t1 = Date::new(2024, 4, 1);
        let t2 = Date::new(2024, 9, 1);
        let big_t = Date::new(2027, 1, 1);

        // single advance t0 -> t2
        let df_direct = ns.advance_to_date(t2)?.discount_factor(big_t)?;

        // double advance t0 -> t1 -> t2
        let df_chained = ns
            .advance_to_date(t1)?
            .advance_to_date(t2)?
            .discount_factor(big_t)?;

        assert!(
            (df_direct - df_chained).abs() < 1e-12,
            "direct={} chained={}",
            df_direct,
            df_chained
        );
        Ok(())
    }

    #[test]
    fn test_discount_factor_at_reference_date() -> Result<()> {
        let ns = make_ns();
        let df = ns.discount_factor(ns.reference_date())?;
        assert!((df - 1.0).abs() < 1e-12);
        Ok(())
    }

    #[test]
    fn test_discount_factor_before_reference_date() {
        let ns = make_ns();
        let before = Date::new(2023, 12, 31);
        assert!(ns.discount_factor(before).is_err());
    }

    #[test]
    fn test_discount_factor_positive_and_less_than_one() -> Result<()> {
        let ns = make_ns();
        let dates = vec![
            Date::new(2024, 7, 1),
            Date::new(2025, 1, 1),
            Date::new(2026, 1, 1),
            Date::new(2030, 1, 1),
        ];
        for date in dates {
            let df = ns.discount_factor(date)?;
            assert!(df > 0.0 && df < 1.0, "df={} for date {:?}", df, date);
        }
        Ok(())
    }

    #[test]
    fn test_discount_factor_monotonically_decreasing() -> Result<()> {
        let ns = make_ns();
        let mut prev_df = 1.0;
        for y in 1..=30 {
            let date = Date::new(2024 + y, 1, 1);
            let df = ns.discount_factor(date)?;
            assert!(df < prev_df, "DF not decreasing at year {}", y);
            prev_df = df;
        }
        Ok(())
    }

    #[test]
    fn test_discount_factor_consistency_with_zero_rate() -> Result<()> {
        let ns = make_ns();
        let date = Date::new(2026, 1, 1);
        let yf = DayCounter::Actual365.year_fraction(ns.reference_date(), date);
        let rate = ns.zero_rate(yf);
        // Continuous compounding: df = exp(-r * t)
        let expected_df = (-rate * yf).exp();
        let actual_df = ns.discount_factor(date)?;
        assert!(
            (actual_df - expected_df).abs() < 1e-12,
            "expected={}, actual={}",
            expected_df,
            actual_df
        );
        Ok(())
    }

    #[test]
    fn test_forward_rate() -> Result<()> {
        let ns = make_ns();
        let start = Date::new(2025, 1, 1);
        let end = Date::new(2026, 1, 1);
        let fwd = ns.forward_rate(
            start,
            end,
            Compounding::Continuous,
            Frequency::Annual,
            DayCounter::Actual365,
        )?;
        // Verify via discount factors
        let df_start = ns.discount_factor(start)?;
        let df_end = ns.discount_factor(end)?;
        let yf = DayCounter::Actual365.year_fraction(start, end);
        let expected_fwd = (df_start / df_end).ln() / yf;
        assert!(
            (fwd - expected_fwd).abs() < 1e-10,
            "fwd={}, expected={}",
            fwd,
            expected_fwd
        );
        Ok(())
    }

    #[test]
    fn test_advance_preserves_parameters() -> Result<()> {
        let ns = make_ns();
        let advanced = ns.advance_to_date(Date::new(2025, 1, 1))?;
        assert_eq!(advanced.reference_date(), Date::new(2025, 1, 1));
        // Forward rate from the advanced curve should still work
        let fwd = advanced.forward_rate(
            Date::new(2025, 6, 1),
            Date::new(2026, 6, 1),
            Compounding::Continuous,
            Frequency::Annual,
            DayCounter::Actual365,
        )?;
        assert!(fwd > 0.0);
        Ok(())
    }

    #[test]
    fn test_advance_to_date_before_reference_fails() {
        let ns = make_ns();
        let result = ns.advance_to_date(Date::new(2023, 1, 1));
        assert!(result.is_err());
    }

    #[test]
    fn test_flat_curve_when_beta1_beta2_zero() -> Result<()> {
        let ref_date = Date::new(2024, 1, 1);
        let rate_def = RateDefinition::new(
            DayCounter::Actual365,
            Compounding::Continuous,
            Frequency::Annual,
        );
        let ns = NelsonSiegelTermStructure::new(ref_date, 0.04, 0.0, 0.0, 1.0, rate_def)?;
        // All zero rates should be beta0
        for y in 1..=10 {
            let yf = y as f64;
            assert!((ns.zero_rate(yf) - 0.04).abs() < 1e-12);
        }
        Ok(())
    }

    #[test]
    fn test_simple_compounding() -> Result<()> {
        let ref_date = Date::new(2024, 1, 1);
        let rate_def = RateDefinition::new(
            DayCounter::Actual360,
            Compounding::Simple,
            Frequency::Annual,
        );
        let ns = NelsonSiegelTermStructure::new(ref_date, 0.05, -0.01, 0.005, 2.0, rate_def)?;
        let date = Date::new(2025, 1, 1);
        let yf = DayCounter::Actual360.year_fraction(ref_date, date);
        let rate = ns.zero_rate(yf);
        // Simple compounding: df = 1 / (1 + r * t)
        let expected_df = 1.0 / (1.0 + rate * yf);
        let actual_df = ns.discount_factor(date)?;
        assert!(
            (actual_df - expected_df).abs() < 1e-12,
            "expected={}, actual={}",
            expected_df,
            actual_df
        );
        Ok(())
    }

    // --- advance tests ---

    /// P(t1, T) from advanced curve == P(t0, T) / P(t0, t1) from original.
    #[test]
    fn test_advance_df_consistency() -> Result<()> {
        let ns = make_ns();
        let t1 = Date::new(2025, 1, 1);
        let big_t = Date::new(2027, 1, 1);

        let p_t0_t1 = ns.discount_factor(t1)?;
        let p_t0_t = ns.discount_factor(big_t)?;
        let expected = p_t0_t / p_t0_t1;

        let advanced = ns.advance_to_date(t1)?;
        let actual = advanced.discount_factor(big_t)?;

        assert!(
            (actual - expected).abs() < 1e-12,
            "actual={} expected={}",
            actual,
            expected
        );
        Ok(())
    }

    /// Advancing twice t0→t1→t2 must equal advancing once t0→t2.
    #[test]
    fn test_double_advance_equals_single_advance() -> Result<()> {
        let ns = make_ns();
        let t1 = Date::new(2025, 1, 1);
        let t2 = Date::new(2026, 1, 1);
        let big_t = Date::new(2028, 1, 1);

        let once = ns.advance_to_date(t2)?;
        let twice = ns.advance_to_date(t1)?.advance_to_date(t2)?;

        let df_once = once.discount_factor(big_t)?;
        let df_twice = twice.discount_factor(big_t)?;

        assert!(
            (df_once - df_twice).abs() < 1e-12,
            "once={} twice={}",
            df_once,
            df_twice
        );
        Ok(())
    }

    /// Forward rate between two future dates must be the same before and after advance.
    #[test]
    fn test_forward_rate_invariant_after_advance() -> Result<()> {
        let ns = make_ns();
        let t1 = Date::new(2025, 1, 1);
        let start = Date::new(2026, 1, 1);
        let end = Date::new(2027, 1, 1);

        let fwd_original = ns.forward_rate(
            start,
            end,
            Compounding::Continuous,
            Frequency::Annual,
            DayCounter::Actual365,
        )?;
        let fwd_advanced = ns.advance_to_date(t1)?.forward_rate(
            start,
            end,
            Compounding::Continuous,
            Frequency::Annual,
            DayCounter::Actual365,
        )?;

        assert!(
            (fwd_original - fwd_advanced).abs() < 1e-10,
            "original={} advanced={}",
            fwd_original,
            fwd_advanced
        );
        Ok(())
    }

    /// After advance, discount_factor at the new reference_date must be 1.0.
    #[test]
    fn test_advance_df_at_new_reference_is_one() -> Result<()> {
        let ns = make_ns();
        let t1 = Date::new(2025, 6, 1);
        let advanced = ns.advance_to_date(t1)?;
        assert!((advanced.discount_factor(t1)? - 1.0).abs() < 1e-12);
        Ok(())
    }
}

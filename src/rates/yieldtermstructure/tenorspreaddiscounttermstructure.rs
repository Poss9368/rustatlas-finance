use std::sync::Arc;

use crate::{
    math::interpolation::enums::Interpolator,
    rates::{
        enums::Compounding,
        interestrate::RateDefinition,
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

/// # TenorSpreadDiscountTermStructure
/// A yield term structure built from a grid of `(tenor, discount_factor)` pairs,
/// where the discount factor is interpolated directly in **tenor space**.
///
/// ```text
/// P(t, T) = interpolate(tenor)   where tenor = T - t (in year fractions)
/// ```
///
/// This is the discount-factor counterpart of [`TenorSpreadRateTermStructure`]:
/// instead of storing zero rates and converting them to DFs, it stores DFs directly.
/// Use this when the spread is already expressed as a discount factor per tenor
/// (e.g. liquidity spreads, cross-currency basis spreads in DF form).
///
/// ## Key properties
/// - No `RateDefinition` needed — interpolation is in DF space, no rate conversion.
/// - `discount_factor_between_dates(t1, t2)` evaluates at tenor `t2 - t1`, consistent
///   with the tenor-invariant semantics of this structure.
/// - Advancing only shifts `reference_date`; the underlying grid is **not** advanced,
///   so the spread shape remains invariant over time.
///
/// ## Constraints
/// - `tenors` and `discount_factors` must have the same length and not be empty.
///
/// # Example
/// ```
/// use rustatlas::prelude::*;
///
/// let ref_date = Date::new(2024, 1, 1);
/// let tenors = vec![
///     Period::new(0, TimeUnit::Days),
///     Period::new(1, TimeUnit::Years),
///     Period::new(2, TimeUnit::Years),
/// ];
/// let dfs = vec![1.0, 0.99, 0.97];
/// let ts = TenorSpreadDiscountTermStructure::new(
///     ref_date, tenors, dfs, DayCounter::Actual360, Interpolator::Linear, true,
/// ).unwrap();
/// let df = ts.discount_factor(ref_date + Period::new(1, TimeUnit::Years)).unwrap();
/// assert!((df - 0.99).abs() < 1e-12);
/// ```
#[derive(Clone)]
pub struct TenorSpreadDiscountTermStructure {
    reference_date: Date,
    tenors: Arc<[Period]>,
    discount_factors: Arc<[f64]>,
    day_counter: DayCounter,
    year_fractions: Vec<f64>,
    interpolator: Interpolator,
    enable_extrapolation: bool,
}

impl TenorSpreadDiscountTermStructure {
    pub fn new(
        reference_date: Date,
        tenors: Vec<Period>,
        discount_factors: Vec<f64>,
        day_counter: DayCounter,
        interpolator: Interpolator,
        enable_extrapolation: bool,
    ) -> Result<Self> {
        if tenors.is_empty() {
            return Err(AtlasError::InvalidValueErr(
                "Tenors must not be empty".to_string(),
            ));
        }
        if tenors.len() != discount_factors.len() {
            return Err(AtlasError::InvalidValueErr(
                "Tenors and discount_factors must have the same length".to_string(),
            ));
        }
        let year_fractions = tenors
            .iter()
            .map(|t| {
                let date = reference_date + *t;
                day_counter.year_fraction(reference_date, date)
            })
            .collect();

        Ok(Self {
            reference_date,
            tenors: tenors.into(),
            discount_factors: discount_factors.into(),
            day_counter,
            year_fractions,
            interpolator,
            enable_extrapolation,
        })
    }

    pub fn tenors(&self) -> &[Period] {
        &self.tenors
    }

    pub fn discount_factors(&self) -> &[f64] {
        &self.discount_factors
    }

    pub fn day_counter(&self) -> DayCounter {
        self.day_counter
    }

    pub fn interpolator(&self) -> Interpolator {
        self.interpolator
    }

    pub fn enable_extrapolation(&self) -> bool {
        self.enable_extrapolation
    }
}

impl HasReferenceDate for TenorSpreadDiscountTermStructure {
    fn reference_date(&self) -> Date {
        self.reference_date
    }
}

impl YieldProvider for TenorSpreadDiscountTermStructure {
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
        let yf = self.day_counter.year_fraction(self.reference_date, date);
        self.interpolator.interpolate(
            yf,
            &self.year_fractions,
            &self.discount_factors,
            self.enable_extrapolation,
        )
    }

    fn discount_factor_between_dates(&self, start_date: Date, end_date: Date) -> Result<f64> {
        let days = (end_date - start_date) as i32;
        let eval_date = self.reference_date + Period::new(days, TimeUnit::Days);
        self.discount_factor(eval_date)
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

impl AdvanceTermStructureInTime for TenorSpreadDiscountTermStructure {
    fn advance_to_period(&self, period: Period) -> Result<Arc<dyn YieldTermStructureTrait>> {
        if period.length() < 0 {
            return Err(AtlasError::InvalidValueErr(format!(
                "Period length must be non-negative, got {}",
                period.length()
            )));
        }
        let new_reference_date = self.reference_date + period;
        let year_fractions = self
            .tenors
            .iter()
            .map(|t| {
                let date = new_reference_date + *t;
                self.day_counter.year_fraction(new_reference_date, date)
            })
            .collect();
        Ok(Arc::new(Self {
            reference_date: new_reference_date,
            tenors: Arc::clone(&self.tenors),
            discount_factors: Arc::clone(&self.discount_factors),
            day_counter: self.day_counter,
            year_fractions,
            interpolator: self.interpolator,
            enable_extrapolation: self.enable_extrapolation,
        }))
    }

    fn advance_to_date(&self, date: Date) -> Result<Arc<dyn YieldTermStructureTrait>> {
        if date < self.reference_date {
            return Err(AtlasError::InvalidValueErr(format!(
                "Date {:?} is before reference date {:?}",
                date, self.reference_date
            )));
        }
        let days = (date - self.reference_date) as i32;
        self.advance_to_period(Period::new(days, TimeUnit::Days))
    }
}

impl YieldTermStructureTrait for TenorSpreadDiscountTermStructure {
    fn pillar_dates(&self) -> Option<Vec<Date>> {
        Some(
            self.tenors
                .iter()
                .map(|t| self.reference_date + *t)
                .collect(),
        )
    }
}

/// Deprecated alias — use [`TenorSpreadDiscountTermStructure`] instead.
#[deprecated(
    since = "1.1.0",
    note = "Renamed to `TenorSpreadDiscountTermStructure`. This alias will be removed in a future version."
)]
pub type TenorBasedDiscountTermStructure = TenorSpreadDiscountTermStructure;

#[cfg(test)]
mod tests {
    #[allow(deprecated)]
    use super::TenorBasedDiscountTermStructure;
    use super::TenorSpreadDiscountTermStructure;
    use crate::{
        math::interpolation::enums::Interpolator,
        rates::{
            enums::Compounding,
            interestrate::RateDefinition,
            traits::{HasReferenceDate, YieldProvider},
            yieldtermstructure::traits::AdvanceTermStructureInTime,
        },
        time::{date::Date, daycounter::DayCounter, enums::{Frequency, TimeUnit}, period::Period},
        utils::errors::Result,
    };

    fn make_ts(ref_date: Date) -> TenorSpreadDiscountTermStructure {
        let tenors = vec![
            Period::new(0, TimeUnit::Days),
            Period::new(1, TimeUnit::Years),
            Period::new(2, TimeUnit::Years),
            Period::new(3, TimeUnit::Years),
            Period::new(5, TimeUnit::Years),
        ];
        let dfs = vec![1.0, 0.99, 0.97, 0.94, 0.88];
        TenorSpreadDiscountTermStructure::new(
            ref_date,
            tenors,
            dfs,
            DayCounter::Actual360,
            Interpolator::Linear,
            true,
        )
        .unwrap()
    }

    #[test]
    fn test_discount_factor_at_reference_date_is_one() -> Result<()> {
        let ts = make_ts(Date::new(2024, 1, 1));
        assert!((ts.discount_factor(ts.reference_date())? - 1.0).abs() < 1e-12);
        Ok(())
    }

    #[test]
    fn test_discount_factor_at_pillar() -> Result<()> {
        let ref_date = Date::new(2024, 1, 1);
        let ts = make_ts(ref_date);
        let df = ts.discount_factor(ref_date + Period::new(1, TimeUnit::Years))?;
        assert!((df - 0.99).abs() < 1e-12);
        Ok(())
    }

    #[test]
    fn test_discount_factor_before_reference_fails() {
        let ts = make_ts(Date::new(2024, 1, 1));
        assert!(ts.discount_factor(Date::new(2023, 12, 31)).is_err());
    }

    #[test]
    fn test_empty_tenors_fails() {
        let result = TenorSpreadDiscountTermStructure::new(
            Date::new(2024, 1, 1),
            vec![],
            vec![],
            DayCounter::Actual360,
            Interpolator::Linear,
            true,
        );
        assert!(result.is_err());
    }

    #[test]
    fn test_mismatched_lengths_fails() {
        let result = TenorSpreadDiscountTermStructure::new(
            Date::new(2024, 1, 1),
            vec![Period::new(1, TimeUnit::Years)],
            vec![0.99, 0.97],
            DayCounter::Actual360,
            Interpolator::Linear,
            true,
        );
        assert!(result.is_err());
    }

    #[test]
    fn test_advance_negative_period_fails() {
        let ts = make_ts(Date::new(2024, 1, 1));
        assert!(ts
            .advance_to_period(Period::new(-1, TimeUnit::Days))
            .is_err());
    }

    #[test]
    fn test_advance_to_date_before_reference_fails() {
        let ts = make_ts(Date::new(2024, 1, 1));
        assert!(ts.advance_to_date(Date::new(2023, 1, 1)).is_err());
    }

    #[test]
    fn test_advance_preserves_spread_shape() -> Result<()> {
        let ref_date = Date::new(2024, 1, 1);
        let ts = make_ts(ref_date);
        let t1 = ref_date + Period::new(6, TimeUnit::Months);
        let advanced = ts.advance_to_date(t1)?;
        let df = advanced.discount_factor(t1 + Period::new(1, TimeUnit::Years))?;
        assert!((df - 0.99).abs() < 1e-12);
        Ok(())
    }

    #[test]
    fn test_double_advance_same_as_single() -> Result<()> {
        let ref_date = Date::new(2024, 1, 1);
        let ts = make_ts(ref_date);
        let t1 = ref_date + Period::new(3, TimeUnit::Months);
        let t2 = ref_date + Period::new(9, TimeUnit::Months);
        let eval = t2 + Period::new(2, TimeUnit::Years);
        let df_direct = ts.advance_to_date(t2)?.discount_factor(eval)?;
        let df_chained = ts
            .advance_to_date(t1)?
            .advance_to_date(t2)?
            .discount_factor(eval)?;
        assert!(
            (df_direct - df_chained).abs() < 1e-12,
            "direct={} chained={}",
            df_direct,
            df_chained
        );
        Ok(())
    }

    #[test]
    fn test_forward_rate_tenor_invariant() -> Result<()> {
        let ref_date = Date::new(2024, 1, 1);
        let ts = make_ts(ref_date);
        let start1 = ref_date;
        let start2 = ref_date + Period::new(6, TimeUnit::Months);
        let window = Period::new(365, TimeUnit::Days);
        let df1 = ts.discount_factor_between_dates(start1, start1 + window)?;
        let df2 = ts.discount_factor_between_dates(start2, start2 + window)?;
        assert!((df1 - df2).abs() < 1e-12, "df1={} df2={}", df1, df2);
        Ok(())
    }

    /// forward_rate(t1, t2) uses discount_factor_between_dates which evaluates
    /// at tenor = t2-t1 days from reference_date — invariant to reference_date.
    /// Both single and double advance must produce the same forward rate.
    /// Note: with day counters that vary by calendar year (e.g. Actual360 with
    /// leap years), the invariance is approximate (~1e-6) due to year-fraction
    /// rounding when tenors cross year boundaries.
    #[test]
    fn test_forward_rate_invariant_after_advance() -> Result<()> {
        let ref_date = Date::new(2024, 1, 1);
        let ts = make_ts(ref_date);
        let t1 = ref_date + Period::new(6, TimeUnit::Months);
        let fwd_start = ref_date + Period::new(1, TimeUnit::Years);
        let fwd_end   = ref_date + Period::new(2, TimeUnit::Years);

        let fwd_original = ts.forward_rate(fwd_start, fwd_end, Compounding::Simple, Frequency::Annual, DayCounter::Actual360)?;
        let fwd_advanced = ts.advance_to_date(t1)?.forward_rate(fwd_start, fwd_end, Compounding::Simple, Frequency::Annual, DayCounter::Actual360)?;
        assert!((fwd_original - fwd_advanced).abs() < 1e-4,
            "original={fwd_original} advanced={fwd_advanced}");
        Ok(())
    }

    /// Double advance t0->t1->t2 equals single advance t0->t2.
    #[test]
    fn test_double_advance_forward_rate_invariant() -> Result<()> {
        let ref_date = Date::new(2024, 1, 1);
        let ts = make_ts(ref_date);
        let t1 = ref_date + Period::new(3, TimeUnit::Months);
        let t2 = ref_date + Period::new(9, TimeUnit::Months);
        let fwd_start = ref_date + Period::new(1, TimeUnit::Years);
        let fwd_end   = ref_date + Period::new(2, TimeUnit::Years);

        let fwd_single  = ts.advance_to_date(t2)?.forward_rate(fwd_start, fwd_end, Compounding::Simple, Frequency::Annual, DayCounter::Actual360)?;
        let fwd_chained = ts.advance_to_date(t1)?.advance_to_date(t2)?.forward_rate(fwd_start, fwd_end, Compounding::Simple, Frequency::Annual, DayCounter::Actual360)?;
        // Single and double advance to the same final date must be bit-exact.
        assert!((fwd_single - fwd_chained).abs() < 1e-12,
            "single={fwd_single} chained={fwd_chained}");
        Ok(())
    }

    #[test]
    fn test_deprecated_alias_still_works() -> Result<()> {
        #[allow(deprecated)]
        let ts = TenorBasedDiscountTermStructure::new(
            Date::new(2024, 1, 1),
            vec![
                Period::new(0, TimeUnit::Days),
                Period::new(1, TimeUnit::Years),
            ],
            vec![1.0, 0.99],
            DayCounter::Actual360,
            Interpolator::Linear,
            true,
        )?;
        assert!((ts.discount_factor(Date::new(2024, 1, 1))? - 1.0).abs() < 1e-12);
        Ok(())
    }

    #[test]
    fn test_compose_with_composite() -> Result<()> {
        use crate::rates::interestrate::RateDefinition;
        use crate::rates::yieldtermstructure::{
            compositetermstructure::CompositeTermStructure,
            flatforwardtermstructure::FlatForwardTermStructure, traits::YieldTermStructureTrait,
        };
        use std::sync::Arc;

        let ref_date = Date::new(2024, 1, 1);
        let eval_date = ref_date + Period::new(1, TimeUnit::Years);
        let base: Arc<dyn YieldTermStructureTrait> = Arc::new(FlatForwardTermStructure::new(
            ref_date,
            0.05,
            RateDefinition::default(),
        ));
        let spread: Arc<dyn YieldTermStructureTrait> = Arc::new(make_ts(ref_date));
        let composite = CompositeTermStructure::new(spread, Arc::clone(&base));
        let df_base = base.discount_factor(eval_date)?;
        let df_spread = make_ts(ref_date).discount_factor(eval_date)?;
        let df_comp = composite.discount_factor(eval_date)?;
        assert!(
            (df_comp - df_base * df_spread).abs() < 1e-12,
            "composite={} base*spread={}",
            df_comp,
            df_base * df_spread
        );
        Ok(())
    }
}

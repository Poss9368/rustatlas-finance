use std::sync::Arc;

use crate::{
    rates::{
        enums::Compounding,
        interestrate::{InterestRate, RateDefinition},
        traits::{HasReferenceDate, YieldProvider},
    },
    time::{date::Date, daycounter::DayCounter, enums::Frequency, period::Period},
    utils::errors::{AtlasError, Result},
};

use super::traits::{AdvanceTermStructureInTime, YieldTermStructureTrait};

/// # FlatSpreadTermStructure
/// A constant spread term structure whose `forward_rate` is invariant to
/// `reference_date` for **any** compounding convention.
///
/// ## Motivation
/// [`FlatForwardTermStructure`] computes `discount_factor_between_dates(t1, t2)`
/// as `df(t2) / df(t1)`, where each `df` is measured from `reference_date`.
/// With Simple or Compounded conventions this ratio depends on `reference_date`,
/// so the forward rate changes when the curve is advanced in time.
///
/// `FlatSpreadTermStructure` fixes this by computing `discount_factor_between_dates`
/// directly from the tenor `yf(t1, t2)`, with no reference to `reference_date`:
///
/// ```text
/// P(t1, t2) = 1 / compound_factor(spread, yf(t1, t2))
/// ```
///
/// This makes `forward_rate(t1, t2)` equal to `spread` for any `(t1, t2)` and
/// any `reference_date` — the spread is truly constant over time.
///
/// ## Relationship to `FlatForwardTermStructure`
/// - `discount_factor(T)` is identical in both: `1 / cf(spread, yf(ref, T))`.
/// - `discount_factor_between_dates` differs: this struct evaluates at `yf(t1,t2)`;
///   `FlatForwardTermStructure` evaluates as `df(t2)/df(t1)`.
/// - With **Continuous** compounding both are equivalent (the ratio cancels exactly).
/// - With **Simple** or **Compounded**, only this struct is invariant.
///
/// ## Typical use
/// Spread component in [`CompositeTermStructure`] when the spread must remain
/// constant regardless of how far the simulation has advanced:
/// ```text
/// P_composite(t, T) = P_base(t, T) · P_spread(t, T)
/// ```
///
/// ## Advancing in time
/// `advance_to_period` / `advance_to_date` only move `reference_date`.
/// No grid, no `df_t0`, no `init_reference_date` needed — the spread scalar
/// is the same at every point in time.
///
/// ## Example
/// ```
/// use rustatlas::prelude::*;
/// use rustatlas::rates::yieldtermstructure::flatspreadtermstructure::FlatSpreadTermStructure;
///
/// let ref_date = Date::new(2024, 1, 1);
/// let rate_def = RateDefinition::new(DayCounter::Actual360, Compounding::Simple, Frequency::Annual);
/// let ts = FlatSpreadTermStructure::new(ref_date, 0.01, rate_def);
///
/// let t1 = ref_date + Period::new(1, TimeUnit::Years);
/// let t2 = ref_date + Period::new(2, TimeUnit::Years);
/// let fwd = ts.forward_rate(t1, t2, Compounding::Simple, Frequency::Annual, DayCounter::Actual360).unwrap();
/// assert!((fwd - 0.01).abs() < 1e-12);
/// ```
#[derive(Clone, Copy)]
pub struct FlatSpreadTermStructure {
    reference_date: Date,
    spread: InterestRate,
}

impl FlatSpreadTermStructure {
    pub fn new(reference_date: Date, spread: f64, rate_definition: RateDefinition) -> Self {
        Self {
            reference_date,
            spread: InterestRate::from_rate_definition(spread, rate_definition),
        }
    }

    /// Returns the spread value as a raw `f64`.
    pub fn spread_value(&self) -> f64 {
        self.spread.rate()
    }

    /// Returns the `RateDefinition` (day counter, compounding, frequency).
    pub fn rate_definition(&self) -> RateDefinition {
        self.spread.rate_definition()
    }
}

impl HasReferenceDate for FlatSpreadTermStructure {
    fn reference_date(&self) -> Date {
        self.reference_date
    }
}

impl YieldProvider for FlatSpreadTermStructure {
    /// `P(reference_date, T)` — measured from `reference_date`, consistent with
    /// `discount_factor_between_dates(reference_date, T)`.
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
        Ok(1.0 / self.spread.compound_factor(self.reference_date, date))
    }

    /// `P(t1, t2)` — depends only on the tenor `yf(t1, t2)`, not on
    /// `reference_date`. This is the key invariance property.
    fn discount_factor_between_dates(&self, start_date: Date, end_date: Date) -> Result<f64> {
        if end_date < start_date {
            return Err(AtlasError::InvalidValueErr(format!(
                "end_date {:?} is before start_date {:?}",
                end_date, start_date
            )));
        }
        if end_date == start_date {
            return Ok(1.0);
        }
        Ok(1.0 / self.spread.compound_factor(start_date, end_date))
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

impl AdvanceTermStructureInTime for FlatSpreadTermStructure {
    fn advance_to_period(&self, period: Period) -> Result<Arc<dyn YieldTermStructureTrait>> {
        if period.length() < 0 {
            return Err(AtlasError::InvalidValueErr(format!(
                "Period length must be non-negative, got {}",
                period.length()
            )));
        }
        Ok(Arc::new(Self::new(
            self.reference_date + period,
            self.spread_value(),
            self.rate_definition(),
        )))
    }

    fn advance_to_date(&self, date: Date) -> Result<Arc<dyn YieldTermStructureTrait>> {
        if date < self.reference_date {
            return Err(AtlasError::InvalidValueErr(format!(
                "Date {:?} is before reference date {:?}",
                date, self.reference_date
            )));
        }
        let days = (date - self.reference_date) as i32;
        self.advance_to_period(Period::new(days, crate::time::enums::TimeUnit::Days))
    }
}

impl YieldTermStructureTrait for FlatSpreadTermStructure {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        rates::{
            enums::Compounding,
            interestrate::RateDefinition,
            traits::YieldProvider,
            yieldtermstructure::{
                compositetermstructure::CompositeTermStructure,
                flatforwardtermstructure::FlatForwardTermStructure,
                traits::AdvanceTermStructureInTime,
            },
        },
        time::{
            date::Date,
            daycounter::DayCounter,
            enums::{Frequency, TimeUnit},
            period::Period,
        },
        utils::errors::Result,
    };

    fn simple_def() -> RateDefinition {
        RateDefinition::new(DayCounter::Actual360, Compounding::Simple, Frequency::Annual)
    }

    fn continuous_def() -> RateDefinition {
        RateDefinition::new(DayCounter::Actual360, Compounding::Continuous, Frequency::Annual)
    }

    fn make_ts(spread: f64) -> FlatSpreadTermStructure {
        FlatSpreadTermStructure::new(Date::new(2024, 1, 1), spread, simple_def())
    }

    // --- construction ---

    #[test]
    fn test_reference_date() {
        let ts = make_ts(0.01);
        assert_eq!(ts.reference_date(), Date::new(2024, 1, 1));
    }

    #[test]
    fn test_spread_value_roundtrip() {
        let ts = make_ts(0.025);
        assert!((ts.spread_value() - 0.025).abs() < 1e-15);
    }

    // --- discount_factor ---

    #[test]
    fn test_discount_factor_at_reference_date_is_one() -> Result<()> {
        let ts = make_ts(0.01);
        assert!((ts.discount_factor(ts.reference_date())? - 1.0).abs() < 1e-12);
        Ok(())
    }

    #[test]
    fn test_discount_factor_before_reference_fails() {
        let ts = make_ts(0.01);
        assert!(ts.discount_factor(Date::new(2023, 12, 31)).is_err());
    }

    #[test]
    fn test_discount_factor_positive_and_less_than_one() -> Result<()> {
        let ts = make_ts(0.05);
        let ref_date = ts.reference_date();
        for y in 1..=5i32 {
            let df = ts.discount_factor(ref_date + Period::new(y, TimeUnit::Years))?;
            assert!(df > 0.0 && df < 1.0, "df={df} at year {y}");
        }
        Ok(())
    }

    #[test]
    fn test_discount_factor_consistent_with_between_dates() -> Result<()> {
        // discount_factor(T) must equal discount_factor_between_dates(ref, T)
        let ts = make_ts(0.03);
        let ref_date = ts.reference_date();
        let t = ref_date + Period::new(2, TimeUnit::Years);
        let df1 = ts.discount_factor(t)?;
        let df2 = ts.discount_factor_between_dates(ref_date, t)?;
        assert!((df1 - df2).abs() < 1e-12, "df={df1} df_between={df2}");
        Ok(())
    }

    // --- discount_factor_between_dates ---

    #[test]
    fn test_discount_factor_between_same_dates_is_one() -> Result<()> {
        let ts = make_ts(0.05);
        let d = Date::new(2025, 6, 1);
        assert!((ts.discount_factor_between_dates(d, d)? - 1.0).abs() < 1e-12);
        Ok(())
    }

    #[test]
    fn test_discount_factor_between_inverted_fails() {
        let ts = make_ts(0.05);
        assert!(ts
            .discount_factor_between_dates(Date::new(2025, 1, 1), Date::new(2024, 1, 1))
            .is_err());
    }

    /// Core invariance property: df_between depends only on the tenor, not on
    /// where the window sits in calendar time.
    #[test]
    fn test_discount_factor_between_tenor_invariant() -> Result<()> {
        let ts = make_ts(0.05);
        let window = Period::new(365, TimeUnit::Days);
        let start1 = Date::new(2024, 1, 1);
        let start2 = Date::new(2025, 6, 1);
        let df1 = ts.discount_factor_between_dates(start1, start1 + window)?;
        let df2 = ts.discount_factor_between_dates(start2, start2 + window)?;
        assert!((df1 - df2).abs() < 1e-12, "df1={df1} df2={df2}");
        Ok(())
    }

    // --- forward_rate invariance ---

    /// forward_rate(t1, t2) must equal the spread for any (t1, t2) when the
    /// requested compounding matches the spread's compounding.
    #[test]
    fn test_forward_rate_equals_spread_simple() -> Result<()> {
        let spread = 0.01_f64;
        let ts = FlatSpreadTermStructure::new(Date::new(2024, 1, 1), spread, simple_def());
        let ref_date = ts.reference_date();
        let t1 = ref_date + Period::new(1, TimeUnit::Years);
        let t2 = ref_date + Period::new(2, TimeUnit::Years);
        let fwd = ts.forward_rate(t1, t2, Compounding::Simple, Frequency::Annual, DayCounter::Actual360)?;
        assert!((fwd - spread).abs() < 1e-12, "fwd={fwd}");
        Ok(())
    }

    #[test]
    fn test_forward_rate_equals_spread_continuous() -> Result<()> {
        let spread = 0.02_f64;
        let ts = FlatSpreadTermStructure::new(Date::new(2024, 1, 1), spread, continuous_def());
        let ref_date = ts.reference_date();
        let t1 = ref_date + Period::new(1, TimeUnit::Years);
        let t2 = ref_date + Period::new(2, TimeUnit::Years);
        let fwd = ts.forward_rate(t1, t2, Compounding::Continuous, Frequency::Annual, DayCounter::Actual360)?;
        assert!((fwd - spread).abs() < 1e-12, "fwd={fwd}");
        Ok(())
    }

    /// forward_rate must be invariant to reference_date for Simple compounding —
    /// this is the key difference from FlatForwardTermStructure.
    #[test]
    fn test_forward_rate_invariant_after_advance_simple() -> Result<()> {
        let ts = make_ts(0.05);
        let ref_date = ts.reference_date();
        let t1 = ref_date + Period::new(6, TimeUnit::Months);
        let fwd_start = ref_date + Period::new(1, TimeUnit::Years);
        let fwd_end   = ref_date + Period::new(2, TimeUnit::Years);

        let fwd_original = ts.forward_rate(fwd_start, fwd_end, Compounding::Simple, Frequency::Annual, DayCounter::Actual360)?;
        let fwd_advanced = ts.advance_to_date(t1)?.forward_rate(fwd_start, fwd_end, Compounding::Simple, Frequency::Annual, DayCounter::Actual360)?;
        assert!((fwd_original - fwd_advanced).abs() < 1e-12,
            "original={fwd_original} advanced={fwd_advanced}");
        Ok(())
    }

    /// Contrast: FlatForwardTermStructure is NOT invariant with Simple compounding.
    #[test]
    fn test_flat_forward_not_invariant_simple_for_contrast() -> Result<()> {
        let ref_date = Date::new(2024, 1, 1);
        let ts = FlatForwardTermStructure::new(ref_date, 0.05, simple_def());
        let t1 = ref_date + Period::new(6, TimeUnit::Months);
        let fwd_start = ref_date + Period::new(1, TimeUnit::Years);
        let fwd_end   = ref_date + Period::new(2, TimeUnit::Years);

        let fwd_original = ts.forward_rate(fwd_start, fwd_end, Compounding::Simple, Frequency::Annual, DayCounter::Actual360)?;
        let fwd_advanced = ts.advance_to_date(t1)?.forward_rate(fwd_start, fwd_end, Compounding::Simple, Frequency::Annual, DayCounter::Actual360)?;
        assert!((fwd_original - fwd_advanced).abs() > 1e-6,
            "FlatForward should NOT be invariant with Simple: original={fwd_original} advanced={fwd_advanced}");
        Ok(())
    }

    // --- advance ---

    #[test]
    fn test_advance_to_date_changes_reference_date() -> Result<()> {
        let ts = make_ts(0.01);
        let t1 = Date::new(2025, 6, 1);
        let advanced = ts.advance_to_date(t1)?;
        assert_eq!(advanced.reference_date(), t1);
        Ok(())
    }

    #[test]
    fn test_advance_to_date_before_reference_fails() {
        let ts = make_ts(0.01);
        assert!(ts.advance_to_date(Date::new(2023, 1, 1)).is_err());
    }

    #[test]
    fn test_advance_negative_period_fails() {
        let ts = make_ts(0.01);
        assert!(ts.advance_to_period(Period::new(-1, TimeUnit::Days)).is_err());
    }

    #[test]
    fn test_advance_preserves_spread() -> Result<()> {
        let ts = make_ts(0.03);
        let advanced = ts.advance_to_date(Date::new(2025, 1, 1))?;
        let new_ref = advanced.reference_date();
        let t2 = new_ref + Period::new(1, TimeUnit::Years);
        let fwd = advanced.forward_rate(new_ref, t2, Compounding::Simple, Frequency::Annual, DayCounter::Actual360)?;
        assert!((fwd - 0.03).abs() < 1e-12, "fwd={fwd}");
        Ok(())
    }

    #[test]
    fn test_double_advance_same_as_single() -> Result<()> {
        let ts = make_ts(0.05);
        let ref_date = ts.reference_date();
        let t1 = ref_date + Period::new(3, TimeUnit::Months);
        let t2 = ref_date + Period::new(9, TimeUnit::Months);
        let fwd_start = ref_date + Period::new(1, TimeUnit::Years);
        let fwd_end   = ref_date + Period::new(2, TimeUnit::Years);

        let fwd_single  = ts.advance_to_date(t2)?.forward_rate(fwd_start, fwd_end, Compounding::Simple, Frequency::Annual, DayCounter::Actual360)?;
        let fwd_chained = ts.advance_to_date(t1)?.advance_to_date(t2)?.forward_rate(fwd_start, fwd_end, Compounding::Simple, Frequency::Annual, DayCounter::Actual360)?;
        assert!((fwd_single - fwd_chained).abs() < 1e-12,
            "single={fwd_single} chained={fwd_chained}");
        Ok(())
    }

    #[test]
    fn test_discount_factor_at_new_reference_is_one_after_advance() -> Result<()> {
        let ts = make_ts(0.05);
        let t1 = Date::new(2025, 6, 1);
        let advanced = ts.advance_to_date(t1)?;
        assert!((advanced.discount_factor(t1)? - 1.0).abs() < 1e-12);
        Ok(())
    }

    // --- composite integration ---

    /// When used as spread in CompositeTermStructure, the composite forward rate
    /// must be invariant to reference_date advance with Simple compounding.
    #[test]
    fn test_composite_forward_rate_invariant_with_flat_spread() -> Result<()> {
        use std::sync::Arc;
        let ref_date = Date::new(2024, 1, 1);
        let base = Arc::new(FlatForwardTermStructure::new(ref_date, 0.05, continuous_def()));
        let spread = Arc::new(FlatSpreadTermStructure::new(ref_date, 0.01, simple_def()));
        let composite = CompositeTermStructure::new(spread, base);

        let t1 = ref_date + Period::new(6, TimeUnit::Months);
        let fwd_start = ref_date + Period::new(1, TimeUnit::Years);
        let fwd_end   = ref_date + Period::new(2, TimeUnit::Years);

        let fwd_original = composite.forward_rate(fwd_start, fwd_end, Compounding::Simple, Frequency::Annual, DayCounter::Actual360)?;
        let fwd_advanced = composite.advance_to_date(t1)?.forward_rate(fwd_start, fwd_end, Compounding::Simple, Frequency::Annual, DayCounter::Actual360)?;
        // The spread component is invariant; the base (continuous) is also invariant.
        // So the composite must be invariant too.
        assert!((fwd_original - fwd_advanced).abs() < 1e-10,
            "original={fwd_original} advanced={fwd_advanced}");
        Ok(())
    }
}

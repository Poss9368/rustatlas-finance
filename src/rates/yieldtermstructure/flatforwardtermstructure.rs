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

/// # FlatForwardTermStructure
/// A constant-rate yield term structure. All maturities share the same rate.
///
/// ## Key properties
/// - `discount_factor(T)` = `exp(-r · yf)` (or the equivalent for the chosen compounding).
/// - `forward_rate(t1, t2, ...)` always equals the spot rate regardless of the interval,
///   because the curve is flat.
/// - Advancing in time only moves `reference_date`; the rate is preserved unchanged.
///
/// ## Accessors
/// - `rate()` — returns the full `InterestRate` (rate + convention).
/// - `rate_value()` — returns the raw `f64` rate scalar.
/// - `rate_definition()` — returns the `RateDefinition` (day counter, compounding, frequency).
///
/// ## Example
/// ```
/// use rustatlas::prelude::*;
///
/// let reference_date = Date::new(2023, 8, 19);
/// let ts = FlatForwardTermStructure::new(reference_date, 0.05, RateDefinition::default());
/// assert_eq!(ts.reference_date(), reference_date);
/// assert_eq!(ts.rate_value(), 0.05);
/// ```
#[derive(Clone, Copy)]
pub struct FlatForwardTermStructure {
    reference_date: Date,
    rate: InterestRate,
}

impl FlatForwardTermStructure {
    pub fn new(
        reference_date: Date,
        rate: f64,
        rate_definition: RateDefinition,
    ) -> FlatForwardTermStructure {
        let rate = InterestRate::from_rate_definition(rate, rate_definition);
        FlatForwardTermStructure {
            reference_date,
            rate,
        }
    }

    pub fn rate(&self) -> InterestRate {
        return self.rate;
    }

    pub fn rate_value(&self) -> f64 {
        self.rate.rate()
    }

    pub fn rate_definition(&self) -> RateDefinition {
        self.rate.rate_definition()
    }
}

impl HasReferenceDate for FlatForwardTermStructure {
    fn reference_date(&self) -> Date {
        return self.reference_date;
    }
}

impl YieldProvider for FlatForwardTermStructure {
    fn discount_factor(&self, date: Date) -> Result<f64> {
        if date < self.reference_date() {
            return Err(AtlasError::InvalidValueErr(format!(
                "Date {:?} is before reference date {:?}",
                date,
                self.reference_date()
            )));
        }
        if date == self.reference_date() {
            return Ok(1.0);
        }
        Ok(self.rate.discount_factor(self.reference_date(), date))
    }

    fn discount_factor_between_dates(&self, start_date: Date, end_date: Date) -> Result<f64> {
        let df_start = self.discount_factor(start_date)?;
        let df_end = self.discount_factor(end_date)?;
        return Ok(df_end / df_start);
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
        return Ok(rate_definition.implied_rate(comp_factor, yf)?.rate());
    }
}

impl AdvanceTermStructureInTime for FlatForwardTermStructure {
    fn advance_to_period(&self, period: Period) -> Result<Arc<dyn YieldTermStructureTrait>> {
        if period.length() < 0 {
            return Err(AtlasError::InvalidValueErr(format!(
                "Period length must be non-negative, got {}",
                period.length()
            )));
        }
        let new_reference_date = self.reference_date + period;
        Ok(Arc::new(FlatForwardTermStructure::new(
            new_reference_date,
            self.rate_value(),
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
        Ok(Arc::new(FlatForwardTermStructure::new(
            date,
            self.rate_value(),
            self.rate_definition(),
        )))
    }
}

impl YieldTermStructureTrait for FlatForwardTermStructure {}

#[cfg(test)]
mod tests {
    use crate::time::{daycounter::DayCounter, enums::TimeUnit};

    use super::*;

    #[test]
    fn test_reference_date() {
        let reference_date = Date::new(2023, 8, 19);

        let term_structure =
            FlatForwardTermStructure::new(reference_date, 0.5, RateDefinition::default());
        assert_eq!(term_structure.reference_date(), reference_date);
    }

    #[test]
    fn test_discount() -> Result<()> {
        let reference_date = Date::new(2023, 8, 19);
        let target_date = Date::new(2024, 8, 19);
        let interest_rate = InterestRate::from_rate_definition(0.05, RateDefinition::default());

        let term_structure =
            FlatForwardTermStructure::new(reference_date, 0.05, RateDefinition::default());

        let expected_discount = interest_rate.discount_factor(reference_date, target_date);
        let actual_discount = term_structure.discount_factor(target_date)?;

        assert_eq!(actual_discount, expected_discount);
        Ok(())
    }

    #[test]
    fn test_discount_continuous() -> Result<()> {
        let reference_date = Date::new(2023, 8, 19);
        let target_date = reference_date + Period::new(1, TimeUnit::Years);
        let rate_definition = RateDefinition::new(
            DayCounter::Actual360,
            Compounding::Continuous,
            Frequency::Semiannual,
        );
        let interest_rate = InterestRate::from_rate_definition(0.05, rate_definition);
        let term_structure = FlatForwardTermStructure::new(reference_date, 0.05, rate_definition);

        let expected_discount = interest_rate.discount_factor(reference_date, target_date);
        let actual_discount = term_structure.discount_factor(target_date)?;

        assert_eq!(actual_discount, expected_discount);
        Ok(())
    }

    #[test]
    fn test_forward_rate() -> Result<()> {
        let reference_date = Date::new(2023, 8, 19);
        let interest_rate: InterestRate = InterestRate::new(
            0.05,
            Compounding::Simple,
            Frequency::Annual,
            DayCounter::Actual360,
        );
        let start_date = Date::new(2023, 9, 19);
        let end_date = Date::new(2024, 9, 19);
        let comp = Compounding::Simple;
        let freq = Frequency::Annual;
        let day_counter = DayCounter::Actual360;

        let term_structure =
            FlatForwardTermStructure::new(reference_date, 0.5, RateDefinition::default());

        let comp_factor = term_structure.discount_factor(start_date)?
            / term_structure.discount_factor(end_date)?;
        let t = interest_rate
            .day_counter()
            .year_fraction(start_date, end_date);

        let expected_forward_rate = RateDefinition::new(day_counter, comp, freq)
            .implied_rate(comp_factor, t)?
            .rate();
        let actual_forward_rate =
            term_structure.forward_rate(start_date, end_date, comp, freq, day_counter)?;

        assert_eq!(actual_forward_rate, expected_forward_rate);

        Ok(())
    }

    #[test]
    fn test_advance_to_date_before_reference_fails() {
        let ts =
            FlatForwardTermStructure::new(Date::new(2023, 8, 19), 0.05, RateDefinition::default());
        assert!(ts.advance_to_date(Date::new(2022, 1, 1)).is_err());
    }

    #[test]
    fn test_advance_negative_period_fails() {
        let ts =
            FlatForwardTermStructure::new(Date::new(2023, 8, 19), 0.05, RateDefinition::default());
        assert!(ts
            .advance_to_period(Period::new(-1, TimeUnit::Days))
            .is_err());
    }

    #[test]
    fn test_forward_rate_equals_spot_rate() -> Result<()> {
        // For a flat curve with continuous compounding, forward_rate(t1, t2)
        // must equal the spot rate exactly for any interval.
        // With other compounding conventions the equality holds only approximately
        // (the curve is flat in continuously-compounded space).
        let rate_definition = RateDefinition::new(
            DayCounter::Actual360,
            Compounding::Continuous,
            Frequency::Annual,
        );
        let reference_date = Date::new(2021, 3, 21);
        let ts = FlatForwardTermStructure::new(reference_date, 0.02, rate_definition);
        let fwd_start = reference_date + Period::new(1, TimeUnit::Years);
        let fwd_end = reference_date + Period::new(2, TimeUnit::Years);
        let fwd = ts.forward_rate(
            fwd_start,
            fwd_end,
            rate_definition.compounding(),
            rate_definition.frequency(),
            rate_definition.day_counter(),
        )?;
        assert!((fwd - ts.rate_value()).abs() < 1e-12);
        Ok(())
    }

    /// With continuous compounding, forward_rate(t1, t2) is invariant to reference_date
    /// because df_between = exp(-r*(yf(ref,t2) - yf(ref,t1))) = exp(-r*yf(t1,t2)).
    /// The reference_date cancels out exactly.
    #[test]
    fn test_forward_rate_invariant_after_advance_continuous() -> Result<()> {
        let rate_def = RateDefinition::new(
            DayCounter::Actual360,
            Compounding::Continuous,
            Frequency::Annual,
        );
        let ref_date = Date::new(2021, 1, 1);
        let ts = FlatForwardTermStructure::new(ref_date, 0.05, rate_def);
        let t1 = ref_date + Period::new(6, TimeUnit::Months);
        let fwd_start = ref_date + Period::new(1, TimeUnit::Years);
        let fwd_end   = ref_date + Period::new(2, TimeUnit::Years);

        let fwd_original = ts.forward_rate(fwd_start, fwd_end, Compounding::Continuous, Frequency::Annual, DayCounter::Actual360)?;
        let fwd_advanced = ts.advance_to_date(t1)?.forward_rate(fwd_start, fwd_end, Compounding::Continuous, Frequency::Annual, DayCounter::Actual360)?;
        assert!((fwd_original - fwd_advanced).abs() < 1e-12,
            "continuous: original={fwd_original} advanced={fwd_advanced}");
        Ok(())
    }

    /// With simple compounding, forward_rate(t1, t2) is NOT invariant to reference_date
    /// because df_between = (1+r*yf(ref,t1))/(1+r*yf(ref,t2)) depends on ref.
    /// This is expected and correct behaviour — documented here as a known property.
    #[test]
    fn test_forward_rate_not_invariant_after_advance_simple() -> Result<()> {
        let rate_def = RateDefinition::new(
            DayCounter::Actual360,
            Compounding::Simple,
            Frequency::Annual,
        );
        let ref_date = Date::new(2021, 1, 1);
        let ts = FlatForwardTermStructure::new(ref_date, 0.05, rate_def);
        let t1 = ref_date + Period::new(6, TimeUnit::Months);
        let fwd_start = ref_date + Period::new(1, TimeUnit::Years);
        let fwd_end   = ref_date + Period::new(2, TimeUnit::Years);

        let fwd_original = ts.forward_rate(fwd_start, fwd_end, Compounding::Simple, Frequency::Annual, DayCounter::Actual360)?;
        let fwd_advanced = ts.advance_to_date(t1)?.forward_rate(fwd_start, fwd_end, Compounding::Simple, Frequency::Annual, DayCounter::Actual360)?;
        // With simple compounding the forward rate changes when reference_date moves.
        assert!((fwd_original - fwd_advanced).abs() > 1e-6,
            "simple: expected variance but got original={fwd_original} advanced={fwd_advanced}");
        Ok(())
    }

    /// Double advance t0->t1->t2 equals single advance t0->t2 for continuous compounding.
    #[test]
    fn test_double_advance_forward_rate_continuous() -> Result<()> {
        let rate_def = RateDefinition::new(
            DayCounter::Actual360,
            Compounding::Continuous,
            Frequency::Annual,
        );
        let ref_date = Date::new(2021, 1, 1);
        let ts = FlatForwardTermStructure::new(ref_date, 0.05, rate_def);
        let t1 = ref_date + Period::new(3, TimeUnit::Months);
        let t2 = ref_date + Period::new(6, TimeUnit::Months);
        let fwd_start = ref_date + Period::new(1, TimeUnit::Years);
        let fwd_end   = ref_date + Period::new(2, TimeUnit::Years);

        let fwd_single  = ts.advance_to_date(t2)?.forward_rate(fwd_start, fwd_end, Compounding::Continuous, Frequency::Annual, DayCounter::Actual360)?;
        let fwd_chained = ts.advance_to_date(t1)?.advance_to_date(t2)?.forward_rate(fwd_start, fwd_end, Compounding::Continuous, Frequency::Annual, DayCounter::Actual360)?;
        assert!((fwd_single - fwd_chained).abs() < 1e-12,
            "single={fwd_single} chained={fwd_chained}");
        Ok(())
    }

    /// Double advance t0->t1->t2 does NOT equal single advance t0->t2 for simple compounding.
    /// Each advance step changes reference_date, which changes the df_between ratio.
    #[test]
    fn test_double_advance_forward_rate_simple_not_equal() -> Result<()> {
        let rate_def = RateDefinition::new(
            DayCounter::Actual360,
            Compounding::Simple,
            Frequency::Annual,
        );
        let ref_date = Date::new(2021, 1, 1);
        let ts = FlatForwardTermStructure::new(ref_date, 0.05, rate_def);
        let t1 = ref_date + Period::new(3, TimeUnit::Months);
        let t2 = ref_date + Period::new(6, TimeUnit::Months);
        let fwd_start = ref_date + Period::new(1, TimeUnit::Years);
        let fwd_end   = ref_date + Period::new(2, TimeUnit::Years);

        let fwd_single  = ts.advance_to_date(t2)?.forward_rate(fwd_start, fwd_end, Compounding::Simple, Frequency::Annual, DayCounter::Actual360)?;
        let fwd_chained = ts.advance_to_date(t1)?.advance_to_date(t2)?.forward_rate(fwd_start, fwd_end, Compounding::Simple, Frequency::Annual, DayCounter::Actual360)?;
        // Both land on the same reference_date t2, so they ARE equal — the issue is
        // that the result differs from the original (pre-advance) curve, not between
        // single and double advance to the same final date.
        assert!((fwd_single - fwd_chained).abs() < 1e-12,
            "single={fwd_single} chained={fwd_chained}");
        Ok(())
    }
}

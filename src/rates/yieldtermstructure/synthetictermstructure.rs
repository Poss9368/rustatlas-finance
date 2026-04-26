use std::sync::Arc;

use crate::{
    rates::{
        enums::Compounding,
        interestrate::RateDefinition,
        traits::{HasReferenceDate, YieldProvider},
        yieldtermstructure::traits::{AdvanceTermStructureInTime, YieldTermStructureTrait},
    },
    time::{date::Date, daycounter::DayCounter, enums::Frequency, period::Period},
    utils::errors::{AtlasError, Result},
};

/// # SyntheticTermStructure
/// A yield term structure defined as the ratio of products of discount factors:
///
/// ```text
/// P_synthetic(t, T) = ∏ P_numerator_i(t, T) / ∏ P_denominator_i(t, T)
/// ```
///
/// This allows constructing implied curves from existing ones. Common use cases:
/// - Cross-currency basis curve: `P_CLP_USD = P_CLP / P_USD`
/// - FX forward curve: numerator = local currency curve, denominator = foreign currency curve
/// - Product of curves: multiple numerator curves, empty denominator
///
/// ## Edge cases
/// - Empty numerator → numerator product = `1.0` (identity)
/// - Empty denominator → denominator product = `1.0` (no division)
/// - Both empty → `P = 1.0` (flat curve at zero rate); valid but likely a construction error
///
/// ## Advancing in time
/// `advance_to_date` / `advance_to_period` advance **all** underlying curves together.
/// Chained advances produce the same result as a single advance because each underlying
/// curve handles its own advance correctly.
/// Advancing underlying curves externally after construction has **no effect** on this
/// structure — it holds `Arc` references to the original instances.
///
/// ## Accessors
/// - `numerator_curves()` — the curves whose DFs are multiplied in the numerator.
/// - `denominator_curves()` — the curves whose DFs are multiplied in the denominator.
#[derive(Clone)]
pub struct SyntheticTermStructure {
    date_reference: Date,
    numerator_curves: Vec<Arc<dyn YieldTermStructureTrait>>,
    denominator_curves: Vec<Arc<dyn YieldTermStructureTrait>>,
}

impl SyntheticTermStructure {
    pub fn new(
        date_reference: Date,
        numerator_curves: Vec<Arc<dyn YieldTermStructureTrait>>,
        denominator_curves: Vec<Arc<dyn YieldTermStructureTrait>>,
    ) -> Self {
        Self {
            date_reference,
            numerator_curves,
            denominator_curves,
        }
    }

    /// Returns the curves whose discount factors are multiplied in the numerator.
    pub fn numerator_curves(&self) -> &Vec<Arc<dyn YieldTermStructureTrait>> {
        &self.numerator_curves
    }

    /// Returns the curves whose discount factors are multiplied in the denominator.
    pub fn denominator_curves(&self) -> &Vec<Arc<dyn YieldTermStructureTrait>> {
        &self.denominator_curves
    }
}

impl HasReferenceDate for SyntheticTermStructure {
    fn reference_date(&self) -> Date {
        self.date_reference
    }
}

impl YieldProvider for SyntheticTermStructure {
    fn discount_factor(&self, date: Date) -> Result<f64> {
        if date < self.date_reference {
            return Err(AtlasError::InvalidValueErr(format!(
                "Date {:?} is before reference date {:?}",
                date, self.date_reference
            )));
        }
        if date == self.date_reference {
            return Ok(1.0);
        }
        let numerator = self
            .numerator_curves
            .iter()
            .try_fold(1.0, |acc, ts| ts.discount_factor(date).map(|df| acc * df))?;
        let denominator = self
            .denominator_curves
            .iter()
            .try_fold(1.0, |acc, ts| ts.discount_factor(date).map(|df| acc * df))?;
        Ok(numerator / denominator)
    }

    fn discount_factor_between_dates(&self, start_date: Date, end_date: Date) -> Result<f64> {
        let numerator = self.numerator_curves.iter().try_fold(1.0, |acc, ts| {
            ts.discount_factor_between_dates(start_date, end_date)
                .map(|df| acc * df)
        })?;
        let denominator = self.denominator_curves.iter().try_fold(1.0, |acc, ts| {
            ts.discount_factor_between_dates(start_date, end_date)
                .map(|df| acc * df)
        })?;
        Ok(numerator / denominator)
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

impl AdvanceTermStructureInTime for SyntheticTermStructure {
    fn advance_to_date(&self, date: Date) -> Result<Arc<dyn YieldTermStructureTrait>> {
        if date < self.date_reference {
            return Err(AtlasError::InvalidValueErr(format!(
                "Date {:?} is before reference date {:?}",
                date, self.date_reference
            )));
        }
        let new_numerator = self
            .numerator_curves
            .iter()
            .map(|ts| ts.advance_to_date(date))
            .collect::<Result<Vec<_>>>()?;
        let new_denominator = self
            .denominator_curves
            .iter()
            .map(|ts| ts.advance_to_date(date))
            .collect::<Result<Vec<_>>>()?;
        Ok(Arc::new(SyntheticTermStructure::new(
            date,
            new_numerator,
            new_denominator,
        )))
    }

    fn advance_to_period(&self, period: Period) -> Result<Arc<dyn YieldTermStructureTrait>> {
        if period.length() < 0 {
            return Err(AtlasError::InvalidValueErr(format!(
                "Period length must be non-negative, got {}",
                period.length()
            )));
        }
        let new_reference_date = self.reference_date() + period;
        self.advance_to_date(new_reference_date)
    }
}

impl YieldTermStructureTrait for SyntheticTermStructure {
    fn pillar_dates(&self) -> Option<Vec<Date>> {
        if let Some(dates) = self
            .numerator_curves
            .first()
            .and_then(|ts| ts.pillar_dates())
        {
            return Some(dates);
        }
        if let Some(dates) = self
            .denominator_curves
            .first()
            .and_then(|ts| ts.pillar_dates())
        {
            return Some(dates);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::{
        math::interpolation::enums::Interpolator,
        rates::{
            enums::Compounding,
            interestrate::RateDefinition,
            traits::YieldProvider,
            yieldtermstructure::{
                discounttermstructure::DiscountTermStructure,
                flatforwardtermstructure::FlatForwardTermStructure,
                synthetictermstructure::SyntheticTermStructure,
                traits::{AdvanceTermStructureInTime, YieldTermStructureTrait},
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

    fn make_discount_ts(
        ref_date: Date,
        discount_factors: Vec<f64>,
    ) -> Arc<dyn YieldTermStructureTrait> {
        let dates = vec![
            ref_date,
            Date::new(2020, 4, 1),
            Date::new(2020, 7, 1),
            Date::new(2020, 10, 1),
            Date::new(2021, 1, 1),
        ];
        Arc::new(
            DiscountTermStructure::new(
                dates,
                discount_factors,
                DayCounter::Actual360,
                Interpolator::Linear,
                true,
            )
            .unwrap(),
        )
    }

    #[test]
    fn test_numerator_over_denominator() -> Result<()> {
        let ref_date = Date::new(2020, 1, 1);
        let ts1 = make_discount_ts(ref_date, vec![1.0, 0.99, 0.98, 0.97, 0.96]);
        let ts2 = make_discount_ts(ref_date, vec![1.0, 0.98, 0.96, 0.94, 0.92]);
        let synthetic = SyntheticTermStructure::new(ref_date, vec![ts1], vec![ts2]);
        // at 2020-04-01: ts1 df = 0.99, ts2 df = 0.98 → synthetic = 0.99 / 0.98
        let df = synthetic.discount_factor(Date::new(2020, 4, 1))?;
        assert!((df - 0.99 / 0.98).abs() < 1e-12);
        Ok(())
    }

    #[test]
    fn test_product_of_numerators() -> Result<()> {
        let ref_date = Date::new(2020, 1, 1);
        let ts1 = make_discount_ts(ref_date, vec![1.0, 0.99, 0.98, 0.97, 0.96]);
        let ts2 = make_discount_ts(ref_date, vec![1.0, 0.98, 0.96, 0.94, 0.92]);
        let synthetic = SyntheticTermStructure::new(ref_date, vec![ts1, ts2], vec![]);
        let df = synthetic.discount_factor(Date::new(2020, 7, 1))?;
        assert!((df - 0.98 * 0.96).abs() < 1e-5);
        Ok(())
    }

    #[test]
    fn test_inverse_of_denominator_product() -> Result<()> {
        let ref_date = Date::new(2020, 1, 1);
        let ts1 = make_discount_ts(ref_date, vec![1.0, 0.99, 0.98, 0.97, 0.96]);
        let ts2 = make_discount_ts(ref_date, vec![1.0, 0.98, 0.96, 0.94, 0.92]);
        let synthetic = SyntheticTermStructure::new(ref_date, vec![], vec![ts1, ts2]);
        let df = synthetic.discount_factor(Date::new(2020, 7, 1))?;
        assert!((df - 1.0 / (0.98 * 0.96)).abs() < 1e-5);
        Ok(())
    }

    #[test]
    fn test_discount_factor_at_reference_date_is_one() -> Result<()> {
        let ref_date = Date::new(2020, 1, 1);
        let ts1 = make_discount_ts(ref_date, vec![1.0, 0.99, 0.98, 0.97, 0.96]);
        let ts2 = make_discount_ts(ref_date, vec![1.0, 0.98, 0.96, 0.94, 0.92]);
        let synthetic = SyntheticTermStructure::new(ref_date, vec![ts1], vec![ts2]);
        assert!((synthetic.discount_factor(ref_date)? - 1.0).abs() < 1e-12);
        Ok(())
    }

    #[test]
    fn test_discount_factor_before_reference_fails() {
        let ref_date = Date::new(2020, 1, 1);
        let ts1 = make_discount_ts(ref_date, vec![1.0, 0.99, 0.98, 0.97, 0.96]);
        let synthetic = SyntheticTermStructure::new(ref_date, vec![ts1], vec![]);
        assert!(synthetic.discount_factor(Date::new(2019, 12, 31)).is_err());
    }

    #[test]
    fn test_advance_to_date_before_reference_fails() {
        let ref_date = Date::new(2020, 1, 1);
        let ts1 = make_discount_ts(ref_date, vec![1.0, 0.99, 0.98, 0.97, 0.96]);
        let synthetic = SyntheticTermStructure::new(ref_date, vec![ts1], vec![]);
        assert!(synthetic.advance_to_date(Date::new(2019, 1, 1)).is_err());
    }

    #[test]
    fn test_advance_negative_period_fails() {
        let ref_date = Date::new(2020, 1, 1);
        let ts1 = make_discount_ts(ref_date, vec![1.0, 0.99, 0.98, 0.97, 0.96]);
        let synthetic = SyntheticTermStructure::new(ref_date, vec![ts1], vec![]);
        assert!(synthetic
            .advance_to_period(Period::new(-1, TimeUnit::Days))
            .is_err());
    }

    #[test]
    fn test_double_advance_same_as_single() -> Result<()> {
        let rate_def = RateDefinition::new(
            DayCounter::Actual360,
            Compounding::Continuous,
            Frequency::Annual,
        );
        let ref_date = Date::new(2020, 1, 1);
        let num: Arc<dyn YieldTermStructureTrait> =
            Arc::new(FlatForwardTermStructure::new(ref_date, 0.03, rate_def));
        let den: Arc<dyn YieldTermStructureTrait> =
            Arc::new(FlatForwardTermStructure::new(ref_date, 0.02, rate_def));
        let synthetic =
            SyntheticTermStructure::new(ref_date, vec![Arc::clone(&num)], vec![Arc::clone(&den)]);
        let t1 = Date::new(2020, 6, 1);
        let t2 = Date::new(2021, 1, 1);
        let big_t = Date::new(2022, 1, 1);

        let df_direct = synthetic.advance_to_date(t2)?.discount_factor(big_t)?;
        let df_chained = synthetic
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

    /// forward_rate(t1, t2) for two fixed future dates must be invariant to
    /// reference_date. Synthetic inherits invariance from its components.
    #[test]
    fn test_forward_rate_invariant_after_advance() -> Result<()> {
        let rate_def = RateDefinition::new(
            DayCounter::Actual360,
            Compounding::Continuous,
            Frequency::Annual,
        );
        let ref_date = Date::new(2020, 1, 1);
        let num: Arc<dyn YieldTermStructureTrait> =
            Arc::new(FlatForwardTermStructure::new(ref_date, 0.03, rate_def));
        let den: Arc<dyn YieldTermStructureTrait> =
            Arc::new(FlatForwardTermStructure::new(ref_date, 0.02, rate_def));
        let synthetic =
            SyntheticTermStructure::new(ref_date, vec![num], vec![den]);
        let t_advance = Date::new(2020, 6, 1);
        let fwd_start = Date::new(2021, 1, 1);
        let fwd_end   = Date::new(2022, 1, 1);

        let fwd_original = synthetic.forward_rate(fwd_start, fwd_end, Compounding::Continuous, Frequency::Annual, DayCounter::Actual360)?;
        let fwd_advanced = synthetic.advance_to_date(t_advance)?.forward_rate(fwd_start, fwd_end, Compounding::Continuous, Frequency::Annual, DayCounter::Actual360)?;
        assert!((fwd_original - fwd_advanced).abs() < 1e-12,
            "original={fwd_original} advanced={fwd_advanced}");
        Ok(())
    }

    /// Advancing underlying curves externally after construction must NOT
    /// affect SyntheticTermStructure — it holds Arc to the original instances.
    #[test]
    fn test_external_advance_does_not_affect_synthetic() -> Result<()> {
        let rate_def = RateDefinition::new(
            DayCounter::Actual360,
            Compounding::Continuous,
            Frequency::Annual,
        );
        let ref_date = Date::new(2020, 1, 1);
        let num: Arc<dyn YieldTermStructureTrait> =
            Arc::new(FlatForwardTermStructure::new(ref_date, 0.03, rate_def));
        let den: Arc<dyn YieldTermStructureTrait> =
            Arc::new(FlatForwardTermStructure::new(ref_date, 0.02, rate_def));

        let synthetic =
            SyntheticTermStructure::new(ref_date, vec![Arc::clone(&num)], vec![Arc::clone(&den)]);

        let eval_date = Date::new(2021, 1, 1);
        let df_before = synthetic.discount_factor(eval_date)?;

        // advance both curves externally — creates new Arc instances, originals unchanged
        let _advanced_num = num.advance_to_date(Date::new(2020, 6, 1))?;
        let _advanced_den = den.advance_to_date(Date::new(2020, 6, 1))?;

        let df_after = synthetic.discount_factor(eval_date)?;

        assert_eq!(
            df_before, df_after,
            "synthetic must not be affected by external advances of underlying curves"
        );
        Ok(())
    }
}

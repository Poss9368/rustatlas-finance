use super::traits::{AdvanceTermStructureInTime, YieldTermStructureTrait};
use crate::{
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
use std::sync::Arc;

/// # TenorSpreadRatioTermStructure
/// A spread term structure where the discount factor depends on the **tenor**
/// (time distance from the curve's reference date), not on absolute calendar dates.
///
/// ```text
/// P(t, T) = P_spread(tenor) / P_base(tenor)   where tenor = T - t (in days)
/// ```
///
/// Both `spread_curve` and `base_curve` are evaluated at their own `reference_date + tenor`,
/// so the spread shape is defined purely in tenor space and is invariant over time.
///
/// ## Construction
/// - `new`: takes `spread_curve` and `base_curve`; `reference_date` is inferred from
///   `base_curve.reference_date()`.
/// - The underlying curves are stored as `Arc<dyn YieldTermStructureTrait>` and are never
///   mutated. Advancing `base_curve` or `spread_curve` externally after construction has
///   **no effect** on this structure — it always uses the original `Arc` targets.
///
/// ## Advancing in time
/// `advance_to_period` / `advance_to_date` only shift `reference_date`. The underlying
/// curves are **not** advanced, so the spread shape remains invariant. Chained advances
/// produce the same result as a single advance by design.
///
/// ## Difference from `CompositeTermStructure`
/// `CompositeTermStructure` evaluates both curves at the same absolute calendar date and
/// advances both curves together. `TenorSpreadRatioTermStructure` evaluates both curves
/// in tenor space and never advances the underlying curves.
#[derive(Clone)]
pub struct TenorSpreadRatioTermStructure {
    date_reference: Date,
    spread_curve: Arc<dyn YieldTermStructureTrait>,
    base_curve: Arc<dyn YieldTermStructureTrait>,
}

impl TenorSpreadRatioTermStructure {
    pub fn new(
        spread_curve: Arc<dyn YieldTermStructureTrait>,
        base_curve: Arc<dyn YieldTermStructureTrait>,
    ) -> TenorSpreadRatioTermStructure {
        TenorSpreadRatioTermStructure {
            date_reference: base_curve.reference_date(),
            spread_curve,
            base_curve,
        }
    }

    fn new_with_date(
        reference_date: Date,
        spread_curve: Arc<dyn YieldTermStructureTrait>,
        base_curve: Arc<dyn YieldTermStructureTrait>,
    ) -> TenorSpreadRatioTermStructure {
        TenorSpreadRatioTermStructure {
            date_reference: reference_date,
            spread_curve,
            base_curve,
        }
    }

    /// Returns a reference to the spread curve.
    pub fn spread_curve(&self) -> &dyn YieldTermStructureTrait {
        self.spread_curve.as_ref()
    }

    /// Returns a reference to the base curve.
    pub fn base_curve(&self) -> &dyn YieldTermStructureTrait {
        self.base_curve.as_ref()
    }
}

impl HasReferenceDate for TenorSpreadRatioTermStructure {
    fn reference_date(&self) -> Date {
        self.date_reference
    }
}

impl YieldProvider for TenorSpreadRatioTermStructure {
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
        let days = (date - self.date_reference) as i32;
        let eval_date_spread =
            self.spread_curve().reference_date() + Period::new(days, TimeUnit::Days);
        let spread_discount_factor = self.spread_curve.discount_factor(eval_date_spread)?;
        let eval_date_base = self.base_curve().reference_date() + Period::new(days, TimeUnit::Days);
        let base_discount_factor = self.base_curve.discount_factor(eval_date_base)?;
        Ok(spread_discount_factor / base_discount_factor)
    }

    fn discount_factor_between_dates(&self, start_date: Date, end_date: Date) -> Result<f64> {
        if end_date < start_date {
            return Err(AtlasError::InvalidValueErr(format!(
                "end_date {:?} is before start_date {:?}",
                end_date, start_date
            )));
        }
        let days = (end_date - start_date) as i32;
        let eval_date_spread =
            self.spread_curve().reference_date() + Period::new(days, TimeUnit::Days);
        let spread_discount_factor = self.spread_curve.discount_factor(eval_date_spread)?;
        let eval_date_base = self.base_curve().reference_date() + Period::new(days, TimeUnit::Days);
        let base_discount_factor = self.base_curve.discount_factor(eval_date_base)?;
        Ok(spread_discount_factor / base_discount_factor)
    }

    fn forward_rate(
        &self,
        start_date: Date,
        end_date: Date,
        comp: Compounding,
        freq: Frequency,
        day_counter: DayCounter,
    ) -> Result<f64> {
        let rate_definition = RateDefinition::new(day_counter, comp, freq);
        let yf = day_counter.year_fraction(start_date, end_date);
        let comp_factor = 1.0 / self.discount_factor_between_dates(start_date, end_date)?;
        Ok(rate_definition.implied_rate(comp_factor, yf)?.rate())
    }
}

impl AdvanceTermStructureInTime for TenorSpreadRatioTermStructure {
    fn advance_to_period(&self, period: Period) -> Result<Arc<dyn YieldTermStructureTrait>> {
        if period.length() < 0 {
            return Err(AtlasError::InvalidValueErr(format!(
                "Period length must be non-negative, got {}",
                period.length()
            )));
        }
        let new_reference_date = self.reference_date() + period;
        Ok(Arc::new(TenorSpreadRatioTermStructure::new_with_date(
            new_reference_date,
            Arc::clone(&self.spread_curve),
            Arc::clone(&self.base_curve),
        )))
    }

    fn advance_to_date(&self, date: Date) -> Result<Arc<dyn YieldTermStructureTrait>> {
        if date < self.reference_date() {
            return Err(AtlasError::InvalidValueErr(format!(
                "Date {:?} is before reference date {:?}",
                date,
                self.reference_date()
            )));
        }
        let days = (date - self.reference_date()) as i32;
        self.advance_to_period(Period::new(days, TimeUnit::Days))
    }
}

impl YieldTermStructureTrait for TenorSpreadRatioTermStructure {
    fn pillar_dates(&self) -> Option<Vec<Date>> {
        self.base_curve.pillar_dates()
    }
}

/// Deprecated alias — use [`TenorSpreadRatioTermStructure`] instead.
#[deprecated(
    since = "1.1.0",
    note = "Renamed to `TenorSpreadRatioTermStructure`. This alias will be removed in a future version."
)]
pub type TenorBasedSpreadRateTermStructure = TenorSpreadRatioTermStructure;

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::{
        math::interpolation::enums::Interpolator,
        rates::{
            enums::Compounding,
            interestrate::RateDefinition,
            traits::{HasReferenceDate, YieldProvider},
            yieldtermstructure::{
                flatforwardtermstructure::FlatForwardTermStructure,
                traits::{AdvanceTermStructureInTime, YieldTermStructureTrait},
                zeroratetermstructure::ZeroRateTermStructure,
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

    use super::TenorSpreadRatioTermStructure;

    #[test]
    fn test_reference_date() {
        let spread_curve = Arc::new(FlatForwardTermStructure::new(
            Date::new(2020, 1, 1),
            0.1,
            RateDefinition::new(
                DayCounter::Actual360,
                Compounding::Compounded,
                Frequency::Annual,
            ),
        ));
        let base_curve = Arc::new(FlatForwardTermStructure::new(
            Date::new(2020, 1, 1),
            0.2,
            RateDefinition::new(
                DayCounter::Actual360,
                Compounding::Compounded,
                Frequency::Annual,
            ),
        ));
        let ts = TenorSpreadRatioTermStructure::new(spread_curve, base_curve);
        assert!(ts.reference_date() == Date::new(2020, 1, 1));
    }

    #[test]
    fn test_forward_rate() -> Result<()> {
        let rate_def = RateDefinition::new(
            DayCounter::Actual360,
            Compounding::Compounded,
            Frequency::Annual,
        );
        let spread_curve = Arc::new(FlatForwardTermStructure::new(
            Date::new(2020, 1, 1),
            0.03,
            rate_def,
        ));
        let base_curve = Arc::new(FlatForwardTermStructure::new(
            Date::new(2020, 1, 1),
            0.02,
            rate_def,
        ));
        let ts = TenorSpreadRatioTermStructure::new(spread_curve, base_curve);
        let start = Date::new(2020, 1, 1);
        let end = Date::new(2022, 1, 1);
        let fr = ts.forward_rate(
            start,
            end,
            Compounding::Compounded,
            Frequency::Annual,
            DayCounter::Actual360,
        )?;
        let df = ts.discount_factor_between_dates(start, end)?;
        let yf = DayCounter::Actual360.year_fraction(start, end);
        let expected = RateDefinition::new(
            DayCounter::Actual360,
            Compounding::Compounded,
            Frequency::Annual,
        )
        .implied_rate(1.0 / df, yf)?
        .rate();
        assert!((fr - expected).abs() < 1e-12);
        Ok(())
    }

    #[test]
    fn test_discount_factor() -> Result<()> {
        let rate_def = RateDefinition::new(
            DayCounter::Actual360,
            Compounding::Compounded,
            Frequency::Annual,
        );
        let spread_curve = Arc::new(FlatForwardTermStructure::new(
            Date::new(2020, 1, 1),
            0.3,
            rate_def,
        ));
        let base_curve = Arc::new(FlatForwardTermStructure::new(
            Date::new(2020, 1, 1),
            0.2,
            rate_def,
        ));
        let df_spread = spread_curve.discount_factor(Date::new(2021, 1, 1))?;
        let df_base = base_curve.discount_factor(Date::new(2021, 1, 1))?;
        let ts = TenorSpreadRatioTermStructure::new(spread_curve, base_curve);
        let df = ts.discount_factor(Date::new(2021, 1, 1))?;
        assert!((df - df_spread / df_base).abs() < 1e-12);
        assert!((df_base * df - df_spread).abs() < 1e-12);
        Ok(())
    }

    #[test]
    fn test_advance_time_spread() -> Result<()> {
        let reference_date = Date::new(2021, 1, 1);
        let dates = vec![
            Date::new(2021, 1, 1),
            Date::new(2021, 4, 1),
            Date::new(2021, 7, 1),
            Date::new(2021, 10, 1),
            Date::new(2022, 1, 1),
        ];
        let rate_def = RateDefinition::new(
            DayCounter::Actual360,
            Compounding::Continuous,
            Frequency::Annual,
        );
        let base_curve = Arc::new(
            ZeroRateTermStructure::new(
                reference_date,
                dates.clone(),
                vec![0.0, 0.01, 0.02, 0.03, 0.04],
                rate_def,
                Interpolator::Linear,
                true,
            )
            .unwrap(),
        );
        let spread_curve = Arc::new(
            ZeroRateTermStructure::new(
                reference_date,
                dates,
                vec![0.01, 0.02, 0.03, 0.04, 0.05],
                rate_def,
                Interpolator::Linear,
                true,
            )
            .unwrap(),
        );
        let ts = TenorSpreadRatioTermStructure::new(spread_curve, base_curve);
        let rate = ts
            .forward_rate(
                Date::new(2021, 1, 1),
                Date::new(2022, 1, 1),
                Compounding::Continuous,
                Frequency::Annual,
                DayCounter::Actual360,
            )
            .unwrap();
        assert!((rate - 0.01).abs() < 0.000001);
        let rate2 = ts
            .forward_rate(
                Date::new(2021, 1, 1),
                Date::new(2021, 10, 1),
                Compounding::Continuous,
                Frequency::Annual,
                DayCounter::Actual360,
            )
            .unwrap();
        assert!((rate2 - 0.01).abs() < 0.000001);
        let df = ts.discount_factor(Date::new(2022, 1, 1))?;
        assert!((df - (-0.01_f64 * 365.0 / 360.0).exp()).abs() < 0.00001);
        let new_curve = ts.advance_to_period(Period::new(1, TimeUnit::Years))?;
        let rate = new_curve
            .forward_rate(
                Date::new(2022, 1, 1),
                Date::new(2023, 1, 1),
                Compounding::Continuous,
                Frequency::Annual,
                DayCounter::Actual360,
            )
            .unwrap();
        assert!((rate - 0.01).abs() < 0.000001);
        let rate3 = new_curve
            .forward_rate(
                Date::new(2022, 1, 1),
                Date::new(2023, 7, 1),
                Compounding::Continuous,
                Frequency::Annual,
                DayCounter::Actual360,
            )
            .unwrap();
        assert!((rate3 - 0.01).abs() < 0.000001);
        let df = new_curve.discount_factor(Date::new(2023, 1, 1))?;
        assert!((df - (-0.01_f64 * 365.0 / 360.0).exp()).abs() < 0.00001);
        Ok(())
    }

    #[test]
    fn test_discount_factor_before_reference_fails() {
        let ts = TenorSpreadRatioTermStructure::new(
            Arc::new(FlatForwardTermStructure::new(
                Date::new(2020, 1, 1),
                0.03,
                RateDefinition::default(),
            )),
            Arc::new(FlatForwardTermStructure::new(
                Date::new(2020, 1, 1),
                0.02,
                RateDefinition::default(),
            )),
        );
        assert!(ts.discount_factor(Date::new(2019, 12, 31)).is_err());
    }

    #[test]
    fn test_discount_factor_at_reference_date_is_one() -> Result<()> {
        let ts = TenorSpreadRatioTermStructure::new(
            Arc::new(FlatForwardTermStructure::new(
                Date::new(2020, 1, 1),
                0.03,
                RateDefinition::default(),
            )),
            Arc::new(FlatForwardTermStructure::new(
                Date::new(2020, 1, 1),
                0.02,
                RateDefinition::default(),
            )),
        );
        assert!((ts.discount_factor(Date::new(2020, 1, 1))? - 1.0).abs() < 1e-12);
        Ok(())
    }

    #[test]
    fn test_discount_factor_between_dates_inverted_fails() {
        let ts = TenorSpreadRatioTermStructure::new(
            Arc::new(FlatForwardTermStructure::new(
                Date::new(2020, 1, 1),
                0.03,
                RateDefinition::default(),
            )),
            Arc::new(FlatForwardTermStructure::new(
                Date::new(2020, 1, 1),
                0.02,
                RateDefinition::default(),
            )),
        );
        assert!(ts
            .discount_factor_between_dates(Date::new(2021, 1, 1), Date::new(2020, 1, 1))
            .is_err());
    }

    #[test]
    fn test_advance_negative_period_fails() {
        let ts = TenorSpreadRatioTermStructure::new(
            Arc::new(FlatForwardTermStructure::new(
                Date::new(2020, 1, 1),
                0.03,
                RateDefinition::default(),
            )),
            Arc::new(FlatForwardTermStructure::new(
                Date::new(2020, 1, 1),
                0.02,
                RateDefinition::default(),
            )),
        );
        assert!(ts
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
        let ts = TenorSpreadRatioTermStructure::new(
            Arc::new(FlatForwardTermStructure::new(
                Date::new(2021, 1, 1),
                0.03,
                rate_def,
            )),
            Arc::new(FlatForwardTermStructure::new(
                Date::new(2021, 1, 1),
                0.02,
                rate_def,
            )),
        );
        let t1 = Date::new(2021, 6, 1);
        let t2 = Date::new(2022, 1, 1);
        let big_t = Date::new(2023, 1, 1);
        let df_direct = ts.advance_to_date(t2)?.discount_factor(big_t)?;
        let df_chained = ts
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

    /// forward_rate(t1, t2) uses discount_factor_between_dates which evaluates
    /// both underlying curves at their own origin + tenor — invariant to reference_date
    /// regardless of compounding convention.
    #[test]
    fn test_forward_rate_invariant_after_advance() -> Result<()> {
        let rate_def = RateDefinition::new(
            DayCounter::Actual360,
            Compounding::Compounded,
            Frequency::Annual,
        );
        let ref_date = Date::new(2021, 1, 1);
        let ts = TenorSpreadRatioTermStructure::new(
            Arc::new(FlatForwardTermStructure::new(ref_date, 0.03, rate_def)),
            Arc::new(FlatForwardTermStructure::new(ref_date, 0.02, rate_def)),
        );
        let t1 = ref_date + Period::new(6, TimeUnit::Months);
        let fwd_start = ref_date + Period::new(1, TimeUnit::Years);
        let fwd_end   = ref_date + Period::new(2, TimeUnit::Years);

        let fwd_original = ts.forward_rate(fwd_start, fwd_end, Compounding::Compounded, Frequency::Annual, DayCounter::Actual360)?;
        let fwd_advanced = ts.advance_to_date(t1)?.forward_rate(fwd_start, fwd_end, Compounding::Compounded, Frequency::Annual, DayCounter::Actual360)?;
        assert!((fwd_original - fwd_advanced).abs() < 1e-12,
            "original={fwd_original} advanced={fwd_advanced}");
        Ok(())
    }

    /// Double advance t0->t1->t2 equals single advance t0->t2 for forward_rate.
    #[test]
    fn test_double_advance_forward_rate_invariant() -> Result<()> {
        let rate_def = RateDefinition::new(
            DayCounter::Actual360,
            Compounding::Compounded,
            Frequency::Annual,
        );
        let ref_date = Date::new(2021, 1, 1);
        let ts = TenorSpreadRatioTermStructure::new(
            Arc::new(FlatForwardTermStructure::new(ref_date, 0.03, rate_def)),
            Arc::new(FlatForwardTermStructure::new(ref_date, 0.02, rate_def)),
        );
        let t1 = ref_date + Period::new(3, TimeUnit::Months);
        let t2 = ref_date + Period::new(9, TimeUnit::Months);
        let fwd_start = ref_date + Period::new(1, TimeUnit::Years);
        let fwd_end   = ref_date + Period::new(2, TimeUnit::Years);

        let fwd_single  = ts.advance_to_date(t2)?.forward_rate(fwd_start, fwd_end, Compounding::Compounded, Frequency::Annual, DayCounter::Actual360)?;
        let fwd_chained = ts.advance_to_date(t1)?.advance_to_date(t2)?.forward_rate(fwd_start, fwd_end, Compounding::Compounded, Frequency::Annual, DayCounter::Actual360)?;
        assert!((fwd_single - fwd_chained).abs() < 1e-12,
            "single={fwd_single} chained={fwd_chained}");
        Ok(())
    }

    #[test]
    fn test_external_advance_does_not_affect_spread() -> Result<()> {
        let rate_def = RateDefinition::new(
            DayCounter::Actual360,
            Compounding::Continuous,
            Frequency::Annual,
        );
        let base_curve: Arc<dyn YieldTermStructureTrait> = Arc::new(FlatForwardTermStructure::new(
            Date::new(2021, 1, 1),
            0.02,
            rate_def,
        ));
        let spread_curve: Arc<dyn YieldTermStructureTrait> = Arc::new(
            FlatForwardTermStructure::new(Date::new(2021, 1, 1), 0.03, rate_def),
        );
        let ts =
            TenorSpreadRatioTermStructure::new(Arc::clone(&spread_curve), Arc::clone(&base_curve));
        let eval_date = Date::new(2022, 1, 1);
        let df_before = ts.discount_factor(eval_date)?;
        let _a = base_curve.advance_to_date(Date::new(2021, 6, 1))?;
        let _b = spread_curve.advance_to_date(Date::new(2021, 6, 1))?;
        let df_after = ts.discount_factor(eval_date)?;
        assert_eq!(df_before, df_after);
        Ok(())
    }

    #[test]
    #[allow(deprecated)]
    fn test_deprecated_alias_still_works() {
        use super::TenorBasedSpreadRateTermStructure;
        let ts = TenorBasedSpreadRateTermStructure::new(
            Arc::new(FlatForwardTermStructure::new(
                Date::new(2020, 1, 1),
                0.03,
                RateDefinition::default(),
            )),
            Arc::new(FlatForwardTermStructure::new(
                Date::new(2020, 1, 1),
                0.02,
                RateDefinition::default(),
            )),
        );
        assert!(ts.reference_date() == Date::new(2020, 1, 1));
    }
}

use std::sync::Arc;

use crate::{
    rates::{
        enums::Compounding,
        interestrate::RateDefinition,
        traits::{HasReferenceDate, YieldProvider},
    },
    time::{date::Date, daycounter::DayCounter, enums::Frequency, period::Period},
    utils::errors::{AtlasError, Result},
};

use super::traits::{AdvanceTermStructureInTime, YieldTermStructureTrait};

/// # CompositeTermStructure
/// A yield term structure that combines two curves by **multiplying their discount factors**:
///
/// ```text
/// P_composite(t, T) = P_base(t, T) · P_spread(t, T)
/// ```
///
/// Both curves are evaluated at the **same absolute calendar dates** `(t, T)`.
/// When advancing in time, **both** underlying curves are advanced together.
///
/// ## Naming note
/// `spread_curve` does not have to be a small spread — it can be any full yield curve.
/// The name reflects the most common use case (applying a spread on top of a base),
/// but the math is symmetric: the composite DF is simply the product of both.
///
/// ## Rate equivalence
/// For continuously-compounded rates this is equivalent to adding zero rates:
/// `r_composite = r_base + r_spread`.
/// For other compounding conventions the relationship holds only in discount-factor space
/// (i.e. it is **not** a simple rate addition).
///
/// ## Typical use cases
/// - Parallel shift: `spread_curve` = flat forward with a constant shift value.
/// - Tenor-based shift: `spread_curve` = zero-rate curve with per-tenor shift values.
/// - Implicit spread recomposition: `spread_curve` = [`TenorBasedSpreadRateTermStructure`]
///   (ratio of two curves), then composed back onto a new base.
///
/// # Example
/// ```
/// use rustatlas::prelude::*;
/// use std::sync::Arc;
/// let ref_date = Date::new(2021, 1, 1);
///
/// let spread_curve = FlatForwardTermStructure::new(
///   ref_date,
///     0.01,
///     RateDefinition::default()
/// );
///
/// let base_curve = FlatForwardTermStructure::new(
///     ref_date,
///     0.02,
///     RateDefinition::default()
/// );
///
/// let spreaded_curve = CompositeTermStructure::new(Arc::new(spread_curve), Arc::new(base_curve));
/// assert_eq!(spreaded_curve.reference_date(), ref_date);
/// ```
#[derive(Clone)]
pub struct CompositeTermStructure {
    date_reference: Date, // reference_date
    spread_curve: Arc<dyn YieldTermStructureTrait>,
    base_curve: Arc<dyn YieldTermStructureTrait>,
}

impl CompositeTermStructure {
    pub fn new(
        spread_curve: Arc<dyn YieldTermStructureTrait>,
        base_curve: Arc<dyn YieldTermStructureTrait>,
    ) -> CompositeTermStructure {
        CompositeTermStructure {
            date_reference: base_curve.reference_date(),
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

impl HasReferenceDate for CompositeTermStructure {
    fn reference_date(&self) -> Date {
        self.date_reference
    }
}

impl YieldProvider for CompositeTermStructure {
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
        let spread_df = self.spread_curve.discount_factor(date)?;
        let base_df = self.base_curve.discount_factor(date)?;
        Ok(spread_df * base_df)
    }

    fn discount_factor_between_dates(&self, start_date: Date, end_date: Date) -> Result<f64> {
        let spread_df = self
            .spread_curve
            .discount_factor_between_dates(start_date, end_date)?;
        let base_df = self
            .base_curve
            .discount_factor_between_dates(start_date, end_date)?;
        Ok(spread_df * base_df)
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
        let rate_definition = RateDefinition::new(day_counter, comp, freq);
        let yf = day_counter.year_fraction(start_date, end_date);
        Ok(rate_definition.implied_rate(comp_factor, yf)?.rate())
    }
}

impl AdvanceTermStructureInTime for CompositeTermStructure {
    fn advance_to_date(&self, date: Date) -> Result<Arc<dyn YieldTermStructureTrait>> {
        if date < self.date_reference {
            return Err(AtlasError::InvalidValueErr(format!(
                "Date {:?} is before reference date {:?}",
                date, self.date_reference
            )));
        }
        let base = self.base_curve().advance_to_date(date)?;
        let spread = self.spread_curve().advance_to_date(date)?;
        Ok(Arc::new(CompositeTermStructure::new(spread, base)))
    }

    fn advance_to_period(&self, period: Period) -> Result<Arc<dyn YieldTermStructureTrait>> {
        if period.length() < 0 {
            return Err(AtlasError::InvalidValueErr(format!(
                "Period length must be non-negative, got {}",
                period.length()
            )));
        }
        let base = self.base_curve().advance_to_period(period)?;
        let spread = self.spread_curve().advance_to_period(period)?;
        Ok(Arc::new(CompositeTermStructure::new(spread, base)))
    }
}

impl YieldTermStructureTrait for CompositeTermStructure {
    fn pillar_dates(&self) -> Option<Vec<Date>> {
        self.base_curve.pillar_dates()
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
            traits::{HasReferenceDate, YieldProvider},
            yieldtermstructure::{
                compositetermstructure::CompositeTermStructure,
                flatforwardtermstructure::FlatForwardTermStructure,
                tenorspreadratetermstructure::TenorSpreadRateTermStructure,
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
        utils::{errors::Result, marketstoretransformation::TenorBasedValues},
    };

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
        let spreaded_curve = CompositeTermStructure::new(spread_curve, base_curve);
        assert!(spreaded_curve.reference_date() == Date::new(2020, 1, 1));
    }

    #[test]
    fn test_forward_rate() {
        let spread_curve = Arc::new(FlatForwardTermStructure::new(
            Date::new(2020, 1, 1),
            0.01,
            RateDefinition::new(
                DayCounter::Actual360,
                Compounding::Compounded,
                Frequency::Annual,
            ),
        ));
        let base_curve = Arc::new(FlatForwardTermStructure::new(
            Date::new(2020, 1, 1),
            0.02,
            RateDefinition::new(
                DayCounter::Actual360,
                Compounding::Compounded,
                Frequency::Annual,
            ),
        ));
        let spreaded_curve = CompositeTermStructure::new(spread_curve, base_curve);
        let fr = spreaded_curve.forward_rate(
            Date::new(2020, 1, 1),
            Date::new(2022, 1, 1),
            Compounding::Compounded,
            Frequency::Annual,
            DayCounter::Actual360,
        );
        assert!((fr.unwrap() - ((1.0 + 0.02) * (1.0 + 0.01) - 1.0)).abs() < 1e-10);
    }

    #[test]
    fn test_discount_factor() {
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

        let spreaded_curve = CompositeTermStructure::new(spread_curve, base_curve);
        let df = spreaded_curve
            .discount_factor(Date::new(2021, 1, 1))
            .unwrap();
        // P_composite = P_spread * P_base
        let expected = FlatForwardTermStructure::new(
            Date::new(2020, 1, 1),
            0.1,
            RateDefinition::new(
                DayCounter::Actual360,
                Compounding::Compounded,
                Frequency::Annual,
            ),
        )
        .discount_factor(Date::new(2021, 1, 1))
        .unwrap()
            * FlatForwardTermStructure::new(
                Date::new(2020, 1, 1),
                0.2,
                RateDefinition::new(
                    DayCounter::Actual360,
                    Compounding::Compounded,
                    Frequency::Annual,
                ),
            )
            .discount_factor(Date::new(2021, 1, 1))
            .unwrap();
        assert!((df - expected).abs() < 1e-12);
    }

    #[test]
    fn test_negative_rate() {
        let reference_date = Date::new(2020, 1, 1);
        let dates = vec![
            Date::new(2020, 1, 1),
            Date::new(2020, 4, 1),
            Date::new(2020, 7, 1),
            Date::new(2020, 10, 1),
            Date::new(2021, 1, 1),
        ];
        let rates = vec![0.0, 0.01, 0.02, 0.03, 0.04];
        let rate_definition = RateDefinition::new(
            DayCounter::Actual360,
            Compounding::Continuous,
            Frequency::Annual,
        );

        let zero_rate_curve = ZeroRateTermStructure::new(
            reference_date,
            dates.clone(),
            rates,
            rate_definition,
            Interpolator::Linear,
            true,
        )
        .unwrap();

        let spread_curve = Arc::new(FlatForwardTermStructure::new(
            reference_date,
            -0.01,
            rate_definition,
        ));

        let spreaded_curve =
            CompositeTermStructure::new(spread_curve, Arc::new(zero_rate_curve.clone()));

        let rate = spreaded_curve
            .forward_rate(
                Date::new(2020, 1, 1),
                Date::new(2021, 1, 1),
                Compounding::Continuous,
                Frequency::Annual,
                DayCounter::Actual360,
            )
            .unwrap();

        assert!((rate - 0.03).abs() < 0.0001);

        let rate = spreaded_curve
            .forward_rate(
                Date::new(2020, 1, 1),
                Date::new(2020, 7, 1),
                Compounding::Continuous,
                Frequency::Annual,
                DayCounter::Actual360,
            )
            .unwrap();

        assert!((rate - 0.01).abs() < 0.000001);

        let spread = vec![-0.001, -0.002, -0.003, -0.004, -0.005];
        let spread_curve = Arc::new(
            ZeroRateTermStructure::new(
                reference_date,
                dates,
                spread,
                rate_definition,
                Interpolator::Linear,
                true,
            )
            .unwrap(),
        );

        let spreaded_curve = CompositeTermStructure::new(spread_curve, Arc::new(zero_rate_curve));

        let rate = spreaded_curve
            .forward_rate(
                Date::new(2020, 1, 1),
                Date::new(2021, 1, 1),
                Compounding::Continuous,
                Frequency::Annual,
                DayCounter::Actual360,
            )
            .unwrap();

        assert!((rate - 0.035).abs() < 0.000001);
    }

    #[test]
    fn test_negative_rate_and_compound_rate() {
        let reference_date = Date::new(2020, 1, 1);
        let dates = vec![
            Date::new(2020, 1, 1),
            Date::new(2020, 4, 1),
            Date::new(2020, 7, 1),
            Date::new(2020, 10, 1),
            Date::new(2021, 1, 1),
        ];
        let rates = vec![0.0, 0.01, 0.02, 0.03, 0.04];
        let rate_definition = RateDefinition::new(
            DayCounter::Actual360,
            Compounding::Compounded,
            Frequency::Annual,
        );

        let zero_rate_curve = ZeroRateTermStructure::new(
            reference_date,
            dates.clone(),
            rates,
            rate_definition,
            Interpolator::Linear,
            true,
        )
        .unwrap();

        let spread_curve = Arc::new(FlatForwardTermStructure::new(
            reference_date,
            -0.01,
            rate_definition,
        ));

        let spreaded_curve =
            CompositeTermStructure::new(spread_curve, Arc::new(zero_rate_curve.clone()));

        let rate = spreaded_curve
            .forward_rate(
                Date::new(2020, 1, 1),
                Date::new(2021, 1, 1),
                Compounding::Compounded,
                Frequency::Annual,
                DayCounter::Actual360,
            )
            .unwrap();

        let yf = 366.0 / 360.0;
        let rate_tmp =
            ((1.0_f64 + 0.04_f64).powf(yf) * (1.0_f64 - 0.01_f64).powf(yf)).powf(1.0 / yf) - 1.0;
        assert!((rate - rate_tmp).abs() < 0.00001);
    }

    #[test]
    fn test_forward_rate_2() -> Result<()> {
        let date = Date::new(2024, 3, 21);
        let fwd_start = date + Period::new(1, TimeUnit::Years);
        let fwd_end = date + Period::new(2, TimeUnit::Years);

        let mut spread_term = Vec::new();
        spread_term.push(TenorBasedValues {
            tenor: Period::new(0, TimeUnit::Years),
            value: 0.001 as f64,
        });
        spread_term.push(TenorBasedValues {
            tenor: Period::new(1, TimeUnit::Years),
            value: 0.01 as f64,
        });
        spread_term.push(TenorBasedValues {
            tenor: Period::new(2, TimeUnit::Years),
            value: 0.02 as f64,
        });
        spread_term.push(TenorBasedValues {
            tenor: Period::new(3, TimeUnit::Years),
            value: 0.03 as f64,
        });
        spread_term.push(TenorBasedValues {
            tenor: Period::new(4, TimeUnit::Years),
            value: 0.04 as f64,
        });
        spread_term.push(TenorBasedValues {
            tenor: Period::new(5, TimeUnit::Years),
            value: 0.05 as f64,
        });

        let (tenors, spread_values): (Vec<_>, Vec<_>) = spread_term
            .iter()
            .map(|v| (v.tenor.clone(), v.value))
            .unzip();

        let spread_term_structure = TenorSpreadRateTermStructure::new(
            date,
            tenors,
            spread_values,
            RateDefinition::default(),
            Interpolator::Linear,
            true,
        )?;

        let rate_1 = spread_term_structure
            .forward_rate(
                fwd_start,
                fwd_end,
                Compounding::Simple,
                Frequency::Annual,
                DayCounter::Actual360,
            )
            .unwrap();

        assert!((rate_1 - 0.01).abs() < 0.000001);
        println!("Rate 1: {:?}", rate_1);

        let base_term_curve = FlatForwardTermStructure::new(date, 0.02, RateDefinition::default());

        let rate_2 = base_term_curve
            .forward_rate(
                fwd_start,
                fwd_end,
                Compounding::Simple,
                Frequency::Annual,
                DayCounter::Actual360,
            )
            .unwrap();
        assert!(
            (rate_2
                - (((1.0 + 0.02 * 730.0 / 360.0) / (1.0 + 0.02 * 365.0 / 360.0) - 1.0) * 360.0
                    / 365.0))
                .abs()
                < 0.000001
        );
        println!("Rate 2: {:?}", rate_2);

        let composite_term_structure = Arc::new(CompositeTermStructure::new(
            Arc::new(spread_term_structure),
            Arc::new(base_term_curve),
        ));

        let rate_3 = composite_term_structure
            .forward_rate(
                fwd_start,
                fwd_end,
                Compounding::Simple,
                Frequency::Annual,
                DayCounter::Actual360,
            )
            .unwrap();

        println!("Rate 3: {:?}", rate_3);
        assert!(
            (rate_3
                - ((1.0 + rate_1 * 365.0 / 360.0) * (1.0 + rate_2 * 365.0 / 360.0) - 1.0) * 360.0
                    / 365.0)
                < 0.000001
        );
        Ok(())
    }

    #[test]
    fn test_discount_factor_before_reference_fails() {
        let rate_def = RateDefinition::new(
            DayCounter::Actual360,
            Compounding::Compounded,
            Frequency::Annual,
        );
        let ts = CompositeTermStructure::new(
            Arc::new(FlatForwardTermStructure::new(
                Date::new(2020, 1, 1),
                0.01,
                rate_def,
            )),
            Arc::new(FlatForwardTermStructure::new(
                Date::new(2020, 1, 1),
                0.02,
                rate_def,
            )),
        );
        assert!(ts.discount_factor(Date::new(2019, 12, 31)).is_err());
    }

    #[test]
    fn test_discount_factor_at_reference_date_is_one() -> Result<()> {
        let rate_def = RateDefinition::new(
            DayCounter::Actual360,
            Compounding::Compounded,
            Frequency::Annual,
        );
        let ts = CompositeTermStructure::new(
            Arc::new(FlatForwardTermStructure::new(
                Date::new(2020, 1, 1),
                0.01,
                rate_def,
            )),
            Arc::new(FlatForwardTermStructure::new(
                Date::new(2020, 1, 1),
                0.02,
                rate_def,
            )),
        );
        assert!((ts.discount_factor(Date::new(2020, 1, 1))? - 1.0).abs() < 1e-12);
        Ok(())
    }

    #[test]
    fn test_advance_to_date_before_reference_fails() {
        let rate_def = RateDefinition::new(
            DayCounter::Actual360,
            Compounding::Compounded,
            Frequency::Annual,
        );
        let ts = CompositeTermStructure::new(
            Arc::new(FlatForwardTermStructure::new(
                Date::new(2020, 1, 1),
                0.01,
                rate_def,
            )),
            Arc::new(FlatForwardTermStructure::new(
                Date::new(2020, 1, 1),
                0.02,
                rate_def,
            )),
        );
        assert!(ts.advance_to_date(Date::new(2019, 1, 1)).is_err());
    }

    #[test]
    fn test_advance_negative_period_fails() {
        let rate_def = RateDefinition::new(
            DayCounter::Actual360,
            Compounding::Compounded,
            Frequency::Annual,
        );
        let ts = CompositeTermStructure::new(
            Arc::new(FlatForwardTermStructure::new(
                Date::new(2020, 1, 1),
                0.01,
                rate_def,
            )),
            Arc::new(FlatForwardTermStructure::new(
                Date::new(2020, 1, 1),
                0.02,
                rate_def,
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
        let ts = CompositeTermStructure::new(
            Arc::new(FlatForwardTermStructure::new(
                Date::new(2020, 1, 1),
                0.01,
                rate_def,
            )),
            Arc::new(FlatForwardTermStructure::new(
                Date::new(2020, 1, 1),
                0.02,
                rate_def,
            )),
        );
        let t1 = Date::new(2020, 6, 1);
        let t2 = Date::new(2021, 1, 1);
        let big_t = Date::new(2022, 1, 1);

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

    /// forward_rate(t1, t2) for two fixed future dates must be invariant to
    /// reference_date when both underlying curves are invariant.
    /// Composite inherits invariance from its components.
    #[test]
    fn test_forward_rate_invariant_after_advance() -> Result<()> {
        let rate_def = RateDefinition::new(
            DayCounter::Actual360,
            Compounding::Continuous,
            Frequency::Annual,
        );
        let ts = CompositeTermStructure::new(
            Arc::new(FlatForwardTermStructure::new(Date::new(2020, 1, 1), 0.01, rate_def)),
            Arc::new(FlatForwardTermStructure::new(Date::new(2020, 1, 1), 0.02, rate_def)),
        );
        let t_advance = Date::new(2020, 6, 1);
        let fwd_start = Date::new(2021, 1, 1);
        let fwd_end   = Date::new(2022, 1, 1);

        let fwd_original = ts.forward_rate(fwd_start, fwd_end, Compounding::Continuous, Frequency::Annual, DayCounter::Actual360)?;
        let fwd_advanced = ts.advance_to_date(t_advance)?.forward_rate(fwd_start, fwd_end, Compounding::Continuous, Frequency::Annual, DayCounter::Actual360)?;
        assert!((fwd_original - fwd_advanced).abs() < 1e-12,
            "original={fwd_original} advanced={fwd_advanced}");
        Ok(())
    }

    /// When the spread component is FlatSpreadTermStructure (Simple), the composite
    /// forward rate is invariant even with Simple compounding.
    #[test]
    fn test_forward_rate_invariant_with_flat_spread_simple() -> Result<()> {
        use crate::rates::yieldtermstructure::flatspreadtermstructure::FlatSpreadTermStructure;
        let ref_date = Date::new(2020, 1, 1);
        let cont_def = RateDefinition::new(DayCounter::Actual360, Compounding::Continuous, Frequency::Annual);
        let simple_def = RateDefinition::new(DayCounter::Actual360, Compounding::Simple, Frequency::Annual);
        let ts = CompositeTermStructure::new(
            Arc::new(FlatSpreadTermStructure::new(ref_date, 0.01, simple_def)),
            Arc::new(FlatForwardTermStructure::new(ref_date, 0.05, cont_def)),
        );
        let t_advance = Date::new(2020, 6, 1);
        let fwd_start = Date::new(2021, 1, 1);
        let fwd_end   = Date::new(2022, 1, 1);

        let fwd_original = ts.forward_rate(fwd_start, fwd_end, Compounding::Simple, Frequency::Annual, DayCounter::Actual360)?;
        let fwd_advanced = ts.advance_to_date(t_advance)?.forward_rate(fwd_start, fwd_end, Compounding::Simple, Frequency::Annual, DayCounter::Actual360)?;
        assert!((fwd_original - fwd_advanced).abs() < 1e-10,
            "original={fwd_original} advanced={fwd_advanced}");
        Ok(())
    }

    /// Advancing base_curve or spread_curve externally after construction must NOT
    /// affect CompositeTermStructure — it holds Arc to the original instances.
    #[test]
    fn test_external_advance_of_underlying_curves_does_not_affect_composite() -> Result<()> {
        let rate_def = RateDefinition::new(
            DayCounter::Actual360,
            Compounding::Continuous,
            Frequency::Annual,
        );
        let base_curve: Arc<dyn YieldTermStructureTrait> = Arc::new(FlatForwardTermStructure::new(
            Date::new(2020, 1, 1),
            0.02,
            rate_def,
        ));
        let spread_curve: Arc<dyn YieldTermStructureTrait> = Arc::new(
            FlatForwardTermStructure::new(Date::new(2020, 1, 1), 0.01, rate_def),
        );

        let ts = CompositeTermStructure::new(Arc::clone(&spread_curve), Arc::clone(&base_curve));

        let eval_date = Date::new(2021, 1, 1);
        let df_before = ts.discount_factor(eval_date)?;

        // advance both curves externally — creates new Arc instances, originals unchanged
        let _advanced_base = base_curve.advance_to_date(Date::new(2020, 6, 1))?;
        let _advanced_spread = spread_curve.advance_to_date(Date::new(2020, 6, 1))?;

        let df_after = ts.discount_factor(eval_date)?;

        assert_eq!(
            df_before, df_after,
            "composite must not be affected by external advances of underlying curves"
        );
        Ok(())
    }
}

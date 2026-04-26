use std::sync::Arc;

use crate::{
    math::interpolation::enums::Interpolator,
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

/// # TenorSpreadRateTermStructure
/// A yield term structure of zero rates defined in **tenor space**.
///
/// The discount factor for a given date is computed by interpolating a zero rate
/// at `tenor = date - reference_date` and converting it to a DF via the
/// provided `RateDefinition`:
///
/// ```text
/// P(t, T) = 1 / compound_factor(interpolated_rate, tenor)
/// ```
///
/// ## Key properties
/// - `discount_factor_between_dates(t1, t2)` evaluates at `tenor = t2 - t1`,
///   consistent with the tenor-invariant semantics of this structure.
/// - Advancing only shifts `reference_date`; the underlying grid is **not** advanced,
///   so the spread shape remains invariant over time.
///
/// ## Typical use case
/// Spread curves where the spread is expressed as a zero rate per tenor,
/// to be composed with a base curve via [`CompositeTermStructure`].
#[derive(Clone)]
pub struct TenorSpreadRateTermStructure {
    reference_date: Date,
    tenors: Arc<[Period]>,
    spreads: Arc<[f64]>,
    rate_definition: RateDefinition,
    year_fractions: Vec<f64>,
    interpolation: Interpolator,
    enable_extrapolation: bool,
}

impl TenorSpreadRateTermStructure {
    pub fn new(
        reference_date: Date,
        tenors: Vec<Period>,
        spreads: Vec<f64>,
        rate_definition: RateDefinition,
        interpolation: Interpolator,
        enable_extrapolation: bool,
    ) -> Result<TenorSpreadRateTermStructure> {
        let year_fractions = tenors
            .iter()
            .map(|x| {
                let date = reference_date + *x;
                rate_definition
                    .day_counter()
                    .year_fraction(reference_date, date)
            })
            .collect();

        Ok(TenorSpreadRateTermStructure {
            reference_date,
            tenors: tenors.into(),
            spreads: spreads.into(),
            rate_definition,
            year_fractions,
            interpolation,
            enable_extrapolation,
        })
    }

    pub fn tenors(&self) -> &[Period] {
        &self.tenors
    }

    pub fn spreads(&self) -> &[f64] {
        &self.spreads
    }
}

impl HasReferenceDate for TenorSpreadRateTermStructure {
    fn reference_date(&self) -> Date {
        self.reference_date
    }
}

impl YieldProvider for TenorSpreadRateTermStructure {
    fn discount_factor(&self, date: Date) -> Result<f64> {
        let year_fraction = self
            .rate_definition
            .day_counter()
            .year_fraction(self.reference_date(), date);

        let spread: f64 = self.interpolation.interpolate(
            year_fraction,
            &self.year_fractions,
            &self.spreads,
            self.enable_extrapolation,
        )?;
        let rate = InterestRate::from_rate_definition(spread, self.rate_definition);
        Ok(1.0 / rate.compound_factor(self.reference_date, date))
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
        let compound = 1.0 / self.discount_factor_between_dates(start_date, end_date)?;
        let rate_definition = RateDefinition::new(day_counter, comp, freq);
        let yf = day_counter.year_fraction(start_date, end_date);
        Ok(rate_definition.implied_rate(compound, yf)?.rate())
    }
}

impl AdvanceTermStructureInTime for TenorSpreadRateTermStructure {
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
            .map(|x| {
                let date = new_reference_date + *x;
                self.rate_definition
                    .day_counter()
                    .year_fraction(new_reference_date, date)
            })
            .collect();
        Ok(Arc::new(TenorSpreadRateTermStructure {
            reference_date: new_reference_date,
            tenors: Arc::clone(&self.tenors),
            spreads: Arc::clone(&self.spreads),
            rate_definition: self.rate_definition,
            year_fractions,
            interpolation: self.interpolation,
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

impl YieldTermStructureTrait for TenorSpreadRateTermStructure {
    fn pillar_dates(&self) -> Option<Vec<Date>> {
        Some(
            self.tenors
                .iter()
                .map(|t| self.reference_date + *t)
                .collect(),
        )
    }
}

/// Deprecated alias — use [`TenorSpreadRateTermStructure`] instead.
#[deprecated(
    since = "1.1.0",
    note = "Renamed to `TenorSpreadRateTermStructure`. This alias will be removed in a future version."
)]
pub type TenorBasedZeroRateTermStructure = TenorSpreadRateTermStructure;

#[cfg(test)]
mod tests {
    use crate::{
        math::interpolation::enums::Interpolator,
        rates::{
            enums::Compounding,
            interestrate::RateDefinition,
            traits::YieldProvider,
            yieldtermstructure::{
                tenorspreadratetermstructure::TenorSpreadRateTermStructure,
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

    #[test]
    fn test_zero_rate() -> Result<()> {
        let reference_date = Date::new(2021, 12, 1);
        let rate_definition = RateDefinition::default();
        let years = vec![1, 2, 3, 4, 5];
        let spreads = vec![0.01, 0.02, 0.03, 0.04, 0.05];
        let tenors = years
            .iter()
            .map(|x| Period::new(*x, TimeUnit::Years))
            .collect();
        let ts = TenorSpreadRateTermStructure::new(
            reference_date,
            tenors,
            spreads,
            rate_definition,
            Interpolator::Linear,
            true,
        )?;
        years.iter().for_each(|x| {
            let fwd = ts
                .forward_rate(
                    reference_date,
                    reference_date + Period::new(*x, TimeUnit::Years),
                    Compounding::Compounded,
                    Frequency::Annual,
                    DayCounter::Actual360,
                )
                .unwrap();
            assert!(fwd > 0.0 && fwd < 0.1);
        });
        Ok(())
    }

    #[test]
    fn test_advance() -> Result<()> {
        let reference_date = Date::new(2021, 12, 1);
        let rate_definition = RateDefinition::default();
        let tenors = vec![1, 2, 3, 4, 5]
            .iter()
            .map(|x| Period::new(x * 360, TimeUnit::Days))
            .collect();
        let spreads = vec![0.01, 0.02, 0.03, 0.04, 0.05];
        let ts = TenorSpreadRateTermStructure::new(
            reference_date,
            tenors,
            spreads,
            rate_definition,
            Interpolator::Linear,
            true,
        )?;
        let delta = Period::new(360, TimeUnit::Days);
        let df = ts.discount_factor(reference_date + delta)?;
        let rate = ts.forward_rate(
            reference_date,
            reference_date + delta,
            Compounding::Simple,
            Frequency::Annual,
            DayCounter::Actual360,
        )?;
        let advanced = ts.advance_to_period(Period::new(500, TimeUnit::Days))?;
        let new_ref = advanced.reference_date();
        let new_df = advanced.discount_factor(new_ref + delta)?;
        let new_rate = advanced.forward_rate(
            new_ref,
            new_ref + delta,
            Compounding::Simple,
            Frequency::Annual,
            DayCounter::Actual360,
        )?;
        assert!((rate - new_rate).abs() < 1e-6);
        assert!((df - new_df).abs() < 1e-6);
        Ok(())
    }

    #[test]
    fn test_forward_rate_tenor_invariant() -> Result<()> {
        let reference_date = Date::new(2021, 12, 1);
        let rate_definition = RateDefinition::default();
        let tenors = vec![1, 2, 3, 4, 5]
            .iter()
            .map(|x| Period::new(x * 360, TimeUnit::Days))
            .collect();
        let spreads = vec![0.01, 0.02, 0.03, 0.04, 0.05];
        let ts = TenorSpreadRateTermStructure::new(
            reference_date,
            tenors,
            spreads,
            rate_definition,
            Interpolator::Linear,
            true,
        )?;
        let delta = Period::new(360, TimeUnit::Days);
        let fwd1 = ts.forward_rate(
            reference_date,
            reference_date + delta,
            Compounding::Simple,
            Frequency::Annual,
            DayCounter::Actual360,
        )?;
        let t2 = reference_date + Period::new(150, TimeUnit::Days);
        let fwd2 = ts.forward_rate(
            t2,
            t2 + delta,
            Compounding::Simple,
            Frequency::Annual,
            DayCounter::Actual360,
        )?;
        assert!((fwd1 - fwd2).abs() < 1e-6);
        Ok(())
    }

    #[test]
    fn test_forward_rate_between_tenors() -> Result<()> {
        let date = Date::new(2021, 3, 21);
        let rate_definition = RateDefinition::default();
        let tenors = vec![
            Period::new(0, TimeUnit::Years),
            Period::new(1, TimeUnit::Years),
            Period::new(2, TimeUnit::Years),
            Period::new(3, TimeUnit::Years),
            Period::new(4, TimeUnit::Years),
            Period::new(5, TimeUnit::Years),
        ];
        let spreads = vec![0.001, 0.01, 0.02, 0.03, 0.04, 0.05];
        let ts = TenorSpreadRateTermStructure::new(
            date,
            tenors,
            spreads,
            rate_definition,
            Interpolator::Linear,
            true,
        )?;
        let fwd_start = date + Period::new(1, TimeUnit::Years);
        let fwd_end = date + Period::new(2, TimeUnit::Years);
        let rate = ts.forward_rate(
            fwd_start,
            fwd_end,
            Compounding::Simple,
            Frequency::Annual,
            DayCounter::Actual360,
        )?;
        assert!(rate > 0.0);
        Ok(())
    }

    /// forward_rate(t1, t2) uses discount_factor_between_dates which evaluates
    /// at tenor = t2-t1 days — invariant to reference_date regardless of compounding.
    #[test]
    fn test_forward_rate_invariant_after_advance() -> Result<()> {
        let ref_date = Date::new(2021, 12, 1);
        let rate_definition = RateDefinition::default();
        let tenors = vec![1, 2, 3, 4, 5].iter().map(|x| Period::new(*x, TimeUnit::Years)).collect();
        let spreads = vec![0.01, 0.02, 0.03, 0.04, 0.05];
        let ts = TenorSpreadRateTermStructure::new(ref_date, tenors, spreads, rate_definition, Interpolator::Linear, true)?;
        let t1 = ref_date + Period::new(6, TimeUnit::Months);
        let fwd_start = ref_date + Period::new(1, TimeUnit::Years);
        let fwd_end   = ref_date + Period::new(2, TimeUnit::Years);

        let fwd_original = ts.forward_rate(fwd_start, fwd_end, Compounding::Simple, Frequency::Annual, DayCounter::Actual360)?;
        let fwd_advanced = ts.advance_to_date(t1)?.forward_rate(fwd_start, fwd_end, Compounding::Simple, Frequency::Annual, DayCounter::Actual360)?;
        assert!((fwd_original - fwd_advanced).abs() < 1e-12,
            "original={fwd_original} advanced={fwd_advanced}");
        Ok(())
    }

    /// Double advance t0->t1->t2 equals single advance t0->t2.
    #[test]
    fn test_double_advance_forward_rate_invariant() -> Result<()> {
        let ref_date = Date::new(2021, 12, 1);
        let rate_definition = RateDefinition::default();
        let tenors = vec![1, 2, 3, 4, 5].iter().map(|x| Period::new(*x, TimeUnit::Years)).collect();
        let spreads = vec![0.01, 0.02, 0.03, 0.04, 0.05];
        let ts = TenorSpreadRateTermStructure::new(ref_date, tenors, spreads, rate_definition, Interpolator::Linear, true)?;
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
}

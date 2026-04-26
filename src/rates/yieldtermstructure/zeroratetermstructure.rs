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

/// # ZeroRateTermStructure
/// A yield term structure built from a grid of `(date, zero_rate)` pairs.
///
/// ## Construction
/// - `reference_date` is the anchor date; `year_fractions` are computed once at
///   construction time from `reference_date` using the provided `day_counter`.
/// - Dates are sorted automatically on construction.
/// - `dates` must not be empty and must have the same length as `rates`.
///
/// ## Discount factor
/// `discount_factor(T)` interpolates the zero rate at `yf(init_reference_date, T)`,
/// converts it to a DF via the compounding convention, then divides by `df_t0`:
///
/// ```text
/// P(reference_date, T) = P(init_reference_date, T) / P(init_reference_date, reference_date)
/// ```
///
/// This means the original grid is **never modified** on advance — only `df_t0` and
/// `reference_date` change, so chained advances do not accumulate interpolation error.
///
/// ## Advancing in time
/// `advance_to_period` / `advance_to_date` create a new structure that shares the same
/// pillar grid but carries updated `df_t0` and `reference_date`. Chained advances
/// `t0 → t1 → t2` produce the same result as a single `t0 → t2` advance.
///
/// # Example
/// ```
/// use rustatlas::prelude::*;
/// let ref_date = Date::new(2021, 1, 1);
/// let dates = vec![
///    Date::new(2021, 1, 1),
///    Date::new(2021, 4, 1),
///    Date::new(2021, 7, 1),
///    Date::new(2021, 10, 1),
///    Date::new(2022, 1, 1),
/// ];
/// let rates = vec![0.0, 0.01, 0.02, 0.03, 0.04];
/// let rate_definition = RateDefinition::default();
/// let interpolator = Interpolator::Linear;
/// let enable_extrapolation = true;
/// let zero_rate_curve = ZeroRateTermStructure::new(ref_date, dates, rates, rate_definition, interpolator, enable_extrapolation).unwrap();
/// assert_eq!(zero_rate_curve.reference_date(), ref_date);
/// assert_eq!(zero_rate_curve.rate_definition().day_counter(), DayCounter::Actual360);
/// ```
#[derive(Clone)]
pub struct ZeroRateTermStructure {
    reference_date: Date,
    init_reference_date: Date,
    dates: Arc<[Date]>,
    year_fractions: Arc<[f64]>,
    rates: Arc<[f64]>,
    rate_definition: RateDefinition,
    interpolator: Interpolator,
    enable_extrapolation: bool,
    df_t0: f64,
}

impl ZeroRateTermStructure {
    pub fn new(
        reference_date: Date,
        dates: Vec<Date>,
        rates: Vec<f64>,
        rate_definition: RateDefinition,
        interpolator: Interpolator,
        enable_extrapolation: bool,
    ) -> Result<ZeroRateTermStructure> {
        if dates.is_empty() {
            return Err(AtlasError::InvalidValueErr(
                "Dates must not be empty".to_string(),
            ));
        }
        if dates.len() != rates.len() {
            return Err(AtlasError::InvalidValueErr(
                "Dates and rates need to have the same size".to_string(),
            ));
        }

        // sort dates and rates together
        let mut zipped: Vec<(Date, f64)> = dates.into_iter().zip(rates).collect();
        zipped.sort_by_key(|(d, _)| *d);
        let (dates, rates): (Vec<Date>, Vec<f64>) = zipped.into_iter().unzip();

        let year_fractions: Vec<f64> = dates
            .iter()
            .map(|x| {
                rate_definition
                    .day_counter()
                    .year_fraction(reference_date, *x)
            })
            .collect();

        Ok(ZeroRateTermStructure {
            reference_date,
            init_reference_date: reference_date,
            dates: dates.into(),
            year_fractions: year_fractions.into(),
            rates: rates.into(),
            rate_definition,
            interpolator,
            enable_extrapolation,
            df_t0: 1.0,
        })
    }

    pub fn dates(&self) -> &[Date] {
        &self.dates
    }

    pub fn rates(&self) -> &[f64] {
        &self.rates
    }

    pub fn rate_definition(&self) -> RateDefinition {
        self.rate_definition
    }

    pub fn enable_extrapolation(&self) -> bool {
        self.enable_extrapolation
    }

    pub fn interpolator(&self) -> Interpolator {
        self.interpolator
    }

    fn df_t0(&self) -> f64 {
        self.df_t0
    }

    fn init_reference_date(&self) -> Date {
        self.init_reference_date
    }

    /// Computes P(init_reference_date, date) directly from the original grid,
    /// bypassing the df_t0 normalisation.
    fn raw_df_at(&self, date: Date) -> Result<f64> {
        let yf = self
            .rate_definition
            .day_counter()
            .year_fraction(self.init_reference_date, date);
        let rate = self.interpolator.interpolate(
            yf,
            &self.year_fractions,
            &self.rates,
            self.enable_extrapolation,
        )?;
        let ir = InterestRate::from_rate_definition(rate, self.rate_definition);
        Ok(1.0 / ir.compound_factor_from_yf(yf))
    }
}

impl HasReferenceDate for ZeroRateTermStructure {
    fn reference_date(&self) -> Date {
        self.reference_date
    }
}

impl YieldProvider for ZeroRateTermStructure {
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
        let rate = self.interpolator.interpolate(
            yf,
            &self.year_fractions,
            &self.rates,
            self.enable_extrapolation,
        )?;
        let ir = InterestRate::from_rate_definition(rate, self.rate_definition);
        Ok(1.0 / ir.compound_factor_from_yf(yf) / self.df_t0())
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
        let rate_definition = RateDefinition::new(day_counter, comp, freq);
        let yf = day_counter.year_fraction(start_date, end_date);
        Ok(rate_definition.implied_rate(comp_factor, yf)?.rate())
    }
}

/// # AdvanceTermStructureInTime for ZeroRateTermStructure
impl AdvanceTermStructureInTime for ZeroRateTermStructure {
    fn advance_to_period(&self, period: Period) -> Result<Arc<dyn YieldTermStructureTrait>> {
        if period.length() < 0 {
            return Err(AtlasError::InvalidValueErr(format!(
                "Period length must be non-negative, got {}",
                period.length()
            )));
        }
        let new_reference_date = self.reference_date + period;
        // Compute P(init_reference_date, new_reference_date) directly from the original grid.
        let new_df_t0 = self.raw_df_at(new_reference_date)?;
        Ok(Arc::new(ZeroRateTermStructure {
            reference_date: new_reference_date,
            init_reference_date: self.init_reference_date,
            dates: Arc::clone(&self.dates),
            year_fractions: Arc::clone(&self.year_fractions),
            rates: Arc::clone(&self.rates),
            rate_definition: self.rate_definition,
            interpolator: self.interpolator,
            enable_extrapolation: self.enable_extrapolation,
            df_t0: new_df_t0,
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

impl YieldTermStructureTrait for ZeroRateTermStructure {
    fn pillar_dates(&self) -> Option<Vec<Date>> {
        Some(self.dates.to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::daycounter::DayCounter;

    #[test]
    fn test_zero_rate_curve() {
        let reference_date = Date::new(2020, 1, 1);
        let dates = vec![
            Date::new(2020, 1, 1),
            Date::new(2020, 4, 1),
            Date::new(2020, 7, 1),
            Date::new(2020, 10, 1),
            Date::new(2021, 1, 1),
        ];
        let rates = vec![0.0, 0.01, 0.02, 0.03, 0.04];
        let rate_definition = RateDefinition::default();

        let zero_rate_curve = ZeroRateTermStructure::new(
            reference_date,
            dates,
            rates,
            rate_definition,
            Interpolator::Linear,
            true,
        )
        .unwrap();

        assert_eq!(zero_rate_curve.reference_date(), reference_date);
        assert_eq!(
            zero_rate_curve.dates(),
            &vec![
                Date::new(2020, 1, 1),
                Date::new(2020, 4, 1),
                Date::new(2020, 7, 1),
                Date::new(2020, 10, 1),
                Date::new(2021, 1, 1)
            ]
        );
        assert_eq!(zero_rate_curve.rates(), &vec![0.0, 0.01, 0.02, 0.03, 0.04]);
        assert_eq!(
            zero_rate_curve.rate_definition().day_counter(),
            DayCounter::Actual360
        );
    }

    #[test]
    fn test_zero_rate_curve_df_simple() {
        let reference_date = Date::new(2021, 1, 1);
        let dates = vec![
            Date::new(2021, 1, 1),
            Date::new(2021, 4, 1),
            Date::new(2021, 7, 1),
            Date::new(2021, 10, 1),
            Date::new(2022, 1, 1),
        ];
        let rates = vec![0.0, 0.01, 0.02, 0.03, 0.04];

        // actual/365
        let rate_definition = RateDefinition::new(
            DayCounter::Actual365,
            Compounding::Simple,
            Frequency::Annual,
        );

        let zero_rate_curve = ZeroRateTermStructure::new(
            reference_date,
            dates.clone(),
            rates.clone(),
            rate_definition,
            Interpolator::Linear,
            true,
        )
        .unwrap();

        assert_eq!(
            zero_rate_curve
                .discount_factor(Date::new(2022, 1, 1))
                .unwrap(),
            1.0 / (1.0 + 0.04 * 365.0 / 365.0)
        );

        // actual/365
        let rate_definition = RateDefinition::new(
            DayCounter::Actual360,
            Compounding::Simple,
            Frequency::Annual,
        );

        let zero_rate_curve = ZeroRateTermStructure::new(
            reference_date,
            dates.clone(),
            rates.clone(),
            rate_definition,
            Interpolator::Linear,
            true,
        )
        .unwrap();

        assert_eq!(
            zero_rate_curve
                .discount_factor(Date::new(2022, 1, 1))
                .unwrap(),
            1.0 / (1.0 + 0.04 * 365.0 / 360.0)
        );
    }

    #[test]
    fn test_zero_rate_curve_df_compounded() {
        let reference_date = Date::new(2021, 1, 1);
        let dates = vec![
            Date::new(2021, 1, 1),
            Date::new(2021, 4, 1),
            Date::new(2021, 7, 1),
            Date::new(2021, 10, 1),
            Date::new(2022, 1, 1),
        ];
        let rates = vec![0.0, 0.01, 0.02, 0.03, 0.04];

        // actual/365
        let rate_definition = RateDefinition::new(
            DayCounter::Actual365,
            Compounding::Compounded,
            Frequency::Annual,
        );

        let zero_rate_curve = ZeroRateTermStructure::new(
            reference_date,
            dates.clone(),
            rates.clone(),
            rate_definition,
            Interpolator::Linear,
            true,
        )
        .unwrap();

        assert_eq!(
            zero_rate_curve
                .discount_factor(Date::new(2022, 1, 1))
                .unwrap(),
            1.0 / (1.0 + 0.04_f64).powf(365.0 / 365.0)
        );

        // actual/365
        let rate_definition = RateDefinition::new(
            DayCounter::Actual360,
            Compounding::Compounded,
            Frequency::Annual,
        );

        let zero_rate_curve = ZeroRateTermStructure::new(
            reference_date,
            dates.clone(),
            rates.clone(),
            rate_definition,
            Interpolator::Linear,
            true,
        )
        .unwrap();

        assert_eq!(
            zero_rate_curve
                .discount_factor(Date::new(2022, 1, 1))
                .unwrap(),
            1.0 / (1.0 + 0.04_f64).powf(365.0 / 360.0)
        );
    }

    #[test]
    fn test_forward_rate() {
        let reference_date = Date::new(2020, 1, 1);
        let dates = vec![
            Date::new(2020, 1, 1),
            Date::new(2021, 1, 1),
            Date::new(2022, 1, 1),
            Date::new(2023, 1, 1),
            Date::new(2024, 1, 1),
        ];
        let rates = vec![0.0, 0.01, 0.02, 0.03, 0.04];
        let rate_definition = RateDefinition::default();

        let zero_rate_curve = ZeroRateTermStructure::new(
            reference_date,
            dates,
            rates,
            rate_definition,
            Interpolator::Linear,
            true,
        )
        .unwrap();

        let fr = zero_rate_curve.forward_rate(
            Date::new(2021, 1, 1),
            Date::new(2022, 1, 1),
            rate_definition.compounding(),
            rate_definition.frequency(),
            rate_definition.day_counter(),
        );

        assert!((fr.unwrap() - 0.02972519115024655).abs() < 1e-10);
    }

    #[test]
    fn test_zero_rate_advance() -> Result<()> {
        let reference_date = Date::new(2021, 1, 1);
        let dates = vec![
            Date::new(2021, 1, 1),
            Date::new(2022, 1, 1),
            Date::new(2023, 1, 1),
            Date::new(2024, 1, 1),
            Date::new(2025, 1, 1),
        ];
        let rates = vec![0.0, 0.01, 0.02, 0.03, 0.04];
        let rate_definition = RateDefinition::new(
            DayCounter::Actual365,
            Compounding::Compounded,
            Frequency::Annual,
        );

        let zero_rate_curve = ZeroRateTermStructure::new(
            reference_date,
            dates,
            rates,
            rate_definition,
            Interpolator::Linear,
            true,
        )
        .unwrap();

        let fr1 = zero_rate_curve.forward_rate(
            Date::new(2023, 1, 1),
            Date::new(2024, 1, 1),
            rate_definition.compounding(),
            rate_definition.frequency(),
            rate_definition.day_counter(),
        )?;

        let advance_zero_rate_curve = zero_rate_curve.advance_to_date(Date::new(2022, 1, 1))?;

        let fr2 = advance_zero_rate_curve.forward_rate(
            Date::new(2023, 1, 1),
            Date::new(2024, 1, 1),
            rate_definition.compounding(),
            rate_definition.frequency(),
            rate_definition.day_counter(),
        )?;

        assert!((fr1 - fr2).abs() < 0.000001);

        Ok(())
    }

    #[test]
    fn test_zero_rate_advance_2() -> Result<()> {
        let reference_date = Date::new(2021, 1, 1);
        let dates = vec![
            Date::new(2021, 1, 1),
            Date::new(2022, 1, 1),
            Date::new(2023, 1, 1),
            Date::new(2024, 1, 1),
            Date::new(2025, 1, 1),
        ];
        let rates = vec![0.0, 0.01, 0.02, 0.03, 0.04];
        let rate_definition = RateDefinition::new(
            DayCounter::Actual365,
            Compounding::Compounded,
            Frequency::Annual,
        );

        let zero_rate_curve = ZeroRateTermStructure::new(
            reference_date,
            dates,
            rates,
            rate_definition,
            Interpolator::Linear,
            true,
        )
        .unwrap();

        let fr1 = zero_rate_curve.forward_rate(
            Date::new(2023, 2, 1),
            Date::new(2024, 2, 1),
            rate_definition.compounding(),
            rate_definition.frequency(),
            rate_definition.day_counter(),
        )?;

        let advance_zero_rate_curve = zero_rate_curve.advance_to_date(Date::new(2022, 1, 1))?;

        let fr2 = advance_zero_rate_curve.forward_rate(
            Date::new(2023, 2, 1),
            Date::new(2024, 2, 1),
            rate_definition.compounding(),
            rate_definition.frequency(),
            rate_definition.day_counter(),
        )?;

        assert!((fr1 - fr2).abs() < 0.000001);

        Ok(())
    }

    #[test]
    fn test_empty_dates_fails() {
        let result = ZeroRateTermStructure::new(
            Date::new(2021, 1, 1),
            vec![],
            vec![],
            RateDefinition::default(),
            Interpolator::Linear,
            true,
        );
        assert!(result.is_err());
    }

    #[test]
    fn test_unsorted_dates_are_sorted() -> Result<()> {
        let reference_date = Date::new(2021, 1, 1);
        let dates = vec![
            Date::new(2022, 1, 1),
            Date::new(2021, 1, 1), // out of order
            Date::new(2023, 1, 1),
        ];
        let rates = vec![0.02, 0.0, 0.03];
        let ts = ZeroRateTermStructure::new(
            reference_date,
            dates,
            rates,
            RateDefinition::new(
                DayCounter::Actual365,
                Compounding::Compounded,
                Frequency::Annual,
            ),
            Interpolator::Linear,
            true,
        )?;
        assert_eq!(ts.dates()[0], Date::new(2021, 1, 1));
        assert_eq!(ts.rates()[0], 0.0);
        assert_eq!(ts.dates()[1], Date::new(2022, 1, 1));
        assert_eq!(ts.rates()[1], 0.02);
        Ok(())
    }

    #[test]
    fn test_advance_negative_period_fails() {
        let reference_date = Date::new(2021, 1, 1);
        let ts = ZeroRateTermStructure::new(
            reference_date,
            vec![Date::new(2021, 1, 1), Date::new(2022, 1, 1)],
            vec![0.0, 0.02],
            RateDefinition::default(),
            Interpolator::Linear,
            true,
        )
        .unwrap();
        assert!(ts
            .advance_to_period(Period::new(-1, TimeUnit::Days))
            .is_err());
    }

    #[test]
    fn test_double_advance_no_error_accumulation() -> Result<()> {
        let reference_date = Date::new(2021, 1, 1);
        let dates = vec![
            Date::new(2021, 1, 1),
            Date::new(2022, 1, 1),
            Date::new(2023, 1, 1),
            Date::new(2024, 1, 1),
            Date::new(2025, 1, 1),
        ];
        let rates = vec![0.0, 0.01, 0.02, 0.03, 0.04];
        let rate_definition = RateDefinition::new(
            DayCounter::Actual365,
            Compounding::Compounded,
            Frequency::Annual,
        );
        let ts = ZeroRateTermStructure::new(
            reference_date,
            dates,
            rates,
            rate_definition,
            Interpolator::Linear,
            true,
        )?;

        let t1 = Date::new(2021, 6, 1);
        let t2 = Date::new(2022, 6, 1);
        let big_t = Date::new(2024, 1, 1);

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
}

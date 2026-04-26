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

/// # DiscountTermStructure
/// A yield term structure built directly from a grid of `(date, discount_factor)` pairs.
///
/// ## Construction
/// - `new`: takes absolute `dates`; `dates[0]` is taken as the `reference_date` and its
///   discount factor **must** be `1.0`. Dates are sorted automatically.
/// - `new_from_tenors`: takes a `reference_date` + `Vec<Period>` and converts them to
///   absolute dates before deleging to `new`. Convenient when the grid is defined
///   in tenor space (e.g. 1M, 3M, 6M, 1Y, …).
///
/// ## Discount factor and forward rate
/// - `discount_factor(T)` interpolates `P(t0, T)` from the grid, then divides by `df_t0`
///   to obtain `P(reference_date, T)`. This allows advancing in time without rebuilding
///   the grid.
/// - `discount_factor_between_dates(t1, t2)` = `P(t1, t2)` = `P(ref, t2) / P(ref, t1)`.
/// - `forward_rate` is derived from `discount_factor_between_dates`.
///
/// ## Advancing in time (`AdvanceTermStructureInTime`)
/// Advancing **never mutates** the original grid. Instead it creates a new
/// `DiscountTermStructure` that shares the same pillar data but carries two extra fields:
/// - `init_reference_date` — the original `t0` of the grid (never changes across advances).
/// - `df_t0` — `P(init_reference_date, new_reference_date)`, computed directly from the
///   original grid so that **chained advances do not accumulate interpolation error**:
///   `t0 → t1 → t2` produces the same result as a single `t0 → t2` advance.
///
/// ## Example
/// ```
/// use rustatlas::prelude::*;
///
/// let dates = vec![
///     Date::new(2020, 1, 1),
///     Date::new(2020, 4, 1),
///     Date::new(2020, 7, 1),
///     Date::new(2020, 10, 1),
///     Date::new(2021, 1, 1),
/// ];
/// let discount_factors = vec![1.0, 0.99, 0.98, 0.97, 0.96];
/// let day_counter = DayCounter::Actual360;
///
/// let ts = DiscountTermStructure::new(
///     dates.clone(),
///     discount_factors.clone(),
///     day_counter,
///     Interpolator::Linear,
///     true,
/// ).unwrap();
///
/// assert_eq!(ts.dates().clone(), dates);
/// assert_eq!(ts.discount_factors().clone(), discount_factors);
/// ```

#[derive(Clone)]
pub struct DiscountTermStructure {
    reference_date: Date,
    dates: Arc<[Date]>,
    year_fractions: Arc<[f64]>,
    discount_factors: Arc<[f64]>,
    interpolator: Interpolator,
    day_counter: DayCounter,
    enable_extrapolation: bool,
    df_t0: f64,
    init_reference_date: Date,
}

impl DiscountTermStructure {
    pub fn new(
        dates: Vec<Date>,
        discount_factors: Vec<f64>,
        day_counter: DayCounter,
        interpolator: Interpolator,
        enable_extrapolation: bool,
    ) -> Result<DiscountTermStructure> {
        // check if year_fractions and discount_factors have the same size
        if dates.len() != discount_factors.len() {
            return Err(AtlasError::InvalidValueErr(
                "Dates and discount_factors need to have the same size".to_string(),
            ));
        }

        // order dates y discount_factors
        let mut zipped = dates
            .into_iter()
            .zip(discount_factors.into_iter())
            .collect::<Vec<_>>();
        zipped.sort_by(|a, b| a.0.cmp(&b.0));
        let (dates, discount_factors): (Vec<Date>, Vec<f64>) = zipped.into_iter().unzip();

        // discount_factors[0] needs to be 1.0
        if discount_factors[0] != 1.0 {
            return Err(AtlasError::InvalidValueErr(
                "First discount factor needs to be 1.0".to_string(),
            ));
        }
        let reference_date = dates[0];
        let year_fractions: Vec<f64> = dates
            .iter()
            .map(|x| day_counter.year_fraction(reference_date, *x))
            .collect();

        Ok(DiscountTermStructure {
            reference_date,
            dates: dates.into(),
            year_fractions: year_fractions.into(),
            discount_factors: discount_factors.into(),
            interpolator,
            day_counter,
            enable_extrapolation,
            df_t0: 1.0,
            init_reference_date: reference_date,
        })
    }

    pub fn new_from_tenors(
        reference_date: Date,
        tenors: Vec<Period>,
        discount_factors: Vec<f64>,
        day_counter: DayCounter,
        interpolator: Interpolator,
        enable_extrapolation: bool,
    ) -> Result<DiscountTermStructure> {
        let dates = tenors.iter().map(|t| reference_date + *t).collect();
        Self::new(
            dates,
            discount_factors,
            day_counter,
            interpolator,
            enable_extrapolation,
        )
    }

    pub fn dates(&self) -> &[Date] {
        &self.dates
    }

    pub fn discount_factors(&self) -> &[f64] {
        &self.discount_factors
    }

    pub fn day_counter(&self) -> DayCounter {
        return self.day_counter;
    }

    pub fn enable_extrapolation(&self) -> bool {
        return self.enable_extrapolation;
    }

    pub fn interpolator(&self) -> Interpolator {
        return self.interpolator;
    }

    fn df_t0(&self) -> f64 {
        self.df_t0
    }

    fn init_reference_date(&self) -> Date {
        self.init_reference_date
    }

    fn raw_df_at(&self, date: Date) -> Result<f64> {
        let yf = self
            .day_counter()
            .year_fraction(self.init_reference_date(), date);
        self.interpolator.interpolate(
            yf,
            &self.year_fractions,
            &self.discount_factors,
            self.enable_extrapolation,
        )
    }
}

impl HasReferenceDate for DiscountTermStructure {
    fn reference_date(&self) -> Date {
        return self.reference_date;
    }
}

impl YieldProvider for DiscountTermStructure {
    fn discount_factor(&self, date: Date) -> Result<f64> {
        if date < self.reference_date() {
            return Err(AtlasError::InvalidValueErr(format!(
                "Date {} needs to be greater than reference date {}",
                date,
                self.reference_date()
            )));
        }
        if date == self.reference_date() {
            return Ok(1.0);
        }

        let year_fraction = self
            .day_counter()
            .year_fraction(self.init_reference_date(), date);

        let df = self.interpolator.interpolate(
            year_fraction,
            &self.year_fractions,
            &self.discount_factors,
            self.enable_extrapolation,
        )?;

        let df_t0 = self.df_t0();

        Ok(df / df_t0)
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

/// # AdvanceTermStructureInTime for DiscountTermStructure
impl AdvanceTermStructureInTime for DiscountTermStructure {
    fn advance_to_period(&self, period: Period) -> Result<Arc<dyn YieldTermStructureTrait>> {
        if period.length() < 0 {
            return Err(AtlasError::InvalidValueErr(format!(
                "Period length must be non-negative, got {}",
                period.length()
            )));
        }
        let new_reference_date = self.reference_date() + period;
        let raw_df = self.raw_df_at(new_reference_date)?;
        Ok(Arc::new(DiscountTermStructure {
            reference_date: new_reference_date,
            dates: Arc::clone(&self.dates),
            year_fractions: Arc::clone(&self.year_fractions),
            discount_factors: Arc::clone(&self.discount_factors),
            interpolator: self.interpolator,
            day_counter: self.day_counter,
            enable_extrapolation: self.enable_extrapolation,
            df_t0: raw_df,
            init_reference_date: self.init_reference_date,
        }))
    }

    fn advance_to_date(&self, date: Date) -> Result<Arc<dyn YieldTermStructureTrait>> {
        let days = (date - self.reference_date()) as i32;
        if days < 0 {
            return Err(AtlasError::InvalidValueErr(
                "Date needs to be greater than reference date".to_string(),
            ));
        }
        let period = Period::new(days, TimeUnit::Days);
        return self.advance_to_period(period);
    }
}

impl YieldTermStructureTrait for DiscountTermStructure {
    fn pillar_dates(&self) -> Option<Vec<Date>> {
        Some(self.dates.to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_year_fractions() {
        let dates = vec![
            Date::new(2020, 1, 1),
            Date::new(2020, 4, 1),
            Date::new(2020, 7, 1),
            Date::new(2020, 10, 1),
            Date::new(2021, 1, 1),
        ];
        let discount_factors = vec![1.0, 0.99, 0.98, 0.97, 0.96];
        let day_counter = DayCounter::Actual360;

        let discount_term_structure = DiscountTermStructure::new(
            dates,
            discount_factors,
            day_counter,
            Interpolator::Linear,
            true,
        )
        .unwrap();

        assert_eq!(
            discount_term_structure.dates(),
            &vec![
                Date::new(2020, 1, 1),
                Date::new(2020, 4, 1),
                Date::new(2020, 7, 1),
                Date::new(2020, 10, 1),
                Date::new(2021, 1, 1)
            ]
        );
    }

    #[test]
    fn test_discount_factors() {
        let dates = vec![
            Date::new(2020, 1, 1),
            Date::new(2020, 4, 1),
            Date::new(2020, 7, 1),
            Date::new(2020, 10, 1),
            Date::new(2021, 1, 1),
        ];
        let discount_factors = vec![1.0, 0.99, 0.98, 0.97, 0.96];
        let day_counter = DayCounter::Actual360;

        let discount_term_structure = DiscountTermStructure::new(
            dates,
            discount_factors,
            day_counter,
            Interpolator::Linear,
            true,
        )
        .unwrap();

        assert_eq!(
            discount_term_structure.discount_factors(),
            &vec![1.0, 0.99, 0.98, 0.97, 0.96]
        );
    }

    #[test]
    fn test_reference_date() {
        let dates = vec![
            Date::new(2020, 1, 1),
            Date::new(2020, 4, 1),
            Date::new(2020, 7, 1),
            Date::new(2020, 10, 1),
            Date::new(2021, 1, 1),
        ];
        let discount_factors = vec![1.0, 0.99, 0.98, 0.97, 0.96];
        let day_counter = DayCounter::Actual360;

        let discount_term_structure = DiscountTermStructure::new(
            dates,
            discount_factors,
            day_counter,
            Interpolator::Linear,
            true,
        )
        .unwrap();

        assert_eq!(
            discount_term_structure.reference_date(),
            Date::new(2020, 1, 1)
        );
    }

    #[test]
    fn test_interpolation() {
        let dates = vec![
            Date::new(2020, 1, 1),
            Date::new(2020, 4, 1),
            Date::new(2020, 7, 1),
            Date::new(2020, 10, 1),
            Date::new(2021, 1, 1),
        ];
        let discount_factors = vec![1.0, 0.99, 0.98, 0.97, 0.96];
        let day_counter = DayCounter::Actual360;

        let discount_term_structure = DiscountTermStructure::new(
            dates,
            discount_factors,
            day_counter,
            Interpolator::Linear,
            true,
        )
        .unwrap();

        assert!(
            (discount_term_structure
                .discount_factor(Date::new(2020, 6, 1))
                .unwrap()
                - 0.9832967032967033)
                .abs()
                < 1e-8
        );
        //println!("discount_factor: {}", discount_term_structure.discount_factor(Date::new(2020, 6, 1)).unwrap());
    }

    #[test]
    fn test_forward_rate() {
        let dates = vec![
            Date::new(2020, 1, 1),
            Date::new(2020, 4, 1),
            Date::new(2020, 7, 1),
            Date::new(2020, 10, 1),
            Date::new(2021, 1, 1),
        ];
        let discount_factors = vec![1.0, 0.99, 0.98, 0.97, 0.96];
        let day_counter = DayCounter::Actual360;

        let discount_term_structure = DiscountTermStructure::new(
            dates,
            discount_factors,
            day_counter,
            Interpolator::Linear,
            true,
        )
        .unwrap();

        let comp = Compounding::Simple;
        let freq = Frequency::Annual;

        assert!(
            (discount_term_structure
                .forward_rate(
                    Date::new(2020, 1, 1),
                    Date::new(2020, 12, 31),
                    comp,
                    freq,
                    day_counter
                )
                .unwrap()
                - 0.04097957689796514)
                .abs()
                < 1e-8
        );
        println!(
            "forward_rate: {}",
            discount_term_structure
                .forward_rate(
                    Date::new(2020, 1, 1),
                    Date::new(2020, 12, 31),
                    comp,
                    freq,
                    day_counter
                )
                .unwrap()
        );
    }

    #[test]
    fn order_dates() {
        let dates = vec![
            Date::new(2020, 1, 1),
            Date::new(2020, 4, 1),
            Date::new(2020, 7, 1),
            Date::new(2020, 10, 1),
            Date::new(2021, 1, 1),
        ];
        let discount_factors = vec![0.99, 0.98, 0.97, 0.96, 1.0];
        let day_counter = DayCounter::Actual360;

        let discount_term_structure = DiscountTermStructure::new(
            dates,
            discount_factors,
            day_counter,
            Interpolator::Linear,
            true,
        );

        assert!(discount_term_structure.is_err());
    }

    #[test]
    fn test_new_from_tenors() -> Result<()> {
        let reference_date = Date::new(2020, 1, 1);
        let tenors = vec![
            Period::new(0, TimeUnit::Days),
            Period::new(90, TimeUnit::Days),
            Period::new(180, TimeUnit::Days),
            Period::new(270, TimeUnit::Days),
            Period::new(360, TimeUnit::Days),
        ];
        let discount_factors = vec![1.0, 0.99, 0.98, 0.97, 0.96];

        let ts = DiscountTermStructure::new_from_tenors(
            reference_date,
            tenors,
            discount_factors.clone(),
            DayCounter::Actual360,
            Interpolator::Linear,
            true,
        )?;

        assert_eq!(ts.reference_date(), reference_date);
        assert_eq!(ts.discount_factors(), &discount_factors);
        assert_eq!(ts.dates()[0], reference_date);
        Ok(())
    }

    #[test]
    fn test_advance_negative_period_fails() {
        let dates = vec![Date::new(2020, 1, 1), Date::new(2021, 1, 1)];
        let ts = DiscountTermStructure::new(
            dates,
            vec![1.0, 0.95],
            DayCounter::Actual360,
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
        let dates = vec![
            Date::new(2020, 1, 1),
            Date::new(2020, 4, 1),
            Date::new(2020, 7, 1),
            Date::new(2020, 10, 1),
            Date::new(2021, 1, 1),
        ];
        let discount_factors = vec![1.0, 0.97, 0.95, 0.90, 0.85];
        let day_counter = DayCounter::Actual360;
        let ts = DiscountTermStructure::new(
            dates,
            discount_factors,
            day_counter,
            Interpolator::LogLinear,
            true,
        )
        .unwrap();

        let t1 = Date::new(2020, 1, 1) + Period::new(30, TimeUnit::Days);
        let t2 = Date::new(2020, 1, 1) + Period::new(80, TimeUnit::Days);
        let eval = Date::new(2020, 9, 1);

        // single advance t0 -> t2
        let ts_t2_direct = ts.advance_to_date(t2)?;
        let df_direct = ts_t2_direct.discount_factor(eval)?;

        // double advance t0 -> t1 -> t2
        let ts_t1 = ts.advance_to_date(t1)?;
        let ts_t2_chained = ts_t1.advance_to_date(t2)?;
        let df_chained = ts_t2_chained.discount_factor(eval)?;

        assert!((df_direct - df_chained).abs() < 1e-12);
        Ok(())
    }

    /// forward_rate(t1, t2) for two fixed future dates must be invariant to
    /// reference_date. The df_t0 pattern ensures P(ref,t1) and P(ref,t2) both
    /// divide by the same P(init_ref, ref), so the ratio P(ref,t2)/P(ref,t1)
    /// is independent of ref.
    #[test]
    fn test_forward_rate_invariant_after_advance() -> Result<()> {
        let dates = vec![
            Date::new(2020, 1, 1),
            Date::new(2020, 4, 1),
            Date::new(2020, 7, 1),
            Date::new(2020, 10, 1),
            Date::new(2021, 1, 1),
        ];
        let discount_factors = vec![1.0, 0.97, 0.95, 0.90, 0.85];
        let ts = DiscountTermStructure::new(
            dates,
            discount_factors,
            DayCounter::Actual360,
            Interpolator::LogLinear,
            true,
        )?;
        let t_advance = Date::new(2020, 1, 1) + Period::new(30, TimeUnit::Days);
        let fwd_start = Date::new(2020, 4, 1);
        let fwd_end   = Date::new(2020, 10, 1);

        let fwd_original = ts.forward_rate(fwd_start, fwd_end, Compounding::Simple, Frequency::Annual, DayCounter::Actual360)?;
        let fwd_advanced = ts.advance_to_date(t_advance)?.forward_rate(fwd_start, fwd_end, Compounding::Simple, Frequency::Annual, DayCounter::Actual360)?;
        assert!((fwd_original - fwd_advanced).abs() < 1e-12,
            "original={fwd_original} advanced={fwd_advanced}");
        Ok(())
    }

    #[test]
    fn test_advance_to_period_with_loglinear_interpolator() -> Result<()> {
        let dates = vec![
            Date::new(2020, 1, 1),
            Date::new(2020, 4, 1),
            Date::new(2020, 7, 1),
            Date::new(2020, 10, 1),
            Date::new(2021, 1, 1),
        ];
        let discount_factors = vec![1.0, 0.97, 0.95, 0.90, 0.85];
        let day_counter = DayCounter::Actual360;

        let discount_term_structure = DiscountTermStructure::new(
            dates,
            discount_factors,
            day_counter,
            Interpolator::LogLinear,
            true,
        )
        .unwrap();

        println!(
            "reference date: {:?}",
            discount_term_structure.reference_date()
        );

        let eval_date = Date::new(2020, 6, 25);
        let new_reference_date = Date::new(2020, 1, 1) + Period::new(50, TimeUnit::Days);

        let df_at_eval_date = discount_term_structure.discount_factor(eval_date)?;
        let df_at_new_reference_date =
            discount_term_structure.discount_factor(new_reference_date)?;

        let new_discount_term_structure =
            discount_term_structure.advance_to_date(new_reference_date)?;
        let new_df_at_eval_date = new_discount_term_structure.discount_factor(eval_date)?;
        assert!(
            (df_at_eval_date / df_at_new_reference_date - new_df_at_eval_date).abs() < 0.000001
        );

        Ok(())
    }
}

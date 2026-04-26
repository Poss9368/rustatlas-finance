use crate::{
    math::randomnumbers::traits::GaussianRng,
    models::shortrate::process::traits::StochasticProcess,
    time::{date::Date, daycounter::DayCounter, period::Period},
    utils::errors::{AtlasError, Result},
};

use super::scenario::Scenario;

/// # SimulationResult
/// Bundles a `Scenario` (the simulated rate paths) together with the model
/// parameters that produced it.
///
/// `P` is the concrete parameters type (e.g. `VasicekParameters`), inferred
/// from the `StochasticProcess` used by `ScenarioGenerator`. The compiler
/// guarantees that `parameters` always matches the model that generated
/// `scenario` — no downcasting, no runtime checks.
///
/// ## Usage
/// ```ignore
/// let result: SimulationResult<VasicekParameters> =
///     generator.generate(&dates, 1000)?;
///
/// let rate   = result.scenario.rate(0, 5);
/// let b      = result.parameters.b;
/// let df     = result.parameters.discount_bond(0.0, 5.0, rate);
/// ```
#[derive(Debug, Clone)]
pub struct SimulationResult<P> {
    pub scenario: Scenario,
    pub parameters: P,
}

/// # ScenarioGenerator
/// Generates Monte Carlo short-rate paths for any `StochasticProcess` using
/// any `GaussianRng`.
///
/// Returns a `SimulationResult<P::Parameters>` that bundles the simulated
/// paths with the model parameters used to generate them.
///
/// Short rates are stored as continuously-compounded annual rates (the native
/// convention of SDEs). Year fractions are computed with Actual/365.
///
/// ## Usage — from explicit dates
/// ```ignore
/// let result = gen.generate(&dates, 1000)?;
/// ```
///
/// ## Usage — from periods
/// ```ignore
/// let result = gen.generate_from_periods(&[1Y, 2Y, 5Y, 10Y], 1000)?;
/// ```
pub struct ScenarioGenerator<P, R> {
    process: P,
    rng: R,
    reference_date: Date,
}

impl<P: StochasticProcess, R: GaussianRng> ScenarioGenerator<P, R> {
    pub fn new(process: P, rng: R, reference_date: Date) -> Self {
        Self {
            process,
            rng,
            reference_date,
        }
    }

    pub fn reference_date(&self) -> Date {
        self.reference_date
    }

    pub fn process(&self) -> &P {
        &self.process
    }

    /// Generates `n_paths` paths over an explicit calendar date grid.
    ///
    /// Validates that `dates[0] == reference_date` and that dates are
    /// strictly increasing.
    pub fn generate(
        &mut self,
        dates: &[Date],
        n_paths: usize,
    ) -> Result<SimulationResult<P::Parameters>> {
        if dates.len() < 2 {
            return Err(AtlasError::InvalidValueErr(
                "dates must have at least 2 entries".to_string(),
            ));
        }
        if dates[0] != self.reference_date {
            return Err(AtlasError::InvalidValueErr(format!(
                "dates[0] ({:?}) must equal reference_date ({:?})",
                dates[0], self.reference_date
            )));
        }
        for i in 1..dates.len() {
            if dates[i] <= dates[i - 1] {
                return Err(AtlasError::InvalidValueErr(format!(
                    "dates must be strictly increasing: dates[{}] ({:?}) <= dates[{}] ({:?})",
                    i,
                    dates[i],
                    i - 1,
                    dates[i - 1]
                )));
            }
        }
        let scenario = self.run(dates, n_paths)?;
        Ok(SimulationResult {
            scenario,
            parameters: self.process.parameters(),
        })
    }

    /// Generates `n_paths` paths over a tenor grid relative to `reference_date`.
    ///
    /// `periods` are offsets from `reference_date`, must be strictly increasing,
    /// and must not include a zero period (it is prepended automatically).
    ///
    /// Example: `[1Y, 2Y, 5Y, 10Y]` → `[ref, ref+1Y, ref+2Y, ref+5Y, ref+10Y]`
    pub fn generate_from_periods(
        &mut self,
        periods: &[Period],
        n_paths: usize,
    ) -> Result<SimulationResult<P::Parameters>> {
        if periods.is_empty() {
            return Err(AtlasError::InvalidValueErr(
                "periods must have at least 1 entry".to_string(),
            ));
        }
        let mut dates = Vec::with_capacity(periods.len() + 1);
        dates.push(self.reference_date);
        for p in periods {
            dates.push(self.reference_date + *p);
        }
        for i in 1..dates.len() {
            if dates[i] <= dates[i - 1] {
                return Err(AtlasError::InvalidValueErr(format!(
                    "periods must produce strictly increasing dates: got {:?} after {:?}",
                    dates[i],
                    dates[i - 1]
                )));
            }
        }
        let scenario = self.run(&dates, n_paths)?;
        Ok(SimulationResult {
            scenario,
            parameters: self.process.parameters(),
        })
    }

    fn run(&mut self, dates: &[Date], n_paths: usize) -> Result<Scenario> {
        if n_paths == 0 {
            return Err(AtlasError::InvalidValueErr(
                "n_paths must be greater than 0".to_string(),
            ));
        }

        // Year fractions use Actual/365 — the natural day counter for continuous-time SDEs.
        let dc = DayCounter::Actual365;
        let t0 = dates[0];
        let times: Vec<f64> = dates.iter().map(|&d| dc.year_fraction(t0, d)).collect();
        let n_steps = times.len() - 1;
        let x0 = self.process.initial_value();

        let paths = (0..n_paths)
            .map(|_| {
                let mut path = Vec::with_capacity(times.len());
                path.push(x0);
                let mut x = x0;
                for step in 0..n_steps {
                    let t = times[step];
                    let dt = times[step + 1] - t;
                    let dw = self.rng.next_gaussian();
                    x = self.process.evolve(x, t, dt, dw);
                    path.push(x);
                }
                path
            })
            .collect();

        Ok(Scenario::new(paths, dates.to_vec(), times))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        math::randomnumbers::pseudorandom::{GaussianAdapter, PseudoRandomRng},
        models::shortrate::{
            parameters::vasicekparameters::VasicekParameters,
            process::vasicekprocess::VasicekProcess,
        },
        time::enums::TimeUnit,
    };

    fn ref_date() -> Date {
        Date::new(2024, 1, 1)
    }

    fn make_generator(
        seed: u64,
    ) -> ScenarioGenerator<VasicekProcess, GaussianAdapter<PseudoRandomRng>> {
        let params = VasicekParameters::new(0.03, 0.1, 0.05, 0.01);
        ScenarioGenerator::new(
            VasicekProcess::new(params),
            GaussianAdapter::new(PseudoRandomRng::with_seed(seed)),
            ref_date(),
        )
    }

    fn annual_dates(years: usize) -> Vec<Date> {
        (0..=years)
            .map(|y| ref_date() + Period::new(y as i32, TimeUnit::Years))
            .collect()
    }

    fn annual_periods(years: usize) -> Vec<Period> {
        (1..=years)
            .map(|y| Period::new(y as i32, TimeUnit::Years))
            .collect()
    }

    #[test]
    fn test_generate_shape() -> Result<()> {
        let result = make_generator(42).generate(&annual_dates(10), 500)?;
        assert_eq!(result.scenario.n_paths(), 500);
        assert_eq!(result.scenario.n_steps(), 10);
        for i in 0..500 {
            assert_eq!(result.scenario.path(i).len(), 11);
        }
        Ok(())
    }

    #[test]
    fn test_generate_reference_date_stored() -> Result<()> {
        let result = make_generator(1).generate(&annual_dates(3), 5)?;
        assert_eq!(result.scenario.date(0), ref_date());
        assert!((result.scenario.time(0)).abs() < 1e-12);
        Ok(())
    }

    #[test]
    fn test_result_contains_correct_parameters() -> Result<()> {
        let result = make_generator(1).generate(&annual_dates(5), 10)?;
        assert!((result.parameters.r0 - 0.03).abs() < 1e-12);
        assert!((result.parameters.a - 0.1).abs() < 1e-12);
        assert!((result.parameters.b - 0.05).abs() < 1e-12);
        assert!((result.parameters.sigma - 0.01).abs() < 1e-12);
        Ok(())
    }

    #[test]
    fn test_parameters_can_compute_discount_bond() -> Result<()> {
        let result = make_generator(1).generate(&annual_dates(5), 10)?;
        // Use stored parameters to compute an analytical DF
        let r0 = result.scenario.rate(0, 0);
        let df = result.parameters.discount_bond(0.0, 5.0, r0);
        assert!(df > 0.0 && df < 1.0);
        Ok(())
    }

    #[test]
    fn test_generate_error_wrong_first_date() {
        let mut dates = annual_dates(3);
        dates[0] = Date::new(2023, 1, 1);
        assert!(make_generator(0).generate(&dates, 10).is_err());
    }

    #[test]
    fn test_generate_error_non_increasing_dates() {
        let dates = vec![
            ref_date(),
            ref_date() + Period::new(2, TimeUnit::Years),
            ref_date() + Period::new(1, TimeUnit::Years),
        ];
        assert!(make_generator(0).generate(&dates, 10).is_err());
    }

    #[test]
    fn test_generate_error_single_date() {
        assert!(make_generator(0).generate(&[ref_date()], 10).is_err());
    }

    #[test]
    fn test_generate_from_periods_shape() -> Result<()> {
        let result = make_generator(42).generate_from_periods(&annual_periods(10), 500)?;
        assert_eq!(result.scenario.n_paths(), 500);
        assert_eq!(result.scenario.n_steps(), 10);
        Ok(())
    }

    #[test]
    fn test_generate_from_periods_first_date_is_ref() -> Result<()> {
        let result = make_generator(1).generate_from_periods(&annual_periods(5), 10)?;
        assert_eq!(result.scenario.date(0), ref_date());
        Ok(())
    }

    #[test]
    fn test_generate_from_periods_dates_match_manual() -> Result<()> {
        let r_dates = make_generator(7).generate(&annual_dates(5), 50)?;
        let r_periods = make_generator(7).generate_from_periods(&annual_periods(5), 50)?;
        for j in 0..=5 {
            assert_eq!(r_dates.scenario.date(j), r_periods.scenario.date(j));
        }
        for i in 0..50 {
            for j in 0..=5 {
                assert_eq!(r_dates.scenario.rate(i, j), r_periods.scenario.rate(i, j));
            }
        }
        Ok(())
    }

    #[test]
    fn test_generate_from_periods_error_empty() {
        assert!(make_generator(0).generate_from_periods(&[], 10).is_err());
    }

    #[test]
    fn test_generate_from_periods_error_zero_paths() {
        assert!(make_generator(0)
            .generate_from_periods(&annual_periods(5), 0)
            .is_err());
    }

    #[test]
    fn test_initial_value_is_r0() -> Result<()> {
        let result = make_generator(1).generate(&annual_dates(5), 100)?;
        for i in 0..100 {
            assert!((result.scenario.rate(i, 0) - 0.03).abs() < 1e-12);
        }
        Ok(())
    }

    #[test]
    fn test_mean_converges_to_long_term_mean() -> Result<()> {
        let result = make_generator(7).generate_from_periods(&annual_periods(30), 10_000)?;
        let last = result.scenario.n_steps();
        let mean: f64 = result.scenario.cross_section(last).iter().sum::<f64>() / 10_000.0;
        assert!((mean - 0.05).abs() < 0.005, "mean={}", mean);
        Ok(())
    }

    #[test]
    fn test_reproducibility() -> Result<()> {
        let r1 = make_generator(99).generate(&annual_dates(5), 50)?;
        let r2 = make_generator(99).generate(&annual_dates(5), 50)?;
        for i in 0..50 {
            for j in 0..=5 {
                assert_eq!(r1.scenario.rate(i, j), r2.scenario.rate(i, j));
            }
        }
        Ok(())
    }

    #[test]
    fn test_reference_date_accessor() {
        assert_eq!(make_generator(0).reference_date(), ref_date());
    }
}

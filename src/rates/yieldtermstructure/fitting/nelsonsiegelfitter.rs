use nalgebra::{DMatrix, DVector};

use crate::{
    math::solver::{
        gaussnewton::GaussNewton,
        traits::{Jacobian, Residual},
    },
    rates::{
        interestrate::RateDefinition,
        yieldtermstructure::nelsonsiegeltermstructure::NelsonSiegelTermStructure,
    },
    time::date::Date,
    utils::errors::{AtlasError, Result},
};

/// # NelsonSiegelFitter
/// Calibrates Nelson-Siegel parameters (beta0, beta1, beta2, tau) to observed zero rates
/// using the Gauss-Newton least-squares solver.
///
/// ## Input
/// * `reference_date` - Reference date for the resulting term structure.
/// * `year_fractions` - Year fractions corresponding to each observed rate.
/// * `observed_rates` - Observed zero rates to fit against.
/// * `rate_definition` - Rate definition for the resulting term structure.
///
/// ## Usage
/// ```ignore
/// let fitter = NelsonSiegelFitter::new(ref_date, yfs, rates, rate_def);
/// let ns = fitter.fit()?;
/// ```
pub struct NelsonSiegelFitter {
    reference_date: Date,
    year_fractions: Vec<f64>,
    observed_rates: Vec<f64>,
    rate_definition: RateDefinition,
    initial_guess: DVector<f64>,
    max_iterations: usize,
    tolerance: f64,
}

impl NelsonSiegelFitter {
    pub fn new(
        reference_date: Date,
        year_fractions: Vec<f64>,
        observed_rates: Vec<f64>,
        rate_definition: RateDefinition,
    ) -> Result<Self> {
        if year_fractions.len() != observed_rates.len() {
            return Err(AtlasError::InvalidValueErr(
                "year_fractions and observed_rates must have the same length".to_string(),
            ));
        }
        if year_fractions.len() < 4 {
            return Err(AtlasError::InvalidValueErr(
                "At least 4 data points are required to fit Nelson-Siegel (4 parameters)"
                    .to_string(),
            ));
        }
        // Default initial guess: beta0=long rate, beta1=short-long spread, beta2=small curvature, tau=1
        let long_rate = *observed_rates.last().unwrap_or(&0.05);
        let short_rate = *observed_rates.first().unwrap_or(&0.03);
        let initial_guess =
            DVector::from_vec(vec![long_rate, short_rate - long_rate, 0.01, 1.0]);

        Ok(Self {
            reference_date,
            year_fractions,
            observed_rates,
            rate_definition,
            initial_guess,
            max_iterations: 200,
            tolerance: 1e-10,
        })
    }

    pub fn with_initial_guess(mut self, beta0: f64, beta1: f64, beta2: f64, tau: f64) -> Self {
        self.initial_guess = DVector::from_vec(vec![beta0, beta1, beta2, tau]);
        self
    }

    pub fn with_max_iterations(mut self, max_iterations: usize) -> Self {
        self.max_iterations = max_iterations;
        self
    }

    pub fn with_tolerance(mut self, tolerance: f64) -> Self {
        self.tolerance = tolerance;
        self
    }

    /// Runs the Gauss-Newton solver and returns a calibrated NelsonSiegelTermStructure.
    pub fn fit(&self) -> Result<NelsonSiegelTermStructure> {
        let problem = NelsonSiegelProblem {
            year_fractions: &self.year_fractions,
            observed_rates: &self.observed_rates,
        };

        let solver = GaussNewton::new(problem, self.initial_guess.clone())
            .with_max_iterations(self.max_iterations)
            .with_tolerance(self.tolerance);

        let result = solver.solve()?;
        let x = &result.solution;

        NelsonSiegelTermStructure::new(
            self.reference_date,
            x[0],
            x[1],
            x[2],
            x[3].abs(), // tau must be positive
            self.rate_definition,
        )
    }
}

/// Internal problem definition for Gauss-Newton.
/// Residual: r_model(t_i; params) - r_observed(t_i)
struct NelsonSiegelProblem<'a> {
    year_fractions: &'a [f64],
    observed_rates: &'a [f64],
}

impl<'a> NelsonSiegelProblem<'a> {
    /// Nelson-Siegel zero rate for given parameters and year fraction.
    fn model_rate(t: f64, beta0: f64, beta1: f64, beta2: f64, tau: f64) -> f64 {
        if t <= 0.0 {
            return beta0 + beta1;
        }
        let tau_abs = tau.abs().max(1e-12);
        let x = t / tau_abs;
        let exp_x = (-x).exp();
        let factor = (1.0 - exp_x) / x;
        beta0 + beta1 * factor + beta2 * (factor - exp_x)
    }
}

impl<'a> Residual for NelsonSiegelProblem<'a> {
    fn residual(&self, x: &DVector<f64>) -> Result<DVector<f64>> {
        let (beta0, beta1, beta2, tau) = (x[0], x[1], x[2], x[3]);
        let n = self.year_fractions.len();
        let mut r = DVector::zeros(n);
        for i in 0..n {
            let t = self.year_fractions[i];
            r[i] = Self::model_rate(t, beta0, beta1, beta2, tau) - self.observed_rates[i];
        }
        Ok(r)
    }
}

impl<'a> Jacobian for NelsonSiegelProblem<'a> {
    fn jacobian(&self, x: &DVector<f64>) -> Result<DMatrix<f64>> {
        let (_beta0, _beta1, beta2, tau) = (x[0], x[1], x[2], x[3]);
        let tau_abs = tau.abs().max(1e-12);
        let tau_sign = if tau >= 0.0 { 1.0 } else { -1.0 };
        let n = self.year_fractions.len();
        let mut j = DMatrix::zeros(n, 4);

        for i in 0..n {
            let t = self.year_fractions[i];
            if t <= 0.0 {
                // dr/dbeta0 = 1, dr/dbeta1 = 1, dr/dbeta2 = 0, dr/dtau = 0
                j[(i, 0)] = 1.0;
                j[(i, 1)] = 1.0;
                j[(i, 2)] = 0.0;
                j[(i, 3)] = 0.0;
            } else {
                let x_val = t / tau_abs;
                let exp_x = (-x_val).exp();
                let factor = (1.0 - exp_x) / x_val;

                // dr/dbeta0 = 1
                j[(i, 0)] = 1.0;
                // dr/dbeta1 = factor
                j[(i, 1)] = factor;
                // dr/dbeta2 = factor - exp_x
                j[(i, 2)] = factor - exp_x;
                // dr/dtau: chain rule through x = t/tau
                // d(factor)/dtau = (exp_x / tau) - (1 - exp_x) / (x * tau)
                //                = [x * exp_x - (1 - exp_x)] / (x * tau)
                //                = [x * exp_x - 1 + exp_x] / (x * tau)
                let dfactor_dtau =
                    (x_val * exp_x - 1.0 + exp_x) / (x_val * tau_abs) * tau_sign;
                // d(exp_x)/dtau = exp_x * x / tau * tau_sign = exp_x * t / tau^2 * tau_sign
                let dexp_dtau = exp_x * t / (tau_abs * tau_abs) * tau_sign;

                j[(i, 3)] = x[1] * dfactor_dtau + beta2 * (dfactor_dtau - dexp_dtau);
            }
        }
        Ok(j)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        rates::{enums::Compounding, interestrate::RateDefinition},
        time::{date::Date, daycounter::DayCounter, enums::Frequency},
    };

    #[test]
    fn test_fit_recovers_known_parameters() -> Result<()> {
        let ref_date = Date::new(2024, 1, 1);
        let rate_def = RateDefinition::new(
            DayCounter::Actual365,
            Compounding::Continuous,
            Frequency::Annual,
        );

        // Generate synthetic data from known NS parameters
        let true_beta0 = 0.06;
        let true_beta1 = -0.03;
        let true_beta2 = 0.02;
        let true_tau = 2.0;
        let ns_true =
            NelsonSiegelTermStructure::new(ref_date, true_beta0, true_beta1, true_beta2, true_tau, rate_def)?;

        let year_fractions: Vec<f64> = vec![0.25, 0.5, 1.0, 2.0, 3.0, 5.0, 7.0, 10.0, 15.0, 20.0, 30.0];
        let observed_rates: Vec<f64> = year_fractions.iter().map(|&t| ns_true.zero_rate(t)).collect();

        let fitter = NelsonSiegelFitter::new(ref_date, year_fractions, observed_rates, rate_def)?
            .with_initial_guess(0.05, -0.02, 0.01, 1.5);
        let ns_fitted = fitter.fit()?;

        assert!(
            (ns_fitted.beta0() - true_beta0).abs() < 1e-6,
            "beta0: expected={}, got={}",
            true_beta0,
            ns_fitted.beta0()
        );
        assert!(
            (ns_fitted.beta1() - true_beta1).abs() < 1e-6,
            "beta1: expected={}, got={}",
            true_beta1,
            ns_fitted.beta1()
        );
        assert!(
            (ns_fitted.beta2() - true_beta2).abs() < 1e-6,
            "beta2: expected={}, got={}",
            true_beta2,
            ns_fitted.beta2()
        );
        assert!(
            (ns_fitted.tau() - true_tau).abs() < 1e-4,
            "tau: expected={}, got={}",
            true_tau,
            ns_fitted.tau()
        );
        Ok(())
    }

    #[test]
    fn test_fit_with_custom_initial_guess() -> Result<()> {
        let ref_date = Date::new(2024, 1, 1);
        let rate_def = RateDefinition::new(
            DayCounter::Actual365,
            Compounding::Continuous,
            Frequency::Annual,
        );

        let ns_true = NelsonSiegelTermStructure::new(ref_date, 0.05, -0.02, 0.01, 1.5, rate_def)?;
        let year_fractions: Vec<f64> = vec![0.5, 1.0, 2.0, 3.0, 5.0, 10.0, 20.0];
        let observed_rates: Vec<f64> = year_fractions.iter().map(|&t| ns_true.zero_rate(t)).collect();

        let fitter = NelsonSiegelFitter::new(ref_date, year_fractions, observed_rates, rate_def)?
            .with_initial_guess(0.05, -0.02, 0.01, 1.8);
        let ns_fitted = fitter.fit()?;

        // Verify the fitted curve reproduces the observed rates
        assert!((ns_fitted.beta0() - 0.05).abs() < 1e-4);
        assert!((ns_fitted.beta1() - (-0.02)).abs() < 1e-4);
        assert!((ns_fitted.beta2() - 0.01).abs() < 1e-4);
        assert!((ns_fitted.tau() - 1.5).abs() < 1e-2);
        Ok(())
    }

    #[test]
    fn test_fit_insufficient_data_points() {
        let ref_date = Date::new(2024, 1, 1);
        let rate_def = RateDefinition::default();
        let result = NelsonSiegelFitter::new(
            ref_date,
            vec![1.0, 2.0, 3.0],
            vec![0.01, 0.02, 0.03],
            rate_def,
        );
        assert!(result.is_err());
    }

    #[test]
    fn test_fit_mismatched_lengths() {
        let ref_date = Date::new(2024, 1, 1);
        let rate_def = RateDefinition::default();
        let result = NelsonSiegelFitter::new(
            ref_date,
            vec![1.0, 2.0, 3.0, 4.0],
            vec![0.01, 0.02, 0.03],
            rate_def,
        );
        assert!(result.is_err());
    }

    #[test]
    fn test_fitted_curve_reproduces_observed_rates() -> Result<()> {
        let ref_date = Date::new(2024, 1, 1);
        let rate_def = RateDefinition::new(
            DayCounter::Actual365,
            Compounding::Continuous,
            Frequency::Annual,
        );

        let ns_true = NelsonSiegelTermStructure::new(ref_date, 0.07, -0.04, 0.015, 1.8, rate_def)?;
        let year_fractions: Vec<f64> = vec![0.25, 0.5, 1.0, 2.0, 3.0, 5.0, 7.0, 10.0, 20.0, 30.0];
        let observed_rates: Vec<f64> = year_fractions.iter().map(|&t| ns_true.zero_rate(t)).collect();

        let fitter = NelsonSiegelFitter::new(
            ref_date,
            year_fractions.clone(),
            observed_rates.clone(),
            rate_def,
        )?
        .with_initial_guess(0.06, -0.03, 0.01, 2.0);
        let ns_fitted = fitter.fit()?;

        for (i, &t) in year_fractions.iter().enumerate() {
            let fitted_rate = ns_fitted.zero_rate(t);
            assert!(
                (fitted_rate - observed_rates[i]).abs() < 1e-6,
                "At t={}: fitted={}, observed={}",
                t,
                fitted_rate,
                observed_rates[i]
            );
        }
        Ok(())
    }
}

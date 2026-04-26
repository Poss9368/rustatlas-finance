use nalgebra::{DMatrix, DVector};

use crate::{
    math::solver::{
        gaussnewton::GaussNewton,
        traits::{Jacobian, Residual},
    },
    rates::{
        interestrate::RateDefinition,
        yieldtermstructure::svenssontermstructure::SvenssonTermStructure,
    },
    time::date::Date,
    utils::errors::{AtlasError, Result},
};

/// # SvenssonFitter
/// Calibrates Svensson parameters (beta0, beta1, beta2, beta3, tau1, tau2) to observed zero rates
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
/// let fitter = SvenssonFitter::new(ref_date, yfs, rates, rate_def)?;
/// let sv = fitter.fit()?;
/// ```
pub struct SvenssonFitter {
    reference_date: Date,
    year_fractions: Vec<f64>,
    observed_rates: Vec<f64>,
    rate_definition: RateDefinition,
    initial_guess: DVector<f64>,
    max_iterations: usize,
    tolerance: f64,
}

impl SvenssonFitter {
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
        if year_fractions.len() < 6 {
            return Err(AtlasError::InvalidValueErr(
                "At least 6 data points are required to fit Svensson (6 parameters)".to_string(),
            ));
        }
        let long_rate = *observed_rates.last().unwrap_or(&0.05);
        let short_rate = *observed_rates.first().unwrap_or(&0.03);
        let initial_guess =
            DVector::from_vec(vec![long_rate, short_rate - long_rate, 0.0, 0.0, 1.0, 5.0]);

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

    pub fn with_initial_guess(
        mut self,
        beta0: f64,
        beta1: f64,
        beta2: f64,
        beta3: f64,
        tau1: f64,
        tau2: f64,
    ) -> Self {
        self.initial_guess = DVector::from_vec(vec![beta0, beta1, beta2, beta3, tau1, tau2]);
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

    /// Runs the Gauss-Newton solver and returns a calibrated SvenssonTermStructure.
    pub fn fit(&self) -> Result<SvenssonTermStructure> {
        let problem = SvenssonProblem {
            year_fractions: &self.year_fractions,
            observed_rates: &self.observed_rates,
        };

        let solver = GaussNewton::new(problem, self.initial_guess.clone())
            .with_max_iterations(self.max_iterations)
            .with_tolerance(self.tolerance);

        let result = solver.solve()?;
        let x = &result.solution;

        SvenssonTermStructure::new(
            self.reference_date,
            x[0],
            x[1],
            x[2],
            x[3],
            x[4].abs(), // tau1 must be positive
            x[5].abs(), // tau2 must be positive
            self.rate_definition,
        )
    }
}

/// Internal problem definition for Gauss-Newton.
struct SvenssonProblem<'a> {
    year_fractions: &'a [f64],
    observed_rates: &'a [f64],
}

impl<'a> SvenssonProblem<'a> {
    fn model_rate(
        t: f64,
        beta0: f64,
        beta1: f64,
        beta2: f64,
        beta3: f64,
        tau1: f64,
        tau2: f64,
    ) -> f64 {
        if t <= 0.0 {
            return beta0 + beta1;
        }
        let tau1_abs = tau1.abs().max(1e-12);
        let tau2_abs = tau2.abs().max(1e-12);

        let x1 = t / tau1_abs;
        let exp_x1 = (-x1).exp();
        let factor1 = (1.0 - exp_x1) / x1;

        let x2 = t / tau2_abs;
        let exp_x2 = (-x2).exp();
        let factor2 = (1.0 - exp_x2) / x2;

        beta0 + beta1 * factor1 + beta2 * (factor1 - exp_x1) + beta3 * (factor2 - exp_x2)
    }
}

impl<'a> Residual for SvenssonProblem<'a> {
    fn residual(&self, x: &DVector<f64>) -> Result<DVector<f64>> {
        let (beta0, beta1, beta2, beta3, tau1, tau2) = (x[0], x[1], x[2], x[3], x[4], x[5]);
        let n = self.year_fractions.len();
        let mut r = DVector::zeros(n);
        for i in 0..n {
            let t = self.year_fractions[i];
            r[i] = Self::model_rate(t, beta0, beta1, beta2, beta3, tau1, tau2)
                - self.observed_rates[i];
        }
        Ok(r)
    }
}

impl<'a> Jacobian for SvenssonProblem<'a> {
    fn jacobian(&self, x: &DVector<f64>) -> Result<DMatrix<f64>> {
        let (_beta0, beta1, beta2, beta3, tau1, tau2) = (x[0], x[1], x[2], x[3], x[4], x[5]);
        let tau1_abs = tau1.abs().max(1e-12);
        let tau1_sign = if tau1 >= 0.0 { 1.0 } else { -1.0 };
        let tau2_abs = tau2.abs().max(1e-12);
        let tau2_sign = if tau2 >= 0.0 { 1.0 } else { -1.0 };
        let n = self.year_fractions.len();
        let mut j = DMatrix::zeros(n, 6);

        for i in 0..n {
            let t = self.year_fractions[i];
            if t <= 0.0 {
                j[(i, 0)] = 1.0;
                j[(i, 1)] = 1.0;
                // beta2, beta3, tau1, tau2 derivatives are 0 at t=0
            } else {
                let x1 = t / tau1_abs;
                let exp_x1 = (-x1).exp();
                let factor1 = (1.0 - exp_x1) / x1;

                let x2 = t / tau2_abs;
                let exp_x2 = (-x2).exp();
                let factor2 = (1.0 - exp_x2) / x2;

                // dr/dbeta0
                j[(i, 0)] = 1.0;
                // dr/dbeta1
                j[(i, 1)] = factor1;
                // dr/dbeta2
                j[(i, 2)] = factor1 - exp_x1;
                // dr/dbeta3
                j[(i, 3)] = factor2 - exp_x2;

                // dr/dtau1: affects beta1*factor1 + beta2*(factor1 - exp_x1)
                let dfactor1_dtau1 =
                    (x1 * exp_x1 - 1.0 + exp_x1) / (x1 * tau1_abs) * tau1_sign;
                let dexp1_dtau1 = exp_x1 * t / (tau1_abs * tau1_abs) * tau1_sign;
                j[(i, 4)] = beta1 * dfactor1_dtau1 + beta2 * (dfactor1_dtau1 - dexp1_dtau1);

                // dr/dtau2: affects beta3*(factor2 - exp_x2)
                let dfactor2_dtau2 =
                    (x2 * exp_x2 - 1.0 + exp_x2) / (x2 * tau2_abs) * tau2_sign;
                let dexp2_dtau2 = exp_x2 * t / (tau2_abs * tau2_abs) * tau2_sign;
                j[(i, 5)] = beta3 * (dfactor2_dtau2 - dexp2_dtau2);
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

        let true_beta0 = 0.06;
        let true_beta1 = -0.03;
        let true_beta2 = 0.02;
        let true_beta3 = 0.01;
        let true_tau1 = 1.5;
        let true_tau2 = 5.0;
        let sv_true = SvenssonTermStructure::new(
            ref_date, true_beta0, true_beta1, true_beta2, true_beta3, true_tau1, true_tau2,
            rate_def,
        )?;

        let year_fractions: Vec<f64> =
            vec![0.25, 0.5, 1.0, 2.0, 3.0, 5.0, 7.0, 10.0, 15.0, 20.0, 30.0];
        let observed_rates: Vec<f64> =
            year_fractions.iter().map(|&t| sv_true.zero_rate(t)).collect();

        let fitter = SvenssonFitter::new(ref_date, year_fractions, observed_rates, rate_def)?
            .with_initial_guess(0.06, -0.03, 0.02, 0.01, 1.8, 4.5);
        let sv_fitted = fitter.fit()?;

        assert!(
            (sv_fitted.beta0() - true_beta0).abs() < 1e-3,
            "beta0: expected={}, got={}",
            true_beta0,
            sv_fitted.beta0()
        );
        assert!(
            (sv_fitted.beta1() - true_beta1).abs() < 1e-3,
            "beta1: expected={}, got={}",
            true_beta1,
            sv_fitted.beta1()
        );
        assert!(
            (sv_fitted.beta2() - true_beta2).abs() < 1e-3,
            "beta2: expected={}, got={}",
            true_beta2,
            sv_fitted.beta2()
        );
        assert!(
            (sv_fitted.beta3() - true_beta3).abs() < 1e-3,
            "beta3: expected={}, got={}",
            true_beta3,
            sv_fitted.beta3()
        );
        assert!(
            (sv_fitted.tau1() - true_tau1).abs() < 0.1,
            "tau1: expected={}, got={}",
            true_tau1,
            sv_fitted.tau1()
        );
        assert!(
            (sv_fitted.tau2() - true_tau2).abs() < 0.1,
            "tau2: expected={}, got={}",
            true_tau2,
            sv_fitted.tau2()
        );
        Ok(())
    }

    #[test]
    fn test_fit_insufficient_data_points() {
        let ref_date = Date::new(2024, 1, 1);
        let rate_def = RateDefinition::default();
        let result = SvenssonFitter::new(
            ref_date,
            vec![1.0, 2.0, 3.0, 4.0, 5.0],
            vec![0.01, 0.02, 0.03, 0.04, 0.05],
            rate_def,
        );
        assert!(result.is_err());
    }

    #[test]
    fn test_fit_mismatched_lengths() {
        let ref_date = Date::new(2024, 1, 1);
        let rate_def = RateDefinition::default();
        let result = SvenssonFitter::new(
            ref_date,
            vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0],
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

        let sv_true = SvenssonTermStructure::new(
            ref_date, 0.07, -0.04, 0.015, 0.008, 1.8, 4.5, rate_def,
        )?;
        let year_fractions: Vec<f64> =
            vec![0.25, 0.5, 1.0, 2.0, 3.0, 5.0, 7.0, 10.0, 15.0, 20.0, 30.0];
        let observed_rates: Vec<f64> =
            year_fractions.iter().map(|&t| sv_true.zero_rate(t)).collect();

        let fitter = SvenssonFitter::new(
            ref_date,
            year_fractions.clone(),
            observed_rates.clone(),
            rate_def,
        )?
        .with_initial_guess(0.06, -0.03, 0.01, 0.005, 2.0, 5.0);
        let sv_fitted = fitter.fit()?;

        for (i, &t) in year_fractions.iter().enumerate() {
            let fitted_rate = sv_fitted.zero_rate(t);
            assert!(
                (fitted_rate - observed_rates[i]).abs() < 1e-5,
                "At t={}: fitted={}, observed={}",
                t,
                fitted_rate,
                observed_rates[i]
            );
        }
        Ok(())
    }
}

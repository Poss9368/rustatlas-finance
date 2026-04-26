use crate::time::date::Date;

/// # Scenario
/// A matrix of simulated short-rate paths over a calendar date grid.
///
/// ## Layout
/// - `paths[i][j]` — short rate r(t_j) on path `i`, in continuously-compounded
///                   annual units (the native convention of the SDE).
/// - `dates[j]`    — calendar date of step `j`.
/// - `times[j]`    — year fraction of step `j` from `dates[0]`, computed using
///                   Actual/365 (the natural day counter for continuous-time SDEs).
///
/// ## Rate convention
/// Short rates are always stored as continuously-compounded annual rates.
/// Conversion to other compounding conventions (Simple, Compounded, etc.) is
/// the responsibility of the model layer that consumes the `Scenario`.
///
/// ## What Scenario does NOT store
/// Discount factors are not pre-computed here. A `ScenarioModel` receives a
/// `&Scenario` plus the model parameters and reconstructs DFs analytically on
/// demand. This keeps `Scenario` as a pure data container.
#[derive(Debug, Clone)]
pub struct Scenario {
    paths: Vec<Vec<f64>>,
    dates: Vec<Date>,
    times: Vec<f64>,
}

impl Scenario {
    pub(crate) fn new(
        paths: Vec<Vec<f64>>,
        dates: Vec<Date>,
        times: Vec<f64>,
    ) -> Self {
        Self { paths, dates, times }
    }

    /// Number of simulated paths.
    pub fn n_paths(&self) -> usize {
        self.paths.len()
    }

    /// Number of time steps (= `dates.len() - 1`).
    pub fn n_steps(&self) -> usize {
        self.dates.len().saturating_sub(1)
    }

    /// Calendar date at step `j`.
    pub fn date(&self, j: usize) -> Date {
        self.dates[j]
    }

    /// All dates in the simulation grid.
    pub fn dates(&self) -> &[Date] {
        &self.dates
    }

    /// Year fraction at step `j` from `dates[0]`.
    pub fn time(&self, j: usize) -> f64 {
        self.times[j]
    }

    /// Short rate r(t_j) on path `i`.
    pub fn rate(&self, i: usize, j: usize) -> f64 {
        self.paths[i][j]
    }

    /// Short-rate path `i` as a slice over all steps.
    pub fn path(&self, i: usize) -> &[f64] {
        &self.paths[i]
    }

    /// Step index for a given date. Returns `None` if not on the grid.
    pub fn step_for_date(&self, date: Date) -> Option<usize> {
        self.dates.iter().position(|&d| d == date)
    }

    /// Cross-sectional short rates at step `j` across all paths.
    pub fn cross_section(&self, j: usize) -> Vec<f64> {
        self.paths.iter().map(|p| p[j]).collect()
    }

    /// Iterator over `(date, short_rate)` for every step of path `i`.
    pub fn path_with_dates(&self, i: usize) -> impl Iterator<Item = (Date, f64)> + '_ {
        self.dates.iter().zip(self.paths[i].iter()).map(|(&d, &v)| (d, v))
    }

    /// Iterator over `(date, cross_section_rates)` for each step.
    pub fn iter_steps(&self) -> impl Iterator<Item = (Date, Vec<f64>)> + '_ {
        self.dates
            .iter()
            .enumerate()
            .map(|(j, &date)| (date, self.cross_section(j)))
    }
}

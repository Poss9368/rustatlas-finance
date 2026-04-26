use super::enums::Compounding;
use crate::{
    time::{date::Date, daycounter::DayCounter, enums::Frequency},
    utils::errors::Result,
};

/// Provides access to a reference date — the "as-of" date for market data.
///
/// All pricing and discounting is relative to this date.
/// Implementors must return `Err` from `discount_factor` for any date
/// strictly before `reference_date`.
pub trait HasReferenceDate {
    fn reference_date(&self) -> Date;
}

/// A source of discount factors and forward rates anchored to a reference date.
///
/// ## Contracts
/// - `discount_factor(reference_date) == 1.0`
/// - `discount_factor(T) ∈ (0, 1]` for `T >= reference_date`
/// - `discount_factor(T) → Err` for `T < reference_date`
/// - `discount_factor_between_dates(t, T) == discount_factor(T) / discount_factor(t)`
/// - `forward_rate` is consistent with the ratio of discount factors
pub trait YieldProvider: HasReferenceDate + Send + Sync {
    /// Zero-coupon discount factor P(reference_date, date).
    ///
    /// Returns `Err` if `date < reference_date`.
    fn discount_factor(&self, date: Date) -> Result<f64>;

    /// Forward discount factor P(start_date, end_date).
    ///
    /// Equivalent to `discount_factor(end_date) / discount_factor(start_date)`.
    fn discount_factor_between_dates(&self, start_date: Date, end_date: Date) -> Result<f64>;

    /// Forward rate between `start_date` and `end_date` in the requested convention.
    ///
    /// Derived from `discount_factor_between_dates` via `implied_rate`.
    fn forward_rate(
        &self,
        start_date: Date,
        end_date: Date,
        comp: Compounding,
        freq: Frequency,
        day_counter: DayCounter,
    ) -> Result<f64>;

    /// Compound factor 1 / P(reference_date, date).
    fn compound_factor(&self, date: Date) -> Result<f64> {
        Ok(1.0 / self.discount_factor(date)?)
    }

    /// Compound factor P(start_date, reference_date) / P(end_date, reference_date)
    /// = 1 / P(start_date, end_date).
    fn compound_factor_between_dates(&self, start_date: Date, end_date: Date) -> Result<f64> {
        Ok(self.discount_factor(start_date)? / self.discount_factor(end_date)?)
    }
}

use std::sync::Arc;

use crate::{
    rates::traits::{HasReferenceDate, YieldProvider},
    time::{date::Date, period::Period},
    utils::errors::Result,
};

/// Produces a new term structure rolled forward to a future reference date.
///
/// The returned curve answers discount factor and forward rate queries as if
/// `reference_date` were the new "as-of" date. All dates before the new
/// reference date are no longer valid inputs.
///
/// ## Contracts
/// - `advance_to_date(d)` returns `Err` if `d < self.reference_date()`.
/// - `advance_to_period(p)` with a negative period should return `Err`.
/// - The advanced curve must satisfy `discount_factor(new_reference_date) == 1.0`.
///
/// ## Advance strategies by model type
/// - **Parametric curves** (Nelson-Siegel, Svensson): preserve the original
///   curve shape by storing `P(t0, t1)` and computing
///   `P(t1, T) = P(t0, T) / P(t0, t1)`.
/// - **Interpolated curves** (Discount, ZeroRate): rebuild the pillar grid
///   from the new reference date, re-normalising discount factors.
/// - **Vasicek**: propagates `r0` to `E[r(t1)|r(t0)]` using the conditional mean.
/// - **Tenor-based curves**: only shift `reference_date`; the spread shape is
///   invariant by construction.
pub trait AdvanceTermStructureInTime {
    /// Returns a new term structure with `reference_date` advanced by `period`.
    fn advance_to_period(&self, period: Period) -> Result<Arc<dyn YieldTermStructureTrait>>;

    /// Returns a new term structure with `reference_date` set to `date`.
    ///
    /// Returns `Err` if `date < self.reference_date()`.
    fn advance_to_date(&self, date: Date) -> Result<Arc<dyn YieldTermStructureTrait>>;
}

/// A complete yield term structure: discount factors, forward rates, and
/// the ability to roll forward in time.
///
/// Combines `YieldProvider` (pricing), `HasReferenceDate` (anchoring),
/// `AdvanceTermStructureInTime` (time evolution), and `Send + Sync`
/// (thread safety for parallel pricing engines).
///
/// `pillar_dates` is optional — interpolated curves expose their grid points
/// for bootstrapping and diagnostics; parametric and flat curves return `None`.
pub trait YieldTermStructureTrait:
    YieldProvider + HasReferenceDate + AdvanceTermStructureInTime + Send + Sync
{
    /// Pillar dates of the term structure, if applicable.
    ///
    /// Returns `Some` for interpolated curves (e.g. `DiscountTermStructure`,
    /// `ZeroRateTermStructure`) and `None` for parametric or flat curves.
    fn pillar_dates(&self) -> Option<Vec<Date>> {
        None
    }
}

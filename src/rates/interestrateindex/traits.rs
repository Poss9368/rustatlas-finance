use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
};

use crate::{
    currencies::enums::Currency, math::interpolation::enums::Interpolator, rates::{
        traits::{HasReferenceDate, YieldProvider},
        yieldtermstructure::traits::YieldTermStructureTrait,
    }, time::{date::Date, period::Period}, utils::errors::Result
};

/// Provides read access to historical fixing observations.
pub trait FixingProvider {
    /// Returns the fixing value for `date`, or `Err` if not found.
    fn fixing(&self, date: Date) -> Result<f64>;
    /// Returns `true` if a fixing exists for `date`.
    fn has_fixing(&self, date: Date) -> bool;

    /// Returns all fixings as a `HashMap`.
    #[deprecated(note = "Access fixings via fixing() or has_fixing() instead")]
    fn fixings(&self) -> &HashMap<Date, f64>;

    /// Adds a fixing for `date`.
    #[deprecated(note = "Use builder methods to set fixings")]
    fn add_fixing(&mut self, date: Date, rate: f64);

    /// Replaces all fixings.
    #[deprecated(note = "Use builder methods to set fixings")]
    fn set_fixings(&mut self, fixings: HashMap<Date, f64>) -> Result<()>;

    /// Fills missing fixings between the first and last date using interpolation.
    #[deprecated(note = "Use FixingHistory::fill_gaps() instead")]
    fn fill_missing_fixings(&mut self, _interpolator: Interpolator) -> Result<()> {
        Ok(())
    }
}

/// # AdvanceInterestRateIndexInTime
/// 
/// Trait for advancing in time a given object. Returns a represation of the object
/// as it would be after the given period/time.
/// 
/// * advance_to_period - Advance to a given period.
/// * advance_to_date - Advance to a given date.
pub trait AdvanceInterestRateIndexInTime {
    fn advance_to_period(&self, period: Period) -> Result<Arc<RwLock<dyn InterestRateIndexTrait>>>;
    fn advance_to_date(&self, date: Date) -> Result<Arc<RwLock<dyn InterestRateIndexTrait>>>;
}
/// # HasTenor
/// 
/// Implement this trait for a struct that holds a tenor.
/// 
/// * tenor - Get the tenor.
/// 
pub trait HasTenor {
    fn tenor(&self) -> Period;
}

/// # HasTermStructure
/// Implement this trait for a struct that holds a term structure.
/// 
/// * term_structure - Get the term structure.
/// 
pub trait HasTermStructure {
    fn term_structure(&self) -> Result<Arc<dyn YieldTermStructureTrait>>;
}

/// # HasName
/// Implement this trait for a struct that holds a name.
/// 
/// * name - Get the name.
///
pub trait HasName {
    fn name(&self) -> Result<String>;
}

/// # RelinkableTermStructure
/// Allows to link a term structure to another.
/// 
/// * link_to - Link to another term structure.
pub trait RelinkableTermStructure {
    fn link_to(&mut self, term_structure: Arc<dyn YieldTermStructureTrait>);
    fn rename_to(&mut self, name: String);
}


/// # HasCurrency
/// Implement this trait for a struct that holds currency information.
/// 
/// * currency - Get the currency.
pub trait OverCurrency {
    fn currency(&self) -> Result<Option<Currency>>;
}
/// # InterestRateIndexTrait
/// Implement this trait for a struct that holds interest rate index information.
/// 
/// It trait is a combination of the following traits:
/// * FixingProvider
/// * YieldProvider
/// * HasReferenceDate
/// * AdvanceInterestRateIndexInTime
/// * HasTermStructure
/// * RelinkableTermStructure
/// * HasTenor
/// * HasName
/// * Send
/// * Sync
/// 
/// * clone_box - Clone the object as a boxed object.
/// 
pub trait InterestRateIndexTrait:
    FixingProvider
    + YieldProvider
    + HasReferenceDate
    + AdvanceInterestRateIndexInTime
    + HasTermStructure
    + RelinkableTermStructure
    + HasTenor
    + HasName
    + OverCurrency
    + Send
    + Sync
{
    fn clone_box(&self) -> Arc<RwLock<dyn InterestRateIndexTrait>>;
    fn name_long_detail(&self) -> Result<String> {
        let name = self.name()?;
        let currency = self.currency()?;

        let mut details = format!("{}", name);
        if let Some(ccy) = currency {
            details.push_str(&format!("  ({})", ccy));
        }
        Ok(details)
    }
}

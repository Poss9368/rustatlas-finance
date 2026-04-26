use crate::{currencies::enums::Currency, utils::errors::Result};

/// # HasCurrency
/// A trait for objects that have a currency.
///
/// * This trait is used to get the currency of an object.
/// * It can also be used to get the exchange rate between the currency of the object and another currency using a model.
pub trait HasCurrency {
    fn currency(&self) -> Result<Currency>;
}

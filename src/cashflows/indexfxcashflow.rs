use crate::{
    cashflows::{
        side::Side,
        simplecashflow::SimpleCashflow,
        traits::{
            Expires, HasDiscountCurveId, HasForecastCurveId, Payable, Registrable,
            RequiresFixingExchangeRate, Scalable,
        },
    },
    core::{
        meta::{DiscountFactorRequest, ExchangeRateRequest, ForwardRateRequest},
        traits::HasCurrency,
    },
    currencies::{enums::Currency, exchangerategeneration::ExchangeGenerationMethod},
    time::date::Date,
    utils::errors::{AtlasError, Result},
};
use serde::{Deserialize, Serialize};

/// # IndexFxCashflow
/// A cashflow whose payment amount is determined by multiplying a `reference_notional`
/// (expressed in `reference_currency`) by a spot FX rate fixed at a specific date.
///
/// ## Lifecycle
/// 1. Construct with `new`, specifying the reference notional, currencies, payment date and side.
/// 2. Set the FX fixing method via `with_indexed_fixing_method` (builder) or
///    `set_indexed_fixing_method` (mutating). This tells the `FixingFxVisitor` how to
///    resolve the FX rate (e.g. a specific historical date).
/// 3. The `FixingFxVisitor` calls `set_fixing_fx(rate)` which stores the resolved rate
///    and computes `amount = reference_notional × fixing_fx`.
///
/// ## Two FX method fields
/// - `indexed_fx_method` — how the **notional FX rate** is determined (used by `fx_fixing_request`
///   and consumed by `FixingFxVisitor`).
/// - `cashflow.exchange_fixing_method` — how the **payment FX conversion** is determined
///   (used by `fx_fwd_request`, for when `payment_currency != currency`).
///   Set via `with_exchange_fixing_method` / `set_exchange_fixing_method`.
///
/// ## `reference_currency` vs `currency`
/// - `reference_currency` — the currency in which `reference_notional` is expressed.
/// - `currency` — the settlement currency of the cashflow (passed to the inner `SimpleCashflow`).
///
/// ## Error message note
/// `forecast_curve_id` always returns `Err` — `IndexFxCashflow` does not use a forecast curve.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct IndexFxCashflow {
    reference_notional: f64,
    reference_currency: Currency,
    fixing_fx: Option<f64>,
    /// How the notional FX rate is determined. Used by `fx_fixing_request`.
    indexed_fx_method: Option<ExchangeGenerationMethod>,
    cashflow: SimpleCashflow,
}

impl IndexFxCashflow {
    /// Constructs a new `IndexFxCashflow`.
    ///
    /// `amount` is `None` until `set_fixing_fx` is called by `FixingFxVisitor`.
    pub fn new(
        reference_notional: f64,
        reference_currency: Currency,
        currency: Currency,
        payment_date: Date,
        side: Side,
    ) -> IndexFxCashflow {
        IndexFxCashflow {
            reference_notional,
            reference_currency,
            fixing_fx: None,
            indexed_fx_method: None,
            cashflow: SimpleCashflow::new(payment_date, currency, side),
        }
    }

    /// The notional amount expressed in `reference_currency`.
    pub fn reference_notional(&self) -> f64 {
        self.reference_notional
    }

    /// The currency in which `reference_notional` is expressed.
    pub fn reference_currency(&self) -> Currency {
        self.reference_currency
    }

    /// The resolved FX rate, set by `FixingFxVisitor`. `None` until fixed.
    pub fn fixing_fx(&self) -> Option<f64> {
        self.fixing_fx
    }

    /// The method used to determine the notional FX rate (e.g. a single fixing date).
    pub fn indexed_fx_method(&self) -> Option<&ExchangeGenerationMethod> {
        self.indexed_fx_method.as_ref()
    }

    /// Returns a reference to the internal `SimpleCashflow`.
    pub fn cashflow(&self) -> &SimpleCashflow {
        &self.cashflow
    }

    /// Returns a mutable reference to the internal `SimpleCashflow`.
    /// Use with care — mutating the amount directly bypasses the FX fixing logic.
    pub fn cashflow_mut(&mut self) -> &mut SimpleCashflow {
        &mut self.cashflow
    }

    /// Sets the notional FX fixing method. Builder variant of `set_indexed_fixing_method`.
    pub fn with_indexed_fixing_method(
        mut self,
        method: ExchangeGenerationMethod,
    ) -> IndexFxCashflow {
        self.indexed_fx_method = Some(method);
        self
    }

    /// Mutates the notional FX fixing method in place. Builder variant: `with_indexed_fixing_method`.
    pub fn set_indexed_fixing_method(&mut self, method: ExchangeGenerationMethod) {
        self.indexed_fx_method = Some(method);
    }

    /// Sets the discount curve id. Builder variant of `set_discount_curve_id`.
    pub fn with_discount_curve_id(mut self, id: usize) -> IndexFxCashflow {
        self.cashflow.set_discount_curve_id(id);
        self
    }

    /// Mutates the discount curve id in place. Builder variant: `with_discount_curve_id`.
    pub fn set_discount_curve_id(&mut self, id: usize) {
        self.cashflow.set_discount_curve_id(id);
    }

    /// Sets the payment FX conversion method. Builder variant of `set_exchange_fixing_method`.
    /// Use when `payment_currency != currency` to specify how the payment FX rate is determined.
    pub fn with_exchange_fixing_method(
        mut self,
        method: ExchangeGenerationMethod,
    ) -> IndexFxCashflow {
        self.cashflow_mut().set_exchange_fixing_method(method);
        self
    }

    /// Mutates the payment FX conversion method in place. Builder variant: `with_exchange_fixing_method`.
    pub fn set_exchange_fixing_method(&mut self, method: ExchangeGenerationMethod) {
        self.cashflow.set_exchange_fixing_method(method);
    }

    /// Stores the resolved FX rate and computes `amount = reference_notional × fixing_fx`.
    /// Called by `FixingFxVisitor` after resolving the rate from the market model.
    pub fn set_fixing_fx(&mut self, fixing_fx: f64) {
        self.fixing_fx = Some(fixing_fx);
        self.cashflow
            .set_amount(self.reference_notional * fixing_fx);
    }
}

impl RequiresFixingExchangeRate for IndexFxCashflow {
    /// Stores the resolved FX rate. Delegates to `set_fixing_fx`.
    fn set_fixing_exchange_rate(&mut self, fixing_exchange_rate: f64) {
        self.set_fixing_fx(fixing_exchange_rate);
    }
}

impl Payable for IndexFxCashflow {
    fn amount(&self) -> Result<f64> {
        self.cashflow.amount()
    }
    fn side(&self) -> Side {
        self.cashflow.side()
    }
    fn payment_date(&self) -> Date {
        self.cashflow.payment_date()
    }
    fn payment_currency(&self) -> Result<Currency> {
        self.cashflow.payment_currency()
    }
    fn exchange_fixing_method(&self) -> Result<&Option<ExchangeGenerationMethod>> {
        self.cashflow.exchange_fixing_method()
    }
}

impl HasCurrency for IndexFxCashflow {
    fn currency(&self) -> Result<Currency> {
        self.cashflow.currency()
    }
}

impl HasDiscountCurveId for IndexFxCashflow {
    fn discount_curve_id(&self) -> Result<usize> {
        self.cashflow.discount_curve_id()
    }
}

impl HasForecastCurveId for IndexFxCashflow {
    fn forecast_curve_id(&self) -> Result<usize> {
        Err(AtlasError::InvalidValueErr(
            "IndexFxCashflow does not use a forecast curve".to_string(),
        ))
    }
}

impl Registrable for IndexFxCashflow {
    fn id(&self) -> Result<usize> {
        self.cashflow.id()
    }

    fn set_id(&mut self, id: usize) {
        self.cashflow.set_id(id);
    }

    fn df_request(&self) -> Result<Option<DiscountFactorRequest>> {
        self.cashflow.df_request()
    }

    fn fwd_request(&self) -> Result<Option<ForwardRateRequest>> {
        self.cashflow.fwd_request()
    }

    fn fx_request(&self) -> Result<Option<ExchangeRateRequest>> {
        self.cashflow.fx_request()
    }

    fn fx_fwd_request(&self) -> Result<Option<ExchangeRateRequest>> {
        self.cashflow.fx_fwd_request()
    }

    /// Builds the FX fixing request using `indexed_fx_method` — the method that determines
    /// the notional FX rate. This is what `FixingFxVisitor` uses to resolve the rate.
    fn fx_fixing_request(&self) -> Result<Option<ExchangeRateRequest>> {
        let fx_fixing_request = ExchangeRateRequest::new_with_method(
            self.reference_currency,
            Some(self.cashflow.currency()?),
            self.indexed_fx_method.clone(),
        );
        Ok(Some(fx_fixing_request))
    }
}

impl Expires for IndexFxCashflow {
    fn is_expired(&self, date: Date) -> bool {
        self.cashflow.payment_date() < date
    }
}

impl Scalable for IndexFxCashflow {
    fn scale(&mut self, factor: f64) -> Result<()> {
        self.reference_notional *= factor;
        self.cashflow.scale(factor)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        cashflows::traits::{Payable, Registrable, RequiresFixingExchangeRate, Scalable},
        core::traits::HasCurrency,
        currencies::{
            enums::Currency,
            exchangerategeneration::{ExchangeGenerationMethod, SingleDate},
        },
        time::date::Date,
        utils::errors::Result,
    };

    fn make_cashflow() -> IndexFxCashflow {
        IndexFxCashflow::new(
            1_000_000.0,
            Currency::CLP,
            Currency::USD,
            Date::new(2024, 6, 1),
            Side::Receive,
        )
    }

    #[test]
    fn test_construction_defaults() {
        let cf = make_cashflow();
        assert_eq!(cf.reference_notional(), 1_000_000.0);
        assert_eq!(cf.reference_currency(), Currency::CLP);
        assert!(cf.fixing_fx().is_none());
        assert!(cf.indexed_fx_method().is_none());
    }

    #[test]
    fn test_amount_err_before_fixing() {
        let cf = make_cashflow();
        // amount is None until set_fixing_fx is called
        assert!(cf.amount().is_err());
    }

    #[test]
    fn test_set_fixing_fx_computes_amount() -> Result<()> {
        let mut cf = make_cashflow();
        cf.set_fixing_fx(0.001); // 1 CLP = 0.001 USD
        assert!((cf.amount()? - 1_000_000.0 * 0.001).abs() < 1e-10);
        assert_eq!(cf.fixing_fx(), Some(0.001));
        Ok(())
    }

    #[test]
    fn test_requires_fixing_exchange_rate_delegates_to_set_fixing_fx() -> Result<()> {
        let mut cf = make_cashflow();
        cf.set_fixing_exchange_rate(0.0012);
        assert!((cf.amount()? - 1_000_000.0 * 0.0012).abs() < 1e-10);
        assert_eq!(cf.fixing_fx(), Some(0.0012));
        Ok(())
    }

    #[test]
    fn test_with_indexed_fixing_method_builder() {
        let fixing_date = Date::new(2024, 5, 28);
        let method = ExchangeGenerationMethod::SingleDate(SingleDate::new(fixing_date));
        let cf = make_cashflow().with_indexed_fixing_method(method.clone());
        assert_eq!(cf.indexed_fx_method(), Some(&method));
    }

    #[test]
    fn test_set_indexed_fixing_method_mutating() {
        let fixing_date = Date::new(2024, 5, 28);
        let method = ExchangeGenerationMethod::SingleDate(SingleDate::new(fixing_date));
        let mut cf = make_cashflow();
        cf.set_indexed_fixing_method(method.clone());
        assert_eq!(cf.indexed_fx_method(), Some(&method));
    }

    #[test]
    fn test_fx_fixing_request_uses_indexed_fx_method() -> Result<()> {
        let fixing_date = Date::new(2024, 5, 28);
        let method = ExchangeGenerationMethod::SingleDate(SingleDate::new(fixing_date));
        let cf = make_cashflow()
            .with_indexed_fixing_method(method.clone())
            .with_discount_curve_id(1);
        let req = cf.fx_fixing_request()?.unwrap();
        assert_eq!(req.first_currency(), Currency::CLP);
        assert_eq!(req.second_currency(), Some(Currency::USD));
        assert_eq!(req.generation_method(), &Some(method));
        Ok(())
    }

    #[test]
    fn test_fx_fixing_request_without_method_has_none_generation() -> Result<()> {
        // indexed_fx_method not set — generation_method should be None
        let cf = make_cashflow().with_discount_curve_id(1);
        let req = cf.fx_fixing_request()?.unwrap();
        assert_eq!(req.generation_method(), &None);
        Ok(())
    }

    #[test]
    fn test_forecast_curve_id_returns_err() {
        let cf = make_cashflow();
        assert!(cf.forecast_curve_id().is_err());
    }

    #[test]
    fn test_currency_is_settlement_currency() -> Result<()> {
        let cf = make_cashflow();
        assert_eq!(cf.currency()?, Currency::USD);
        Ok(())
    }

    #[test]
    fn test_payment_date_and_side() {
        let cf = make_cashflow();
        assert_eq!(cf.payment_date(), Date::new(2024, 6, 1));
        assert_eq!(cf.side(), Side::Receive);
    }

    #[test]
    fn test_is_expired() {
        let cf = make_cashflow();
        assert!(!cf.is_expired(Date::new(2024, 6, 1)));
        assert!(cf.is_expired(Date::new(2024, 6, 2)));
        assert!(!cf.is_expired(Date::new(2024, 5, 31)));
    }

    #[test]
    fn test_scale_updates_notional_and_amount() -> Result<()> {
        let mut cf = make_cashflow();
        cf.set_fixing_fx(0.001);
        let amount_before = cf.amount()?;
        cf.scale(2.0)?;
        assert!((cf.reference_notional() - 2_000_000.0).abs() < 1e-10);
        assert!((cf.amount()? - amount_before * 2.0).abs() < 1e-10);
        Ok(())
    }

    #[test]
    fn test_df_request_uses_discount_curve_id() -> Result<()> {
        let payment_date = Date::new(2024, 6, 1);
        let cf = IndexFxCashflow::new(
            1_000_000.0, Currency::CLP, Currency::USD, payment_date, Side::Receive,
        ).with_discount_curve_id(5);
        let req = cf.df_request()?.unwrap();
        assert_eq!(req.provider_id(), 5);
        assert_eq!(req.date(), payment_date);
        Ok(())
    }

    #[test]
    fn test_fwd_request_is_none() -> Result<()> {
        let cf = make_cashflow().with_discount_curve_id(1);
        assert!(cf.fwd_request()?.is_none());
        Ok(())
    }

    #[test]
    fn test_with_discount_curve_id_builder_chains() -> Result<()> {
        let fixing_date = Date::new(2024, 5, 28);
        let method = ExchangeGenerationMethod::SingleDate(SingleDate::new(fixing_date));
        let cf = make_cashflow()
            .with_discount_curve_id(7)
            .with_indexed_fixing_method(method);
        assert_eq!(cf.discount_curve_id()?, 7);
        Ok(())
    }
}

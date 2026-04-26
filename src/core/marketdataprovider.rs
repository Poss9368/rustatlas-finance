use crate::{
    core::meta::{DiscountFactorRequest, ExchangeRateRequest, ForwardRateRequest},
    currencies::enums::Currency,
    rates::traits::HasReferenceDate,
    utils::errors::Result,
};

/// # MarketDataProvider
/// Common interface for any source of market data — deterministic or stochastic.
///
/// This trait decouples the `Model` layer from the concrete data source.
/// Any struct that can answer discount factor, forward rate, and exchange rate
/// requests for a given reference date can implement this trait.
///
/// ## Supertrait
/// Requires `HasReferenceDate` — the reference date is already defined there
/// and shared across the codebase. Avoids duplicate method definitions.
///
/// ## Implementations
/// - `MarketStore` — deterministic, curve-based (existing).
/// - `StochasticMarketData<P>` — path-aware, model-based (future).
///
/// ## Design notes
/// - All methods return `Result<f64>` — providers are allowed to fail (e.g.
///   date not on simulation grid, missing curve, unsupported currency pair).
/// - `Send + Sync` is required so providers can be used across threads
///   (e.g. parallel path evaluation via Rayon).
pub trait MarketDataProvider: HasReferenceDate + Send + Sync {
    /// The local (base) currency of this provider.
    /// Used as the default target currency when none is specified.
    fn local_currency(&self) -> Currency;

    /// Returns the discount factor P(t, T) for the given request.
    ///
    /// - `req.provider_id()` identifies the discount curve.
    /// - `req.date()` is the maturity T.
    /// - `req.discount_currency()` optionally requests a cross-currency DF.
    fn discount_factor(&self, req: &DiscountFactorRequest) -> Result<f64>;

    /// Returns the forward rate between two dates.
    ///
    /// - `req.provider_id()` identifies the forecast curve.
    /// - `req.start_date()` / `req.end_date()` define the accrual period.
    /// - `req.compounding()`, `req.frequency()`, `req.day_counter()` define
    ///   the rate convention of the returned value.
    fn forward_rate(&self, req: &ForwardRateRequest) -> Result<f64>;

    /// Returns the exchange rate between two currencies for the given request.
    ///
    /// - `req.first_currency()` is the source currency.
    /// - `req.second_currency()` is the target currency (defaults to
    ///   `local_currency()` if `None`).
    /// - `req.generation_method()` controls spot, forward, window-average,
    ///   or triangulation logic.
    fn exchange_rate(&self, req: &ExchangeRateRequest) -> Result<f64>;
}

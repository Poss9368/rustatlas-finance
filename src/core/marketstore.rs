use crate::currencies::enums::Currency;
use crate::time::date::Date;
use crate::time::enums::TimeUnit;
use crate::time::period::Period;
use core::fmt;
use std::sync::{Arc, RwLock};

use crate::{
    core::{
        marketdataprovider::MarketDataProvider,
        meta::{DiscountFactorRequest, ExchangeRateRequest, ForwardRateRequest},
    },
    currencies::{
        exchangerategeneration::ExchangeGenerationMethod,
        exchangeratestore::ExchangeRateStore,
        traits::{AdvanceExchangeRateStoreInTime, CurrencyDetails},
    },
    rates::{
        indexstore::{IndexStore, ReadIndex},
        interestrateindex::traits::InterestRateIndexTrait,
        traits::HasReferenceDate,
    },
    utils::errors::{AtlasError, Result},
};

/// # MarketStore
/// A store for market data.
///
/// ## Parameters
/// * `reference_date` - The reference date of the market store
/// * `local_currency` - The local currency of the market store
/// * `exchange_rate_store` - The exchange rate store
/// * `index_store` - The index store
#[derive(Clone)]
pub struct MarketStore {
    reference_date: Date,
    local_currency: Currency,
    exchange_rate_store: ExchangeRateStore,
    index_store: IndexStore,
}

impl MarketStore {
    pub fn new(reference_date: Date, local_currency: Currency) -> MarketStore {
        MarketStore {
            reference_date,
            local_currency,
            exchange_rate_store: ExchangeRateStore::new(reference_date),
            index_store: IndexStore::new(reference_date),
        }
    }

    pub fn set_exchange_rate_store(
        &mut self,
        exchange_rate_store: ExchangeRateStore,
    ) -> Result<()> {
        if exchange_rate_store.reference_date() != self.reference_date {
            return Err(AtlasError::InvalidValueErr(format!(
                "Exchange rate store reference date {} does not match market store reference date {}",
                exchange_rate_store.reference_date(),
                self.reference_date
            )));
        }
        self.exchange_rate_store = exchange_rate_store;
        Ok(())
    }

    pub fn set_index_store(&mut self, index_store: IndexStore) -> Result<()> {
        if index_store.reference_date() != self.reference_date {
            return Err(AtlasError::InvalidValueErr(format!(
                "Index store reference date {} does not match market store reference date {}",
                index_store.reference_date(),
                self.reference_date
            )));
        }
        self.index_store = index_store;
        Ok(())
    }

    pub fn local_currency(&self) -> Currency {
        self.local_currency
    }

    pub fn set_local_currency(&mut self, local_currency: Currency) {
        self.local_currency = local_currency;
    }

    pub fn exchange_rate_store(&self) -> &ExchangeRateStore {
        &self.exchange_rate_store
    }

    pub fn mut_exchange_rate_store(&mut self) -> &mut ExchangeRateStore {
        &mut self.exchange_rate_store
    }

    pub fn index_store(&self) -> &IndexStore {
        &self.index_store
    }

    pub fn mut_index_store(&mut self) -> &mut IndexStore {
        &mut self.index_store
    }

    pub fn get_exchange_rate(
        &self,
        first_currency: Currency,
        second_currency: Option<Currency>,
    ) -> Result<f64> {
        let second_currency = match second_currency {
            Some(ccy) => ccy,
            None => self.local_currency,
        };
        return self
            .exchange_rate_store
            .get_exchange_rate(first_currency, second_currency);
    }

    pub fn get_index(&self, id: usize) -> Result<Arc<RwLock<dyn InterestRateIndexTrait>>> {
        return self.index_store.get_index(id);
    }

    pub fn advance_to_period(&self, period: Period) -> Result<MarketStore> {
        if period.length() < 0 {
            return Err(AtlasError::InvalidValueErr(format!(
                "Negative periods are not allowed when advancing market store in time ({:?})",
                period
            )));
        }
        let new_reference_date = self.reference_date + period;
        let new_exchange_rate_store = self
            .exchange_rate_store
            .advance_to_period(period, &self.index_store)?;
        let new_index_store = self.index_store.advance_to_period(period)?;

        Ok(MarketStore {
            reference_date: new_reference_date,
            local_currency: self.local_currency,
            exchange_rate_store: new_exchange_rate_store,
            index_store: new_index_store,
        })
    }

    pub fn advance_to_date(&self, date: Date) -> Result<MarketStore> {
        if date < self.reference_date {
            return Err(AtlasError::InvalidValueErr(format!(
                "Date {} is before reference date {}",
                date, self.reference_date
            )));
        }
        let days = (date - self.reference_date) as i32;
        let period = Period::new(days, TimeUnit::Days);
        self.advance_to_period(period)
    }

    /// Get the pillar dates of a term structure by index ID
    pub fn get_pillar_dates(&self, id: usize) -> Result<Vec<Date>> {
        self.index_store.get_pillar_dates(id)
    }

    /// Returns the exchange rate between two currencies at a given date,
    /// handling spot, forward and historical cases.
    pub fn currency_parity(
        &self,
        first_currency: Currency,
        second_currency: Currency,
        date: Date,
        history: bool,
    ) -> Result<f64> {
        if first_currency == second_currency {
            return Ok(1.0);
        }
        let spot = self
            .exchange_rate_store
            .get_exchange_rate(first_currency, second_currency)?;

        if date == self.reference_date {
            return Ok(spot);
        }
        if date > self.reference_date {
            let forecast_factor = self
                .index_store
                .currency_forescast_factor(first_currency, second_currency, date)?;
            return Ok(spot * forecast_factor);
        }
        // date < reference_date
        if history {
            return self
                .exchange_rate_store
                .get_exchange_rate_history(first_currency, second_currency, date);
        }
        Err(AtlasError::InvalidValueErr(
            "Date is before reference date".to_string(),
        ))
    }
}

// Implement HasReferenceDate for MarketStore
impl HasReferenceDate for MarketStore {
    fn reference_date(&self) -> Date {
        self.reference_date
    }
}

// Implement Display for MarketStore
use colored::*; // Import the colored crate
impl fmt::Display for MarketStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "\n{}",
            "=====================================".blue().bold()
        )?;
        writeln!(
            f,
            "{}",
            "======= MarketStore features! =======".blue().bold()
        )?;
        writeln!(
            f,
            "{}",
            "=====================================".blue().bold()
        )?;
        writeln!(
            f,
            "{} {}",
            "> Reference Date:".green().bold(),
            self.reference_date
        )?;
        writeln!(
            f,
            "{}",
            "-------------------------------------".blue().bold()
        )?;
        writeln!(
            f,
            "{} {}",
            "> Currency:".green().bold(),
            self.local_currency.code()
        )?;
        writeln!(
            f,
            "{}",
            "-------------------------------------".blue().bold()
        )?;

        let index_store = self.index_store();
        let all_indices = index_store.get_all_indices();
        let indices_map = index_store.get_index_map().unwrap();

        let mut indices_names: Vec<(String, usize)> = all_indices
            .iter()
            .filter_map(|indice| {
                let ind = indice.read_index().ok()?;
                let indice_long_name = ind.name_long_detail().ok()?;
                let indice_name = ind.name().ok()?;
                let id = indices_map.get(&indice_name)?;
                Some((indice_long_name, *id))
            })
            .collect();

        indices_names.sort_by(|a, b| a.1.cmp(&b.1));

        writeln!(
            f,
            "{} ({})",
            "> Indices:".green().bold(),
            indices_names.len()
        )?;
        for (indice_name, id) in indices_names {
            writeln!(
                f,
                "  >> {} -> {}",
                id.to_string().yellow().bold(),
                indice_name.cyan()
            )?;
        }

        let exchange_rate_store = self.exchange_rate_store();
        let exchange_rate_map = exchange_rate_store.get_exchange_rate_map();
        writeln!(
            f,
            "{}",
            "-------------------------------------".blue().bold()
        )?;
        writeln!(
            f,
            "{} ({})",
            "> Currency pairs:".green().bold(),
            exchange_rate_map.len()
        )?;
        for (currencies, value) in exchange_rate_map {
            writeln!(
                f,
                "  >> {} -> {}: {}",
                currencies.0.code().yellow().bold(),
                currencies.1.code().yellow().bold(),
                value.to_string().magenta()
            )?;
        }

        writeln!(
            f,
            "{}",
            "=====================================".blue().bold()
        )
    }
}

impl MarketDataProvider for MarketStore {
    fn local_currency(&self) -> Currency {
        self.local_currency
    }

    fn discount_factor(&self, req: &DiscountFactorRequest) -> Result<f64> {
        let date = req.date();
        let ref_date = self.reference_date;

        if ref_date > date {
            return Ok(0.0);
        }
        if ref_date == date {
            return Ok(1.0);
        }

        let index = self.get_index(req.provider_id())?;
        let curve = index.read_index()?.term_structure()?;
        let df = curve.discount_factor(date)?;

        let currency_forecast_factor = match req.discount_currency() {
            Some(currency) => match index.read_index()?.currency()? {
                Some(index_currency) => self
                    .index_store
                    .currency_forescast_factor(index_currency, currency, date)?,
                None => 1.0,
            },
            None => 1.0,
        };

        Ok(df * currency_forecast_factor)
    }

    fn forward_rate(&self, req: &ForwardRateRequest) -> Result<f64> {
        let ref_date = self.reference_date;
        if req.end_date() <= ref_date {
            return Ok(0.0);
        }
        let index = self.get_index(req.provider_id())?;
        let index_guard = index.read_index()?;
        index_guard.forward_rate(
            req.start_date(),
            req.end_date(),
            req.compounding(),
            req.frequency(),
            req.day_counter(),
        )
    }

    fn exchange_rate(&self, req: &ExchangeRateRequest) -> Result<f64> {
        let first_ccy = req.first_currency();
        let second_ccy = req
            .second_currency()
            .unwrap_or_else(|| self.local_currency);

        if first_ccy == second_ccy {
            return Ok(1.0);
        }

        match req.generation_method() {
            Some(ExchangeGenerationMethod::SingleDate(single)) => {
                self.currency_parity(first_ccy, second_ccy, single.date(), false)
            }
            Some(ExchangeGenerationMethod::DateWindow(window)) => {
                let total = window
                    .date_window()
                    .iter()
                    .map(|date| self.currency_parity(first_ccy, second_ccy, *date, true))
                    .collect::<Result<Vec<f64>>>()?
                    .into_iter()
                    .sum::<f64>();
                Ok(total / window.number_of_dates() as f64)
            }
            Some(ExchangeGenerationMethod::Triangulation(tri)) => {
                let pivot = tri.triangulation_curency();
                let first = self.currency_parity(first_ccy, pivot, tri.first_date(), true)?;
                let second = self.currency_parity(second_ccy, pivot, tri.second_date(), true)?;
                Ok(first / second)
            }
            None => self
                .exchange_rate_store
                .get_exchange_rate(first_ccy, second_ccy),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        core::meta::{DiscountFactorRequest, ExchangeRateRequest, ForwardRateRequest},
        currencies::exchangerategeneration::{DateWindow, ExchangeGenerationMethod, Triangulation},
        rates::{
            enums::Compounding,
            interestrate::RateDefinition,
            interestrateindex::iborindex::IborIndex,
            traits::HasReferenceDate,
            yieldtermstructure::flatforwardtermstructure::FlatForwardTermStructure,
        },
        time::{
            daycounter::DayCounter,
            enums::{Frequency, TimeUnit},
            period::Period,
        },
        utils::errors::Result,
    };

    fn setup_market_store() -> MarketStore {
        let reference_date = Date::new(2024, 1, 1);
        let local_currency = Currency::USD;
        MarketStore::new(reference_date, local_currency)
    }

    /// Builds a MarketStore with one flat-forward curve at `rate` registered at `curve_id`,
    /// and USD/EUR spot rate of 1.1 with a forward curve.
    fn setup_full_market_store() -> Result<MarketStore> {
        let ref_date = Date::new(2024, 1, 1);
        let mut ms = MarketStore::new(ref_date, Currency::USD);

        let curve = Arc::new(FlatForwardTermStructure::new(
            ref_date,
            0.05,
            RateDefinition::default(),
        ));
        let index = IborIndex::new(ref_date)
            .with_term_structure(curve)
            .with_frequency(Frequency::Annual)?
            .with_currency(Some(Currency::USD))
            .with_name(Some("usd_curve".to_string()));
        ms.mut_index_store().add_index(0, Arc::new(RwLock::new(index)))?;
        ms.mut_index_store().add_currency_curve(Currency::USD, 0);

        let eur_curve = Arc::new(FlatForwardTermStructure::new(
            ref_date,
            0.03,
            RateDefinition::default(),
        ));
        let eur_index = IborIndex::new(ref_date)
            .with_term_structure(eur_curve)
            .with_frequency(Frequency::Annual)?
            .with_currency(Some(Currency::EUR))
            .with_name(Some("eur_curve".to_string()));
        ms.mut_index_store().add_index(1, Arc::new(RwLock::new(eur_index)))?;
        ms.mut_index_store().add_currency_curve(Currency::EUR, 1);

        ms.mut_exchange_rate_store().add_exchange_rate(Currency::USD, Currency::EUR, 1.1);
        ms.mut_exchange_rate_store().add_exchange_rate_history(Currency::USD, Currency::EUR, ref_date - 1, 1.05);

        Ok(ms)
    }

    // --- existing tests ---

    #[test]
    fn test_new_market_store() {
        let reference_date = Date::new(2024, 1, 1);
        let local_currency = Currency::USD;
        let market_store = MarketStore::new(reference_date, local_currency);

        assert_eq!(market_store.reference_date(), reference_date);
        assert_eq!(market_store.local_currency(), local_currency);
    }

    #[test]
    fn test_get_exchange_rate_local_currency() {
        let mut market_store = setup_market_store();
        market_store
            .mut_exchange_rate_store()
            .add_exchange_rate(Currency::USD, Currency::EUR, 1.1);
        let rate = market_store
            .get_exchange_rate(Currency::USD, Some(Currency::EUR))
            .unwrap();
        assert!((rate - 1.1).abs() < 1e-8);
    }

    #[test]
    fn test_get_exchange_rate_default_to_local() {
        let mut market_store = setup_market_store();
        market_store
            .mut_exchange_rate_store()
            .add_exchange_rate(Currency::EUR, Currency::USD, 1.2);
        let rate = market_store.get_exchange_rate(Currency::EUR, None).unwrap();
        assert!((rate - 1.2).abs() < 1e-8);
    }

    #[test]
    fn test_advance_to_period_positive() {
        let market_store = setup_market_store();
        let period = Period::new(10, TimeUnit::Days);
        let advanced = market_store.advance_to_period(period).unwrap();
        assert_eq!(
            advanced.reference_date(),
            market_store.reference_date() + period
        );
    }

    #[test]
    fn test_advance_to_period_negative() {
        let market_store = setup_market_store();
        let period = Period::new(-5, TimeUnit::Days);
        let result = market_store.advance_to_period(period);
        assert!(result.is_err());
    }

    #[test]
    fn test_advance_to_date_future() {
        let market_store = setup_market_store();
        let new_date = market_store.reference_date() + Period::new(5, TimeUnit::Days);
        let advanced = market_store.advance_to_date(new_date).unwrap();
        assert_eq!(advanced.reference_date(), new_date);
    }

    #[test]
    fn test_advance_to_date_past() {
        let market_store = setup_market_store();
        let past_date = market_store.reference_date() - Period::new(1, TimeUnit::Days);
        let result = market_store.advance_to_date(past_date);
        assert!(result.is_err());
    }

    #[test]
    fn test_display_trait() {
        let market_store = setup_market_store();
        let output = format!("{}", market_store);
        assert!(output.contains("MarketStore features"));
        assert!(output.contains("Reference Date"));
        assert!(output.contains("Currency"));
    }

    // --- MarketDataProvider trait tests ---

    #[test]
    fn test_provider_local_currency() -> Result<()> {
        let ms = setup_full_market_store()?;
        let provider: &dyn MarketDataProvider = &ms;
        assert_eq!(provider.local_currency(), Currency::USD);
        Ok(())
    }

    #[test]
    fn test_provider_reference_date() -> Result<()> {
        let ms = setup_full_market_store()?;
        let provider: &dyn MarketDataProvider = &ms;
        assert_eq!(provider.reference_date(), Date::new(2024, 1, 1));
        Ok(())
    }

    #[test]
    fn test_provider_discount_factor_at_reference_date() -> Result<()> {
        let ms = setup_full_market_store()?;
        let provider: &dyn MarketDataProvider = &ms;
        let req = DiscountFactorRequest::new(0, ms.reference_date());
        assert!((provider.discount_factor(&req)? - 1.0).abs() < 1e-12);
        Ok(())
    }

    #[test]
    fn test_provider_discount_factor_before_reference_date() -> Result<()> {
        let ms = setup_full_market_store()?;
        let provider: &dyn MarketDataProvider = &ms;
        let past = ms.reference_date() - Period::new(1, TimeUnit::Days);
        let req = DiscountFactorRequest::new(0, past);
        assert_eq!(provider.discount_factor(&req)?, 0.0);
        Ok(())
    }

    #[test]
    fn test_provider_discount_factor_future() -> Result<()> {
        let ms = setup_full_market_store()?;
        let provider: &dyn MarketDataProvider = &ms;
        let future = ms.reference_date() + Period::new(1, TimeUnit::Years);
        let req = DiscountFactorRequest::new(0, future);
        let df = provider.discount_factor(&req)?;
        assert!(df > 0.0 && df < 1.0);
        Ok(())
    }

    #[test]
    fn test_provider_discount_factor_missing_curve_fails() -> Result<()> {
        let ms = setup_full_market_store()?;
        let provider: &dyn MarketDataProvider = &ms;
        let future = ms.reference_date() + Period::new(1, TimeUnit::Years);
        let req = DiscountFactorRequest::new(99, future); // non-existent curve
        assert!(provider.discount_factor(&req).is_err());
        Ok(())
    }

    #[test]
    fn test_provider_forward_rate_expired_returns_zero() -> Result<()> {
        let ms = setup_full_market_store()?;
        let provider: &dyn MarketDataProvider = &ms;
        let past = ms.reference_date() - Period::new(1, TimeUnit::Years);
        let req = ForwardRateRequest::new(
            0,
            past,
            ms.reference_date() - Period::new(1, TimeUnit::Days),
            Compounding::Simple,
            Frequency::Annual,
            DayCounter::Actual360,
        );
        assert_eq!(provider.forward_rate(&req)?, 0.0);
        Ok(())
    }

    #[test]
    fn test_provider_forward_rate_future() -> Result<()> {
        let ms = setup_full_market_store()?;
        let provider: &dyn MarketDataProvider = &ms;
        let start = ms.reference_date() + Period::new(1, TimeUnit::Years);
        let end = ms.reference_date() + Period::new(2, TimeUnit::Years);
        let req = ForwardRateRequest::new(
            0,
            start,
            end,
            Compounding::Simple,
            Frequency::Annual,
            DayCounter::Actual360,
        );
        let fwd = provider.forward_rate(&req)?;
        assert!(fwd > 0.0);
        Ok(())
    }

    #[test]
    fn test_provider_exchange_rate_same_currency() -> Result<()> {
        let ms = setup_full_market_store()?;
        let provider: &dyn MarketDataProvider = &ms;
        let req = ExchangeRateRequest::new(Currency::USD, Some(Currency::USD), None);
        assert!((provider.exchange_rate(&req)? - 1.0).abs() < 1e-12);
        Ok(())
    }

    #[test]
    fn test_provider_exchange_rate_defaults_to_local_currency() -> Result<()> {
        let ms = setup_full_market_store()?;
        let provider: &dyn MarketDataProvider = &ms;
        // No second currency → should use local_currency (USD), so USD/USD = 1.0
        let req = ExchangeRateRequest::new(Currency::USD, None, None);
        assert!((provider.exchange_rate(&req)? - 1.0).abs() < 1e-12);
        Ok(())
    }

    #[test]
    fn test_provider_exchange_rate_spot() -> Result<()> {
        let ms = setup_full_market_store()?;
        let provider: &dyn MarketDataProvider = &ms;
        let req = ExchangeRateRequest::new(Currency::USD, Some(Currency::EUR), None);
        assert!((provider.exchange_rate(&req)? - 1.1).abs() < 1e-8);
        Ok(())
    }

    #[test]
    fn test_provider_exchange_rate_single_date_at_reference() -> Result<()> {
        let ms = setup_full_market_store()?;
        let provider: &dyn MarketDataProvider = &ms;
        let req = ExchangeRateRequest::new(Currency::USD, Some(Currency::EUR), Some(ms.reference_date()));
        assert!((provider.exchange_rate(&req)? - 1.1).abs() < 1e-8);
        Ok(())
    }

    #[test]
    fn test_provider_exchange_rate_single_date_past_fails() -> Result<()> {
        let ms = setup_full_market_store()?;
        let provider: &dyn MarketDataProvider = &ms;
        // Past date with history=false should fail
        let past = ms.reference_date() - Period::new(1, TimeUnit::Days);
        let req = ExchangeRateRequest::new(Currency::USD, Some(Currency::EUR), Some(past));
        assert!(provider.exchange_rate(&req).is_err());
        Ok(())
    }

    #[test]
    fn test_provider_exchange_rate_window_average() -> Result<()> {
        let ms = setup_full_market_store()?;
        let provider: &dyn MarketDataProvider = &ms;
        // Window with reference_date and ref_date-1 (historical)
        let method = ExchangeGenerationMethod::DateWindow(DateWindow::new(vec![
            ms.reference_date(),
            ms.reference_date() - 1,
        ]));
        let req = ExchangeRateRequest::new_with_method(Currency::USD, Some(Currency::EUR), Some(method));
        let avg = provider.exchange_rate(&req)?;
        // Average of 1.1 (spot at ref_date) and 1.05 (history at ref_date-1)
        assert!((avg - (1.1 + 1.05) / 2.0).abs() < 1e-8);
        Ok(())
    }

    #[test]
    fn test_provider_exchange_rate_triangulation() -> Result<()> {
        let ref_date = Date::new(2024, 1, 1);
        let mut ms = MarketStore::new(ref_date, Currency::USD);
        ms.mut_exchange_rate_store().add_exchange_rate(Currency::USD, Currency::EUR, 1.1);
        ms.mut_exchange_rate_store().add_exchange_rate(Currency::GBP, Currency::EUR, 1.2);
        ms.mut_exchange_rate_store().add_exchange_rate_history(Currency::USD, Currency::EUR, ref_date - 1, 1.1);
        ms.mut_exchange_rate_store().add_exchange_rate_history(Currency::GBP, Currency::EUR, ref_date - 1, 1.2);

        let provider: &dyn MarketDataProvider = &ms;
        let method = ExchangeGenerationMethod::Triangulation(Triangulation::new(
            Currency::EUR,
            ref_date - 1,
            ref_date - 1,
        ));
        let req = ExchangeRateRequest::new_with_method(Currency::USD, Some(Currency::GBP), Some(method));
        let rate = provider.exchange_rate(&req)?;
        // USD/EUR / GBP/EUR = 1.1 / 1.2
        assert!((rate - 1.1 / 1.2).abs() < 1e-8);
        Ok(())
    }

    #[test]
    fn test_provider_usable_as_dyn_trait() -> Result<()> {
        // Verifies that MarketStore can be passed as &dyn MarketDataProvider
        // and that all three methods work through the trait object.
        let ms = setup_full_market_store()?;
        let provider: &dyn MarketDataProvider = &ms;

        assert_eq!(provider.reference_date(), ms.reference_date());
        assert_eq!(provider.local_currency(), ms.local_currency());

        let df_req = DiscountFactorRequest::new(0, ms.reference_date() + Period::new(1, TimeUnit::Years));
        assert!(provider.discount_factor(&df_req)? > 0.0);

        let fwd_req = ForwardRateRequest::new(
            0,
            ms.reference_date(),
            ms.reference_date() + Period::new(1, TimeUnit::Years),
            Compounding::Simple,
            Frequency::Annual,
            DayCounter::Actual360,
        );
        assert!(provider.forward_rate(&fwd_req)? > 0.0);

        let fx_req = ExchangeRateRequest::new(Currency::USD, Some(Currency::EUR), None);
        assert!(provider.exchange_rate(&fx_req)? > 0.0);

        Ok(())
    }
}

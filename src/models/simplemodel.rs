use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
};

use crate::{
    core::{
        marketdataprovider::MarketDataProvider,
        meta::{DiscountFactorRequest, ExchangeRateRequest, ForwardRateRequest},
    },
    time::date::Date,
    utils::errors::{AtlasError, Result},
};

use super::traits::Model;

/// # SimpleModel
/// A model that provides market data by delegating to any `MarketDataProvider`.
///
/// The provider can be a `MarketStore` (deterministic, curve-based) or any
/// future implementation (stochastic, scenario-based, etc.). `SimpleModel`
/// adds a read-through cache on top of the provider to avoid redundant
/// computations within a single pricing pass.
///
/// ## Usage
/// ```ignore
/// let model = SimpleModel::new(&market_store);
/// let npv = NPVConstVisitor::new(&model, true).visit(&instrument)?;
/// ```
#[derive(Clone)]
pub struct SimpleModel<'a> {
    provider: &'a dyn MarketDataProvider,
    discount_factors_cache: Arc<RwLock<HashMap<DiscountFactorRequest, f64>>>,
    forward_rates_cache: Arc<RwLock<HashMap<ForwardRateRequest, f64>>>,
    fx_cache: Arc<RwLock<HashMap<ExchangeRateRequest, f64>>>,
}

impl<'a> SimpleModel<'a> {
    pub fn new(provider: &'a dyn MarketDataProvider) -> SimpleModel<'a> {
        SimpleModel {
            provider,
            discount_factors_cache: Arc::new(RwLock::new(HashMap::new())),
            forward_rates_cache: Arc::new(RwLock::new(HashMap::new())),
            fx_cache: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    pub fn discount_factors_cache(&self) -> &Arc<RwLock<HashMap<DiscountFactorRequest, f64>>> {
        &self.discount_factors_cache
    }

    pub fn forward_rates_cache(&self) -> &Arc<RwLock<HashMap<ForwardRateRequest, f64>>> {
        &self.forward_rates_cache
    }

    pub fn fx_cache(&self) -> &Arc<RwLock<HashMap<ExchangeRateRequest, f64>>> {
        &self.fx_cache
    }

    pub fn clear_cache(&self) {
        if let Ok(mut cache) = self.discount_factors_cache.write() {
            cache.clear();
        }
        if let Ok(mut cache) = self.forward_rates_cache.write() {
            cache.clear();
        }
        if let Ok(mut cache) = self.fx_cache.write() {
            cache.clear();
        }
    }
}

impl<'a> Model for SimpleModel<'a> {
    fn reference_date(&self) -> Date {
        self.provider.reference_date()
    }

    fn gen_df_data(&self, req: &DiscountFactorRequest) -> Result<f64> {
        if let Some(hit) = self
            .discount_factors_cache
            .read()
            .map_err(|_| AtlasError::PoisonedCacheErr("discount_factors_cache".to_string()))?
            .get(req)
            .copied()
        {
            return Ok(hit);
        }

        let computed = self.provider.discount_factor(req)?;

        let mut cache = self
            .discount_factors_cache
            .write()
            .map_err(|_| AtlasError::PoisonedCacheErr("discount_factors_cache".to_string()))?;
        let entry = cache.entry(req.clone()).or_insert(computed);
        Ok(*entry)
    }

    fn gen_fwd_data(&self, req: &ForwardRateRequest) -> Result<f64> {
        if let Some(hit) = self
            .forward_rates_cache
            .read()
            .map_err(|_| AtlasError::PoisonedCacheErr("forward_rates_cache".to_string()))?
            .get(req)
            .copied()
        {
            return Ok(hit);
        }

        let computed = self.provider.forward_rate(req)?;

        let mut cache = self
            .forward_rates_cache
            .write()
            .map_err(|_| AtlasError::PoisonedCacheErr("forward_rates_cache".to_string()))?;
        let entry = cache.entry(req.clone()).or_insert(computed);
        Ok(*entry)
    }

    fn gen_fx_data(&self, req: &ExchangeRateRequest) -> Result<f64> {
        if let Some(hit) = self
            .fx_cache
            .read()
            .map_err(|_| AtlasError::PoisonedCacheErr("fx_cache".to_string()))?
            .get(req)
            .copied()
        {
            return Ok(hit);
        }

        let computed = self.provider.exchange_rate(req)?;

        let mut cache = self
            .fx_cache
            .write()
            .map_err(|_| AtlasError::PoisonedCacheErr("fx_cache".to_string()))?;
        let entry = cache.entry(req.clone()).or_insert(computed);
        Ok(*entry)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, RwLock};

    use crate::{
        core::{
            marketstore::MarketStore,
            meta::{DiscountFactorRequest, ExchangeRateRequest, ForwardRateRequest},
        },
        currencies::{
            enums::Currency,
            exchangerategeneration::{
                DateWindow, ExchangeGenerationMethod, SingleDate, Triangulation,
            },
        },
        models::{simplemodel::SimpleModel, traits::Model},
        rates::{
            interestrate::RateDefinition, interestrateindex::iborindex::IborIndex,
            traits::HasReferenceDate,
            yieldtermstructure::flatforwardtermstructure::FlatForwardTermStructure,
        },
        time::{
            date::Date,
            enums::{Frequency, TimeUnit},
            period::Period,
        },
        utils::errors::Result,
    };

    pub fn create_marketstore() -> Result<MarketStore> {
        let ref_date = Date::new(2020, 1, 1);
        let local_currency = Currency::CLP;
        let mut market_store = MarketStore::new(ref_date, local_currency);

        let forecast_curve_1 = Arc::new(FlatForwardTermStructure::new(
            ref_date,
            0.02,
            RateDefinition::default(),
        ));

        let forecast_curve_2 = Arc::new(FlatForwardTermStructure::new(
            ref_date,
            0.03,
            RateDefinition::default(),
        ));

        let forecast_curve_3 = Arc::new(FlatForwardTermStructure::new(
            ref_date,
            0.04,
            RateDefinition::default(),
        ));

        let ibor_index_1 = IborIndex::new(forecast_curve_1.reference_date())
            .with_term_structure(forecast_curve_1)
            .with_frequency(Frequency::Annual)?
            .with_currency(Some(Currency::USD))
            .with_name(Some("USD_curve".to_string()));

        let ibor_index_2 = IborIndex::new(forecast_curve_2.reference_date())
            .with_term_structure(forecast_curve_2)
            .with_frequency(Frequency::Annual)?
            .with_currency(Some(Currency::CLP))
            .with_name(Some("CLP_curve".to_string()));

        let ibor_index_3 = IborIndex::new(forecast_curve_3.reference_date())
            .with_term_structure(forecast_curve_3)
            .with_frequency(Frequency::Annual)?
            .with_currency(Some(Currency::CLF))
            .with_name(Some("CLF_curve".to_string()));

        market_store
            .mut_index_store()
            .add_index(0, Arc::new(RwLock::new(ibor_index_1)))?;

        market_store
            .mut_index_store()
            .add_index(1, Arc::new(RwLock::new(ibor_index_2)))?;

        market_store
            .mut_index_store()
            .add_index(2, Arc::new(RwLock::new(ibor_index_3)))?;

        market_store
            .mut_index_store()
            .add_currency_curve(Currency::USD, 0);

        market_store
            .mut_index_store()
            .add_currency_curve(Currency::CLP, 1);

        market_store
            .mut_index_store()
            .add_currency_curve(Currency::CLF, 2);

        let exchange_rate_store = market_store.mut_exchange_rate_store();
        exchange_rate_store.add_exchange_rate(Currency::CLP, Currency::USD, 800.0);
        exchange_rate_store.add_exchange_rate(Currency::CLP, Currency::CLF, 35_000.0);

        exchange_rate_store.add_exchange_rate_history(Currency::CLP, Currency::USD, ref_date - 1, 799.0);
        exchange_rate_store.add_exchange_rate_history(Currency::CLP, Currency::USD, ref_date - 2, 798.0);
        exchange_rate_store.add_exchange_rate_history(Currency::CLP, Currency::USD, ref_date - 3, 797.0);
        exchange_rate_store.add_exchange_rate_history(Currency::CLP, Currency::USD, ref_date - 4, 796.0);
        exchange_rate_store.add_exchange_rate_history(Currency::CLP, Currency::USD, ref_date - 5, 795.0);

        exchange_rate_store.add_exchange_rate_history(Currency::CLP, Currency::CLF, ref_date - 1, 34_500.0);
        exchange_rate_store.add_exchange_rate_history(Currency::CLP, Currency::CLF, ref_date - 2, 34_000.0);
        exchange_rate_store.add_exchange_rate_history(Currency::CLP, Currency::CLF, ref_date - 3, 33_500.0);
        exchange_rate_store.add_exchange_rate_history(Currency::CLP, Currency::CLF, ref_date - 4, 33_000.0);
        exchange_rate_store.add_exchange_rate_history(Currency::CLP, Currency::CLF, ref_date - 5, 32_500.0);

        print!("{}", market_store);
        return Ok(market_store);
    }

    #[test]
    fn test_simple_mode_df_request() -> Result<()> {
        let market_store = create_marketstore().unwrap();
        let model = SimpleModel::new(&market_store);
        let current_date = market_store.reference_date();

        let date = current_date + Period::new(1, TimeUnit::Years);
        let df_request = DiscountFactorRequest::new(0, date);
        let df = model.gen_df_data(&df_request).unwrap();
        assert!((df - (1.0 / (1.0 + 0.02 * 366.0 / 360.0))).abs() < 1e-6);

        let mut df_request = DiscountFactorRequest::new(0, date);
        df_request.set_discount_currency(Currency::USD);
        let df = model.gen_df_data(&df_request).unwrap();
        assert!((df - (1.0 / (1.0 + 0.02 * 366.0 / 360.0))).abs() < 1e-6);

        let mut df_request = DiscountFactorRequest::new(0, date);
        df_request.set_discount_currency(Currency::CLP);
        let df = model.gen_df_data(&df_request).unwrap();

        let fx_request = ExchangeRateRequest::new(Currency::CLP, Some(Currency::USD), Some(date));
        let fx_clp_usd = model.gen_fx_data(&fx_request).unwrap();
        assert!((fx_clp_usd * df - (1.0 / (1.0 + 0.02 * 366.0 / 360.0)) * 800.0).abs() < 1e-6);

        Ok(())
    }

    #[test]
    fn test_simple_model_fx_request() -> Result<()> {
        let market_store = create_marketstore().unwrap();
        let model = SimpleModel::new(&market_store);
        let date = Date::new(2021, 1, 1);

        let fx_request = ExchangeRateRequest::new(Currency::USD, Some(Currency::CLP), Some(date));
        let fx_usd_clp = model.gen_fx_data(&fx_request).unwrap();
        assert!((fx_usd_clp - 0.00123766779880317).abs() < 1e-6);

        let fx_request = ExchangeRateRequest::new(Currency::CLP, Some(Currency::USD), Some(date));
        let fx_clp_usd = model.gen_fx_data(&fx_request).unwrap();
        assert!((fx_clp_usd * fx_usd_clp - 1.0).abs() < 1e-6);

        let fx_request = ExchangeRateRequest::new(Currency::CLP, Some(Currency::CLF), Some(date));
        let fx_clp_clf = model.gen_fx_data(&fx_request).unwrap();

        let fx_request = ExchangeRateRequest::new(Currency::CLF, Some(Currency::CLP), Some(date));
        let fx_clf_clp = model.gen_fx_data(&fx_request).unwrap();

        assert!((fx_clf_clp * fx_clp_clf - 1.0).abs() < 1e-6);

        let fx_request = ExchangeRateRequest::new(Currency::USD, Some(Currency::CLF), Some(date));
        let fx_usd_clf = model.gen_fx_data(&fx_request).unwrap();

        let fx_request = ExchangeRateRequest::new(Currency::CLF, Some(Currency::USD), Some(date));
        let fx_clf_usd = model.gen_fx_data(&fx_request).unwrap();

        assert!((fx_clf_usd * fx_usd_clf - 1.0).abs() < 1e-6);

        Ok(())
    }

    #[test]
    fn test_simple_model_with_advance_marketstore() -> Result<()> {
        let market_store = create_marketstore().unwrap();
        let advace_date = Date::new(2020, 6, 1);
        let advance_matket_store = market_store.advance_to_date(advace_date)?;

        let model = SimpleModel::new(&advance_matket_store);
        let date = Date::new(2021, 1, 1);

        let fx_request = ExchangeRateRequest::new(Currency::USD, Some(Currency::CLP), Some(date));
        let fx_usd_clp = model.gen_fx_data(&fx_request).unwrap();
        assert!((fx_usd_clp - 0.00123766779880317).abs() < 1e-6);

        let fx_request = ExchangeRateRequest::new(Currency::CLP, Some(Currency::USD), Some(date));
        let fx_clp_usd = model.gen_fx_data(&fx_request).unwrap();
        assert!((fx_clp_usd * fx_usd_clp - 1.0).abs() < 1e-6);

        let fx_request = ExchangeRateRequest::new(Currency::CLP, Some(Currency::CLF), Some(date));
        let fx_clp_clf = model.gen_fx_data(&fx_request).unwrap();

        let fx_request = ExchangeRateRequest::new(Currency::CLF, Some(Currency::CLP), Some(date));
        let fx_clf_clp = model.gen_fx_data(&fx_request).unwrap();

        assert!((fx_clf_clp * fx_clp_clf - 1.0).abs() < 1e-6);

        let fx_request = ExchangeRateRequest::new(Currency::USD, Some(Currency::CLF), Some(date));
        let fx_usd_clf = model.gen_fx_data(&fx_request).unwrap();

        let fx_request = ExchangeRateRequest::new(Currency::CLF, Some(Currency::USD), Some(date));
        let fx_clf_usd = model.gen_fx_data(&fx_request).unwrap();

        assert!((fx_clf_usd * fx_usd_clf - 1.0).abs() < 1e-6);
        Ok(())
    }

    #[test]
    fn test_model_fx_with_triangulation() -> Result<()> {
        let market_store = create_marketstore().unwrap();
        let model = SimpleModel::new(&market_store);

        let request = ExchangeRateRequest::new(Currency::USD, Some(Currency::CLP), Some(Date::new(2022, 1, 1)));
        let fx1 = model.gen_fx_data(&request).unwrap();

        let request = ExchangeRateRequest::new(Currency::CLF, Some(Currency::CLP), Some(Date::new(2022, 1, 1)));
        let fx2 = model.gen_fx_data(&request).unwrap();

        let genereation_method = ExchangeGenerationMethod::Triangulation(Triangulation::new(
            Currency::CLP,
            Date::new(2022, 1, 1),
            Date::new(2022, 1, 1),
        ));
        let request = ExchangeRateRequest::new_with_method(Currency::USD, Some(Currency::CLF), Some(genereation_method));
        let fx3 = model.gen_fx_data(&request).unwrap();

        assert!((fx1 / fx2 - fx3).abs() < 1e-6);
        Ok(())
    }

    #[test]
    fn test_model_fx_with_triangulation_2() -> Result<()> {
        let market_store = create_marketstore().unwrap();
        let model = SimpleModel::new(&market_store);

        let request = ExchangeRateRequest::new(Currency::USD, Some(Currency::CLP), Some(Date::new(2022, 1, 1)));
        let fx1 = model.gen_fx_data(&request).unwrap();

        let request = ExchangeRateRequest::new(Currency::CLF, Some(Currency::CLP), Some(Date::new(2022, 1, 1) + 1));
        let fx2 = model.gen_fx_data(&request).unwrap();

        let genereation_method = ExchangeGenerationMethod::Triangulation(Triangulation::new(
            Currency::CLP,
            Date::new(2022, 1, 1),
            Date::new(2022, 1, 1) + 1,
        ));
        let request = ExchangeRateRequest::new_with_method(Currency::USD, Some(Currency::CLF), Some(genereation_method));
        let fx3 = model.gen_fx_data(&request).unwrap();
        assert!((fx1 / fx2 - fx3).abs() < 1e-6);

        let request = ExchangeRateRequest::new(Currency::USD, Some(Currency::CLP), Some(Date::new(2022, 1, 1) + 1));
        let fx1 = model.gen_fx_data(&request).unwrap();

        let request = ExchangeRateRequest::new(Currency::CLF, Some(Currency::CLP), Some(Date::new(2022, 1, 1)));
        let fx2 = model.gen_fx_data(&request).unwrap();

        let genereation_method = ExchangeGenerationMethod::Triangulation(Triangulation::new(
            Currency::CLP,
            Date::new(2022, 1, 1) + 1,
            Date::new(2022, 1, 1),
        ));
        let request = ExchangeRateRequest::new_with_method(Currency::USD, Some(Currency::CLF), Some(genereation_method));
        let fx3 = model.gen_fx_data(&request).unwrap();
        assert!((fx1 / fx2 - fx3).abs() < 1e-6);

        Ok(())
    }

    #[test]
    fn test_model_fx_with_triangulation_3() -> Result<()> {
        let market_store = create_marketstore().unwrap();
        let model = SimpleModel::new(&market_store);

        let request = ExchangeRateRequest::new(Currency::USD, Some(Currency::CLP), Some(Date::new(2020, 1, 1)));
        let fx1 = model.gen_fx_data(&request).unwrap();

        let request = ExchangeRateRequest::new(Currency::CLF, Some(Currency::CLP), Some(Date::new(2020, 1, 1) + 1));
        let fx2 = model.gen_fx_data(&request).unwrap();

        let genereation_method = ExchangeGenerationMethod::Triangulation(Triangulation::new(
            Currency::CLP,
            Date::new(2020, 1, 1),
            Date::new(2020, 1, 1) + 1,
        ));
        let request = ExchangeRateRequest::new_with_method(Currency::USD, Some(Currency::CLF), Some(genereation_method));
        let fx3 = model.gen_fx_data(&request).unwrap();
        assert!((fx1 / fx2 - fx3).abs() < 1e-6);

        let genereation_method = ExchangeGenerationMethod::Triangulation(Triangulation::new(
            Currency::CLP,
            Date::new(2020, 1, 1),
            Date::new(2020, 1, 1) - 1,
        ));
        let request = ExchangeRateRequest::new_with_method(Currency::USD, Some(Currency::CLF), Some(genereation_method));
        let fx3 = model.gen_fx_data(&request).unwrap();
        assert!((34_500.0 / 800.0 - fx3).abs() < 1e-6);

        let genereation_method = ExchangeGenerationMethod::Triangulation(Triangulation::new(
            Currency::CLP,
            Date::new(2020, 1, 1),
            Date::new(2020, 1, 1) - 2,
        ));
        let request = ExchangeRateRequest::new_with_method(Currency::USD, Some(Currency::CLF), Some(genereation_method));
        let fx3 = model.gen_fx_data(&request).unwrap();
        assert!((34_000.0 / 800.0 - fx3).abs() < 1e-6);

        let genereation_method = ExchangeGenerationMethod::Triangulation(Triangulation::new(
            Currency::CLP,
            Date::new(2020, 1, 1) - 1,
            Date::new(2020, 1, 1) - 2,
        ));
        let request = ExchangeRateRequest::new_with_method(Currency::USD, Some(Currency::CLF), Some(genereation_method));
        let fx3 = model.gen_fx_data(&request).unwrap();
        assert!((34_000.0 / 799.0 - fx3).abs() < 1e-6);
        Ok(())
    }

    #[test]
    fn test_model_fx_with_single_date() -> Result<()> {
        let market_store = create_marketstore().unwrap();
        let model = SimpleModel::new(&market_store);
        let method = ExchangeGenerationMethod::SingleDate(SingleDate::new(Date::new(2020, 1, 1)));
        let request = ExchangeRateRequest::new_with_method(Currency::USD, Some(Currency::CLF), Some(method));
        let fx1 = model.gen_fx_data(&request).unwrap();
        assert!(35_000.0 / 800.0 - fx1 < 1e-6);

        let method = ExchangeGenerationMethod::SingleDate(SingleDate::new(Date::new(2020, 1, 1) - 1));
        let request = ExchangeRateRequest::new_with_method(Currency::USD, Some(Currency::CLF), Some(method));
        let fx2 = model.gen_fx_data(&request);
        assert!(fx2.is_err());

        Ok(())
    }

    #[test]
    fn test_model_fx_with_window() -> Result<()> {
        let market_store = create_marketstore().unwrap();
        let model = SimpleModel::new(&market_store);

        let method = ExchangeGenerationMethod::DateWindow(DateWindow::new(vec![
            Date::new(2020, 1, 1),
            Date::new(2020, 1, 1) - 1,
            Date::new(2020, 1, 1) - 2,
            Date::new(2020, 1, 1) - 3,
        ]));

        let request = ExchangeRateRequest::new_with_method(Currency::USD, Some(Currency::CLP), Some(method));
        let fx1 = model.gen_fx_data(&request).unwrap();

        println!("{}", fx1);
        assert!((1.0 / (800.0 - 6.0 / 4.0) - fx1).abs() < 1e-6);
        Ok(())
    }

    #[test]
    fn test_model_fx_with_window_2() -> Result<()> {
        let market_store = create_marketstore().unwrap();
        let model = SimpleModel::new(&market_store);

        let method = ExchangeGenerationMethod::DateWindow(DateWindow::new(vec![
            Date::new(2020, 1, 1),
            Date::new(2020, 1, 1) - 1,
            Date::new(2020, 1, 1) - 2,
            Date::new(2020, 1, 1) - 3,
            Date::new(2020, 1, 1) - 100,
        ]));

        let request = ExchangeRateRequest::new_with_method(Currency::USD, Some(Currency::CLP), Some(method));
        let fx1 = model.gen_fx_data(&request);

        assert!(fx1.is_err());
        Ok(())
    }

    #[test]
    fn test_model_cache() -> Result<()> {
        let market_store = create_marketstore()?;
        let model = SimpleModel::new(&market_store);

        let request = ExchangeRateRequest::new(Currency::USD, Some(Currency::CLP), Some(Date::new(2020, 1, 1)));
        let fx1 = model.gen_fx_data(&request).unwrap();

        let fx_cache = model.fx_cache();
        let fx_cache = fx_cache.read().unwrap();
        assert!(fx_cache.contains_key(&request));
        assert!((fx1 - fx_cache.get(&request).copied().unwrap()).abs() < 1e-6);
        Ok(())
    }

    #[test]
    fn test_model_cache_clear() -> Result<()> {
        let market_store = create_marketstore()?;
        let model = SimpleModel::new(&market_store);

        let request = ExchangeRateRequest::new(Currency::USD, Some(Currency::CLP), Some(Date::new(2020, 1, 1)));
        let _ = model.gen_fx_data(&request).unwrap();
        model.clear_cache();
        let fx_cache = model.fx_cache();
        let fx_cache = fx_cache.read().unwrap();
        assert!(!fx_cache.contains_key(&request));
        Ok(())
    }

    // --- MarketDataProvider integration tests ---

    #[test]
    fn test_simple_model_accepts_dyn_provider() -> Result<()> {
        // Verifies that SimpleModel::new accepts &dyn MarketDataProvider explicitly,
        // not just &MarketStore. This is the key regression test for the refactor.
        let market_store = create_marketstore()?;
        let provider: &dyn crate::core::marketdataprovider::MarketDataProvider = &market_store;
        let model = SimpleModel::new(provider);
        assert_eq!(model.reference_date(), market_store.reference_date());
        Ok(())
    }

    #[test]
    fn test_simple_model_reference_date_delegates_to_provider() -> Result<()> {
        let market_store = create_marketstore()?;
        let model = SimpleModel::new(&market_store);
        assert_eq!(model.reference_date(), Date::new(2020, 1, 1));
        Ok(())
    }

    #[test]
    fn test_simple_model_df_cache_hit() -> Result<()> {
        let market_store = create_marketstore()?;
        let model = SimpleModel::new(&market_store);
        let date = Date::new(2021, 1, 1);
        let req = DiscountFactorRequest::new(0, date);

        let df1 = model.gen_df_data(&req)?;
        // Second call should hit cache and return same value
        let df2 = model.gen_df_data(&req)?;
        assert_eq!(df1, df2);

        let cache = model.discount_factors_cache().read().unwrap();
        assert!(cache.contains_key(&req));
        Ok(())
    }

    #[test]
    fn test_simple_model_fwd_cache_hit() -> Result<()> {
        use crate::{
            rates::enums::Compounding,
            time::daycounter::DayCounter,
        };
        let market_store = create_marketstore()?;
        let model = SimpleModel::new(&market_store);
        let start = Date::new(2021, 1, 1);
        let end = Date::new(2022, 1, 1);
        let req = ForwardRateRequest::new(
            0, start, end,
            Compounding::Simple,
            Frequency::Annual,
            DayCounter::Actual360,
        );

        let fwd1 = model.gen_fwd_data(&req)?;
        let fwd2 = model.gen_fwd_data(&req)?;
        assert_eq!(fwd1, fwd2);

        let cache = model.forward_rates_cache().read().unwrap();
        assert!(cache.contains_key(&req));
        Ok(())
    }

    #[test]
    fn test_simple_model_fx_cache_hit() -> Result<()> {
        let market_store = create_marketstore()?;
        let model = SimpleModel::new(&market_store);
        let req = ExchangeRateRequest::new(Currency::USD, Some(Currency::CLP), Some(Date::new(2021, 1, 1)));

        let fx1 = model.gen_fx_data(&req)?;
        let fx2 = model.gen_fx_data(&req)?;
        assert_eq!(fx1, fx2);

        let cache = model.fx_cache().read().unwrap();
        assert!(cache.contains_key(&req));
        Ok(())
    }

    #[test]
    fn test_simple_model_clear_cache_removes_all_entries() -> Result<()> {
        let market_store = create_marketstore()?;
        let model = SimpleModel::new(&market_store);

        // Populate all three caches
        let df_req = DiscountFactorRequest::new(0, Date::new(2021, 1, 1));
        let fx_req = ExchangeRateRequest::new(Currency::USD, Some(Currency::CLP), Some(Date::new(2021, 1, 1)));
        let _ = model.gen_df_data(&df_req)?;
        let _ = model.gen_fx_data(&fx_req)?;

        model.clear_cache();

        assert!(model.discount_factors_cache().read().unwrap().is_empty());
        assert!(model.forward_rates_cache().read().unwrap().is_empty());
        assert!(model.fx_cache().read().unwrap().is_empty());
        Ok(())
    }

    #[test]
    fn test_simple_model_df_before_reference_date_returns_zero() -> Result<()> {
        let market_store = create_marketstore()?;
        let model = SimpleModel::new(&market_store);
        let past = Date::new(2019, 1, 1);
        let req = DiscountFactorRequest::new(0, past);
        assert_eq!(model.gen_df_data(&req)?, 0.0);
        Ok(())
    }

    #[test]
    fn test_simple_model_df_at_reference_date_returns_one() -> Result<()> {
        let market_store = create_marketstore()?;
        let model = SimpleModel::new(&market_store);
        let req = DiscountFactorRequest::new(0, market_store.reference_date());
        assert!((model.gen_df_data(&req)? - 1.0).abs() < 1e-12);
        Ok(())
    }
}
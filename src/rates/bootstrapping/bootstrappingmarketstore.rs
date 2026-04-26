use std::{
    collections::{HashMap, HashSet, VecDeque},
    fmt::Display,
    sync::{Arc, Mutex, RwLock},
};

use crate::{
    core::{
        marketstore::MarketStore,
        meta::{DiscountFactorRequest, ExchangeRateRequest, ForwardRateRequest},
    },
    currencies::{
        enums::Currency, exchangerategeneration::ExchangeGenerationMethod,
        exchangeratestore::ExchangeRateStore,
    },
    math::interpolation::enums::Interpolator,
    models::traits::Model,
    rates::{
        enums::Compounding,
        indexstore::IndexStore,
        interestrate::{InterestRate, RateDefinition},
        interestrateindex::overnightindex::OvernightIndex,
        traits::{HasReferenceDate, YieldProvider},
        yieldtermstructure::discounttermstructure::DiscountTermStructure,
    },
    time::{date::Date, daycounter::DayCounter, enums::Frequency},
    utils::errors::{AtlasError, Result},
};

/// # BootstrappingMarketStore
/// BootstrappingMarketStore is a market store used during the bootstrapping process.
/// It holds the reference date, local currency, curves map, currency curves map, and exchange rates map.
/// It provides methods to add curves, get discount factors, forward rates, and exchange rates.
/// ## Fields
/// * `reference_date` - The reference date of the market store
/// * `local_currency` - The local currency of the market store
/// * `curves_map` - A map of curves indexed by their IDs
/// * `currency_curve` - A map of curves used por currency projections if is needed
/// * `exchange_rate_map` - A map of exchange rates between currencies
/// * `exchange_rate_cache` - A cache for exchange rates to avoid recomputation
#[derive(Clone)]
pub struct BootstrappingMarketStore {
    reference_date: Date,
    local_currency: Currency,
    curves_map: HashMap<usize, BootstrappingCurve>,
    currency_curve: HashMap<Currency, usize>,
    exchange_rate_map: HashMap<(Currency, Currency), (Date, f64)>,
    discounted_exchange_rate_map: HashMap<(Currency, Currency), f64>,
    discounted_exchange_rate_cache: Arc<Mutex<HashMap<(Currency, Currency), f64>>>,
}

impl BootstrappingMarketStore {
    pub fn new(reference_date: Date, local_currency: Currency) -> BootstrappingMarketStore {
        BootstrappingMarketStore {
            reference_date,
            local_currency,
            curves_map: HashMap::new(),
            currency_curve: HashMap::new(),
            exchange_rate_map: HashMap::new(),
            discounted_exchange_rate_map: HashMap::new(),
            discounted_exchange_rate_cache: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn reference_date(&self) -> Date {
        self.reference_date
    }

    pub fn local_currency(&self) -> Currency {
        self.local_currency
    }

    pub fn discounted_exchange_rate_map(&self) -> &HashMap<(Currency, Currency), f64> {
        &self.discounted_exchange_rate_map
    }

    pub fn exchange_rate_map(&self) -> &HashMap<(Currency, Currency), (Date, f64)> {
        &self.exchange_rate_map
    }

    pub fn add_currency_curve(&mut self, currency: Currency, fx_curve: usize) {
        self.currency_curve.insert(currency, fx_curve);
    }

    pub fn get_curve(&self, id: usize) -> Result<&BootstrappingCurve> {
        self.curves_map
            .get(&id)
            .ok_or(AtlasError::NotFoundErr(format!(
                "Curve with id {} not found",
                id
            )))
    }

    pub fn get_currency_curve(&self, currency: Currency) -> Result<usize> {
        self.currency_curve
            .get(&currency)
            .cloned()
            .ok_or(AtlasError::NotFoundErr(format!(
                "Currency curve for currency {:?}",
                currency
            )))
    }

    pub fn add_discounted_exchange_rate(
        &mut self,
        currency1: Currency,
        currency2: Currency,
        rate: f64,
    ) {
        self.discounted_exchange_rate_map
            .insert((currency1, currency2), rate);
        self.exchange_rate_map
            .insert((currency1, currency2), (self.reference_date, rate));
    }

    pub fn add_exchange_rate(
        &mut self,
        currency1: Currency,
        currency2: Currency,
        rate: f64,
        date: Date,
    ) -> Result<()> {
        if date < self.reference_date {
            return Err(AtlasError::BootstrappingErr(format!(
                "Date exchange rate {} is before reference date {}",
                date, self.reference_date
            )));
        }
        self.exchange_rate_map
            .insert((currency1, currency2), (date, rate));
        Ok(())
    }

    pub fn get_discounted_exchange_rate_map(&self) -> &HashMap<(Currency, Currency), f64> {
        &self.discounted_exchange_rate_map
    }

    pub fn get_currency_curve_map(&self) -> &HashMap<Currency, usize> {
        &self.currency_curve
    }

    pub fn get_discounted_exchange_rate(
        &self,
        first_ccy: Currency,
        second_ccy: Currency,
    ) -> Result<f64> {
        let first_ccy = first_ccy;
        let second_ccy = second_ccy;

        if first_ccy == second_ccy {
            return Ok(1.0);
        }

        let cache_key = (first_ccy, second_ccy);
        if let Some(cached_rate) = self
            .discounted_exchange_rate_cache
            .lock()
            .unwrap()
            .get(&cache_key)
        {
            return Ok(*cached_rate);
        }

        let mut q: VecDeque<(Currency, f64)> = VecDeque::new();
        let mut visited: HashSet<Currency> = HashSet::new();
        q.push_back((first_ccy, 1.0));
        visited.insert(first_ccy);

        let mut mutable_cache = self.discounted_exchange_rate_cache.lock().unwrap();
        while let Some((current_ccy, rate)) = q.pop_front() {
            for (&(source, dest), &map_rate) in &self.discounted_exchange_rate_map {
                if source == current_ccy && !visited.contains(&dest) {
                    let new_rate = rate * map_rate;
                    if dest == second_ccy {
                        mutable_cache.insert((first_ccy, second_ccy), new_rate);
                        mutable_cache.insert((second_ccy, first_ccy), 1.0 / new_rate);
                        return Ok(new_rate);
                    }
                    visited.insert(dest);
                    q.push_back((dest, new_rate));
                } else if dest == current_ccy && !visited.contains(&source) {
                    let new_rate = rate / map_rate;
                    if source == second_ccy {
                        mutable_cache.insert((first_ccy, second_ccy), new_rate);
                        mutable_cache.insert((second_ccy, first_ccy), 1.0 / new_rate);
                        return Ok(new_rate);
                    }
                    visited.insert(source);
                    q.push_back((source, new_rate));
                }
            }
        }
        Err(AtlasError::NotFoundErr(format!(
            "No exchange rate found between {:?} and {:?}",
            first_ccy, second_ccy
        )))
    }

    pub fn currency_forescast_factor(
        &self,
        first_currency: Currency,
        second_currency: Currency,
        date: Date,
    ) -> Result<f64> {
        if first_currency == second_currency {
            return Ok(1.0);
        }
        if date == self.reference_date {
            return Ok(1.0);
        }
        let first_id = self.get_currency_curve(first_currency)?;
        let second_id = self.get_currency_curve(second_currency)?;

        let first_curve = self
            .curves_map
            .get(&first_id)
            .ok_or(AtlasError::BootstrappingErr(format!(
                "Curve with id {} not found",
                first_id
            )))?;

        let second_curve = self
            .curves_map
            .get(&second_id)
            .ok_or(AtlasError::BootstrappingErr(format!(
                "Curve with id {} not found",
                first_id
            )))?;

        let first_df = first_curve.discount_factor(date)?;
        let second_df = second_curve.discount_factor(date)?;

        Ok(second_df / first_df)
    }
}

impl BootstrappingMarketStore {
    pub fn add_curve(&mut self, id: usize, currency: Currency) -> Result<()> {
        if self.curves_map.contains_key(&id) {
            return Err(AtlasError::BootstrappingErr(format!(
                "Curve with id {} already exists",
                id
            )));
        }
        let curve = BootstrappingCurve::new(self.reference_date, id, currency);
        self.curves_map.insert(id, curve);
        Ok(())
    }

    pub fn add_curve_with_name(
        &mut self,
        id: usize,
        currency: Currency,
        name: String,
    ) -> Result<()> {
        if self.curves_map.contains_key(&id) {
            return Err(AtlasError::BootstrappingErr(format!(
                "Curve with id {} already exists",
                id
            )));
        }
        let mut curve = BootstrappingCurve::new(self.reference_date, id, currency);
        curve.set_name(name);
        self.curves_map.insert(id, curve);
        Ok(())
    }

    pub fn add_curve_with_details(
        &mut self,
        id: usize,
        currency: Currency,
        name: String,
        day_counter: Option<DayCounter>,
        interpolator: Option<Interpolator>,
        enable_extrapolation: Option<bool>,
        first_pillar_interpolator_inherited: Option<bool>,
    ) -> Result<()> {
        if self.curves_map.contains_key(&id) {
            return Err(AtlasError::BootstrappingErr(format!(
                "Curve with id {} already exists",
                id
            )));
        }
        let mut curve = BootstrappingCurve::new(self.reference_date, id, currency);
        curve.set_name(name);
        match day_counter {
            Some(day_counter) => curve.set_day_counter(day_counter),
            None => {}
        }
        match interpolator {
            Some(interpolator) => curve.set_interpolator(interpolator),
            None => {}
        }
        match enable_extrapolation {
            Some(enable_extrapolation) => curve.set_enable_extrapolation(enable_extrapolation),
            None => {}
        }
        match first_pillar_interpolator_inherited {
            Some(first_pillar_interpolator_inherited) => {
                curve.set_first_pillar_interpolator_inherited(first_pillar_interpolator_inherited)
            }
            None => {}
        }
        self.curves_map.insert(id, curve);
        Ok(())
    }

    pub fn curves_map(&self) -> &HashMap<usize, BootstrappingCurve> {
        &self.curves_map
    }

    pub fn curves_map_mut(&mut self) -> &mut HashMap<usize, BootstrappingCurve> {
        &mut self.curves_map
    }

    pub fn update_discounted_exchange_rates(&mut self) -> Result<()> {
        let mut new_discounted_exchange_rate_map = HashMap::new();
        {
            for (&(first_ccy, second_ccy), &(date, rate)) in &self.exchange_rate_map {
                let currency_forescast_factor =
                    self.currency_forescast_factor(first_ccy, second_ccy, date)?;
                let new_rate = rate / currency_forescast_factor;
                new_discounted_exchange_rate_map.insert((first_ccy, second_ccy), new_rate);
            }
        }
        //update discounted exchange rate map and clear cache
        self.discounted_exchange_rate_map = new_discounted_exchange_rate_map;
        self.discounted_exchange_rate_cache.lock().unwrap().clear();
        Ok(())
    }

    pub fn set_discount_factors(&mut self, id: usize, discount_factors: Vec<f64>) -> Result<()> {
        self.curves_map
            .get_mut(&id)
            .ok_or(AtlasError::NotFoundErr(format!(
                "Curve with id {} not found",
                id
            )))?
            .set_discount_factors(discount_factors);
        Ok(())
    }

    pub fn update_discount_factors(
        &mut self,
        new_discount_factors: &[f64],
        order: &Vec<(usize, usize)>,
    ) -> Result<()> {
        if new_discount_factors.len() != order.len() {
            return Err(AtlasError::BootstrappingErr(format!(
                "Number of new discount factors ({}) does not match the number indexes ({})",
                new_discount_factors.len(),
                order.len()
            )));
        }

        let curves_map = self.curves_map_mut();
        for ((curve_id, element_id), &new_df) in order.iter().zip(new_discount_factors.iter()) {
            let curve = curves_map.get_mut(curve_id).ok_or_else(|| {
                AtlasError::BootstrappingErr(format!("Curve with id {} not found", curve_id))
            })?;
            let discount_factors = curve.discount_factors_mut();
            if let Some(df) = discount_factors.get_mut(*element_id) {
                *df = new_df;
            } else {
                return Err(AtlasError::BootstrappingErr(format!(
                    "Index {} out of bounds for curve {}",
                    element_id, curve_id
                )));
            }
        }
        self.update_discounted_exchange_rates()?;
        Ok(())
    }

    pub fn add_delta_to_discount_factors(
        &mut self,
        delta_discount_factors: &[f64],
        order: &Vec<(usize, usize)>,
    ) -> Result<()> {
        if delta_discount_factors.len() != order.len() {
            return Err(AtlasError::BootstrappingErr(format!(
                "Number of new discount factors ({}) does not match the number indexes ({})",
                delta_discount_factors.len(),
                order.len()
            )));
        }

        let curves_map = self.curves_map_mut();
        for ((curve_id, element_id), &delta_df) in order.iter().zip(delta_discount_factors.iter()) {
            let curve = curves_map.get_mut(curve_id).ok_or_else(|| {
                AtlasError::BootstrappingErr(format!("Curve with id {} not found", curve_id))
            })?;
            let discount_factors = curve.discount_factors_mut();
            if let Some(df) = discount_factors.get_mut(*element_id) {
                *df += delta_df;
            } else {
                return Err(AtlasError::BootstrappingErr(format!(
                    "Index {} out of bounds for curve {}",
                    element_id, curve_id
                )));
            }
        }
        self.update_discounted_exchange_rates()?;
        Ok(())
    }
}

/// Convert BootstrappingMarketStore to MarketStore
/// This implementation allows converting a BootstrappingMarketStore into a MarketStore.
impl TryFrom<&BootstrappingMarketStore> for MarketStore {
    type Error = AtlasError;

    fn try_from(value: &BootstrappingMarketStore) -> Result<MarketStore> {
        let ref_date = value.reference_date();
        let local_currency = value.local_currency();

        // Create a new ExchangeRateStore with the bootstrapping exchange rates
        let bootstrapping_exchange_rate_map = value.get_discounted_exchange_rate_map().clone();
        let mut new_exchange_rate_store = ExchangeRateStore::new(ref_date);
        new_exchange_rate_store.set_exchange_rates(bootstrapping_exchange_rate_map)?;

        // Create a new IndexStore with the bootstrapping currency curves
        let bootstrapping_currency_curve_map = value.get_currency_curve_map().clone();
        let mut new_index_store = IndexStore::new(ref_date);
        new_index_store.set_currency_curves(bootstrapping_currency_curve_map)?;

        let bootstrapping_curves_map = value.curves_map();
        for (id, curve) in bootstrapping_curves_map {
            let dates = curve.dates().clone();
            let discount_factors = curve.discount_factors().clone();
            let day_counter = curve.day_counter().clone();
            let interpolator = curve.interpolator().clone();
            let enable_extrapolation = curve.enable_extrapolation();
            let currency = curve.currency();

            let discount_term_structure = Arc::new(
                DiscountTermStructure::new(
                    dates,
                    discount_factors,
                    day_counter,
                    interpolator,
                    enable_extrapolation,
                )
                .unwrap(),
            );

            let rete_definition = RateDefinition::default();
            let index = OvernightIndex::new(ref_date)
                .with_currency(Some(currency))
                .with_rate_definition(rete_definition)
                .with_term_structure(discount_term_structure)
                .with_name(Some(
                    curve
                        .name()
                        .cloned()
                        .unwrap_or_else(|| format!("Bootstrapping Curve {}", id)),
                ));
            new_index_store.add_index(*id, Arc::new(RwLock::new(index)))?;
        }

        let mut market_store = MarketStore::new(ref_date, local_currency);
        market_store.set_exchange_rate_store(new_exchange_rate_store)?;
        market_store.set_index_store(new_index_store)?;

        Ok(market_store)
    }
}

use colored::*;
impl Display for BootstrappingMarketStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "\n")?;
        writeln!(
            f,
            "{}",
            "=====================================".blue().bold()
        )?;
        writeln!(
            f,
            "{}",
            "Bootstrapping Market Store:".bold().underline().blue()
        )?;
        writeln!(f, "{} {}", "Reference Date:".yellow(), self.reference_date)?;
        writeln!(f, "{} {}", "Local Currency:".yellow(), self.local_currency)?;

        writeln!(f, "{}", "Exchange Rates:".bold().green())?;
        for ((ccy1, ccy2), rate) in &self.discounted_exchange_rate_map {
            writeln!(f, "  {} {}-{}: {:.6}", "Rate:".cyan(), ccy1, ccy2, rate)?;
        }

        writeln!(f, "{}", "Curves:".bold().green())?;
        let mut curve_ids: Vec<usize> = self.curves_map.keys().cloned().collect();
        curve_ids.sort();
        for id in curve_ids {
            let curve = &self.curves_map[&id];
            let name = curve
                .name()
                .map(|n| format!(" ({})", n))
                .unwrap_or_default();
            writeln!(
                f,
                "{} {}{}, {} {}",
                "  Curve ID:".cyan(),
                id,
                name,
                "Currency:".cyan(),
                curve.currency()
            )?;
            curve
                .dates()
                .iter()
                .zip(curve.discount_factors().iter())
                .for_each(|(date, df)| {
                    writeln!(
                        f,
                        "    {} {}, {} {:.6}, {} {:.8}",
                        "Date:".magenta(),
                        date,
                        "Tenor:".magenta(),
                        curve
                            .day_counter()
                            .year_fraction(curve.reference_date(), *date),
                        "DF:".magenta(),
                        df
                    )
                    .unwrap();
                });
        }
        writeln!(
            f,
            "{}",
            "=====================================".blue().bold()
        )
    }
}

/// # BootstrappingCurve
/// Represents a simple representation of a curve constructed during the bootstrapping process.
/// It holds the reference date, id, currency, dates, year fractions, discount factors, and other related data.
/// It implements the `HasReferenceDate` and `YieldProvider` traits to provide discount factors and forward rates.
///
/// ## Fields
/// * `reference_date` - The reference date of the curve
/// * `id` - The unique identifier of the curve
/// * `currency` - The currency of the curve
/// * `dates` - The dates of the curve
/// * `year_fractions` - The year fractions corresponding to the dates
/// * `discount_factors` - The discount factors corresponding to the dates
/// * `related_instrument_index` - The index of the discount factors for each date
/// * `day_counter` - The day counter used for calculating year fractions
/// * `interpolator` - The interpolator used for calculating discount factors
/// * `enable_extrapolation` - Whether to enable extrapolation for the interpolator
#[derive(Clone)]
pub struct BootstrappingCurve {
    reference_date: Date,
    id: usize,
    name: Option<String>,
    currency: Currency,
    dates: Vec<Date>,
    year_fractions: Vec<f64>,
    discount_factors: Vec<f64>,
    related_instrument_index: Vec<Option<usize>>,
    day_counter: DayCounter,
    interpolator: Interpolator,
    enable_extrapolation: bool,
    first_pillar_interpolator_inherited: bool,
}

impl BootstrappingCurve {
    pub fn new(reference_date: Date, id: usize, currency: Currency) -> Self {
        BootstrappingCurve {
            reference_date,
            id,
            name: None,
            currency,
            dates: vec![reference_date],
            year_fractions: vec![0.0], // Start with 0.0 for the reference date
            discount_factors: vec![1.0], // Start with 1.0 for the reference date
            related_instrument_index: vec![None], // Index for the reference date
            day_counter: DayCounter::Actual360, // Default day counter
            interpolator: Interpolator::LogLinear, // Default interpolator
            enable_extrapolation: true, // Default to true
            first_pillar_interpolator_inherited: true,
        }
    }

    pub fn id(&self) -> usize {
        self.id
    }

    pub fn name(&self) -> Option<&String> {
        self.name.as_ref()
    }

    pub fn currency(&self) -> Currency {
        self.currency
    }

    pub fn dates(&self) -> &Vec<Date> {
        &self.dates
    }

    pub fn year_fractions(&self) -> &Vec<f64> {
        &self.year_fractions
    }

    pub fn discount_factors(&self) -> &Vec<f64> {
        &self.discount_factors
    }

    pub fn discount_factors_mut(&mut self) -> &mut Vec<f64> {
        &mut self.discount_factors
    }

    pub fn related_instrument_index(&self) -> &Vec<Option<usize>> {
        &self.related_instrument_index
    }

    pub fn day_counter(&self) -> &DayCounter {
        &self.day_counter
    }

    pub fn interpolator(&self) -> &Interpolator {
        &self.interpolator
    }

    pub fn enable_extrapolation(&self) -> bool {
        self.enable_extrapolation
    }

    pub fn set_name(&mut self, name: String) {
        self.name = Some(name);
    }

    pub fn set_interpolator(&mut self, interpolator: Interpolator) {
        self.interpolator = interpolator;
    }

    pub fn set_day_counter(&mut self, day_counter: DayCounter) {
        self.day_counter = day_counter;
    }

    pub fn set_enable_extrapolation(&mut self, enable: bool) {
        self.enable_extrapolation = enable;
    }

    pub fn set_first_pillar_interpolator_inherited(&mut self, enable: bool) {
        self.first_pillar_interpolator_inherited = enable;
    }

    pub fn set_discount_factors(&mut self, discount_factors: Vec<f64>) {
        self.discount_factors = discount_factors;
    }

    pub fn add_date(&mut self, date: Date, related_instrument_index: usize) -> Result<()> {
        if date < self.reference_date {
            return Err(AtlasError::BootstrappingErr(
                "Date in bootstrapping curve must be after the reference date".to_string(),
            ));
        }

        let year_fraction = self.day_counter.year_fraction(self.reference_date, date);

        match self.dates.binary_search(&date) {
            Ok(_) => {
                return Err(AtlasError::BootstrappingErr(format!(
                    "Date {} already exists in bootstrapping curve",
                    date
                )));
            }
            Err(pos) => {
                self.dates.insert(pos, date);
                self.discount_factors.insert(pos, 1.0); // Initialize with a default value 1.0
                self.year_fractions.insert(pos, year_fraction);
                self.related_instrument_index
                    .insert(pos, Some(related_instrument_index));
            }
        }
        Ok(())
    }
}

impl HasReferenceDate for BootstrappingCurve {
    fn reference_date(&self) -> Date {
        self.reference_date
    }
}

impl YieldProvider for BootstrappingCurve {
    fn discount_factor(&self, date: Date) -> Result<f64> {
        if date < self.reference_date() {
            return Err(AtlasError::BootstrappingErr(format!(
                "Date {} needs to be greater than reference date {}",
                date,
                self.reference_date()
            )));
        }
        if date == self.reference_date() {
            return Ok(1.0);
        }

        let year_fraction = self
            .day_counter()
            .year_fraction(self.reference_date(), date);

        if !self.first_pillar_interpolator_inherited {
            // obtener segundo valor o devolver error si no existe
            let second_yf = self
                .year_fractions
                .get(1)
                .ok_or(AtlasError::BootstrappingErr(format!(
                    "Bootstrapping curve {} does have second point",
                    self.id
                )))?;
            if &year_fraction < second_yf {
                let discount_factor = self.interpolator.interpolate(
                    *second_yf,
                    &self.year_fractions,
                    &self.discount_factors,
                    true,
                )?;
                return Ok(discount_factor.powf(year_fraction / *second_yf));
            }
        }

        let discount_factor = self.interpolator.interpolate(
            year_fraction,
            &self.year_fractions,
            &self.discount_factors,
            true,
        )?;
        return Ok(discount_factor);
    }

    fn discount_factor_between_dates(&self, start_date: Date, end_date: Date) -> Result<f64> {
        let discount_factor_to_star = self.discount_factor(start_date)?;
        let discount_factor_to_end = self.discount_factor(end_date)?;

        let comp_factor = discount_factor_to_end / discount_factor_to_star;
        return Ok(comp_factor);
    }

    fn forward_rate(
        &self,
        start_date: Date,
        end_date: Date,
        comp: Compounding,
        freq: Frequency,
        day_counter: DayCounter,
    ) -> Result<f64> {
        let discount_factor_to_star = self.discount_factor(start_date)?;
        let discount_factor_to_end = self.discount_factor(end_date)?;

        let comp_factor = discount_factor_to_star / discount_factor_to_end;
        let yf = self.day_counter().year_fraction(start_date, end_date);

        if comp_factor <= 0.0 {
            return Ok(0.0);
        }

        return Ok(implied_rate(comp_factor, day_counter, comp, freq, yf)?.rate());
    }
}

fn implied_rate(
    compound: f64,
    result_dc: DayCounter,
    comp: Compounding,
    freq: Frequency,
    t: f64,
) -> Result<InterestRate> {
    let r: f64;
    let f = freq as i64 as f64;
    if compound == 1.0 {
        if t < 0.0 {
            return Err(AtlasError::InvalidValueErr(
                "Non-negative time required".to_string(),
            ));
        }
        r = 0.0;
    } else {
        if t <= 0.0 {
            return Err(AtlasError::InvalidValueErr(
                "Positive time required".to_string(),
            ));
        }
        match comp {
            Compounding::Simple => r = (compound - 1.0) / t,
            Compounding::Compounded => r = (compound.powf(1.0 / (f * t)) - 1.0) * f,
            Compounding::Continuous => r = (compound).ln() / t,
            Compounding::SimpleThenCompounded => {
                if t <= 1.0 / f {
                    r = (compound - 1.0) / t
                } else {
                    r = (compound.powf(1.0 / (f * t)) - 1.0) * f
                }
            }
            Compounding::CompoundedThenSimple => {
                if t > 1.0 / f {
                    r = (compound - 1.0) / t
                } else {
                    r = (compound.powf(1.0 / (f * t)) - 1.0) * f
                }
            }
        }
    }
    return Ok(InterestRate::new(r, comp, freq, result_dc));
}

/// # BootstrappingModel
/// BootstrappingModel is a model that uses the BootstrappingMarketStore to provide discount factors, forward rates, and exchange rates.
#[derive(Clone)]
pub struct BootstrappingModel<'a> {
    market_store: &'a BootstrappingMarketStore,
    discount_factors_cache: Arc<RwLock<HashMap<DiscountFactorRequest, f64>>>,
    forward_rates_cache: Arc<RwLock<HashMap<ForwardRateRequest, f64>>>,
    fx_cache: Arc<RwLock<HashMap<ExchangeRateRequest, f64>>>,
}

impl<'a> BootstrappingModel<'a> {
    pub fn new(market_store: &'a BootstrappingMarketStore) -> BootstrappingModel<'a> {
        BootstrappingModel {
            market_store,
            discount_factors_cache: Arc::new(RwLock::new(HashMap::new())),
            forward_rates_cache: Arc::new(RwLock::new(HashMap::new())),
            fx_cache: Arc::new(RwLock::new(HashMap::new())),
        }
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

impl<'a> Model for BootstrappingModel<'a> {
    fn reference_date(&self) -> Date {
        self.market_store.reference_date()
    }

    fn gen_df_data(&self, df_request: &DiscountFactorRequest) -> Result<f64> {
        // 1.- Check cache and return if hit
        if let Some(hit) = {
            self.discount_factors_cache
                .read()
                .map_err(|_| AtlasError::PoisonedCacheErr("discount_factors_cache".to_string()))?
                .get(df_request)
                .copied()
        } {
            return Ok(hit);
        }

        // 2.- no cache hit, gen data
        let date = df_request.date();
        let ref_date = self.market_store.reference_date();

        let computed = if ref_date > date {
            0.0
        } else if ref_date == date {
            1.0
        } else {
            let id = df_request.provider_id();
            let curve =
                self.market_store
                    .curves_map()
                    .get(&id)
                    .ok_or(AtlasError::BootstrappingErr(format!(
                        "Curve with id {} not found in bootstrapping market store",
                        id
                    )))?;
            let df = curve.discount_factor(date)?;

            let currency_forescast_factor = match df_request.discount_currency() {
                Some(currency) => {
                    self.market_store
                        .currency_forescast_factor(curve.currency(), currency, date)?
                }
                None => 1.0,
            };
            df * currency_forescast_factor
        };

        // 3.- Cache data
        let mut cache = self
            .discount_factors_cache
            .write()
            .map_err(|_| AtlasError::PoisonedCacheErr("discount_factors_cache".to_string()))?;
        let entry = cache.entry(df_request.clone()).or_insert(computed);
        Ok(*entry)
    }

    fn gen_fwd_data(&self, fwd: &ForwardRateRequest) -> Result<f64> {
        // 1.- Check cache and return if hit
        if let Some(hit) = {
            self.forward_rates_cache
                .read()
                .map_err(|_| AtlasError::PoisonedCacheErr("forward_rates_cache".to_string()))?
                .get(fwd)
                .copied()
        } {
            return Ok(hit);
        }

        // 2.- no cache hit, gen data
        let ref_date = self.market_store.reference_date();
        let computed = if fwd.end_date() <= ref_date {
            0.0
        } else {
            let id = fwd.provider_id();
            let fwd_rate_provider =
                self.market_store
                    .curves_map()
                    .get(&id)
                    .ok_or(AtlasError::BootstrappingErr(format!(
                        "Curve with id {} not found in bootstrapping market store",
                        id
                    )))?;
            fwd_rate_provider.forward_rate(
                fwd.start_date(),
                fwd.end_date(),
                fwd.compounding(),
                fwd.frequency(),
                fwd.day_counter(),
            )?
        };

        // 3.- Cache data
        let mut cache = self
            .forward_rates_cache
            .write()
            .map_err(|_| AtlasError::PoisonedCacheErr("forward_rates_cache".into()))?;
        let entry = cache.entry(fwd.clone()).or_insert(computed);
        Ok(*entry)
    }

    fn gen_fx_data(&self, fx: &ExchangeRateRequest) -> Result<f64> {
        // 1.- Check cache and return if hit
        if let Some(hit) = {
            self.fx_cache
                .read()
                .map_err(|_| AtlasError::PoisonedCacheErr("fx_cache".into()))?
                .get(fx)
                .copied()
        } {
            return Ok(hit);
        }

        let first_ccy = fx.first_currency();
        let second_ccy = fx
            .second_currency()
            .unwrap_or_else(|| self.market_store.local_currency());

        let computed = if first_ccy == second_ccy {
            1.0
        } else {
            let spot = self
                .market_store
                .get_discounted_exchange_rate(first_ccy, second_ccy)?;

            match fx.generation_method() {
                Some(method) => match method {
                    ExchangeGenerationMethod::SingleDate(single_date) => {
                        if single_date.date() > self.reference_date() {
                            let currency_forescast_factor =
                                self.market_store.currency_forescast_factor(
                                    first_ccy,
                                    second_ccy,
                                    single_date.date(),
                                )?;
                            spot * currency_forescast_factor
                        } else {
                            spot
                        }
                    }
                    ExchangeGenerationMethod::DateWindow(_date_window) => {
                        return Err(AtlasError::InvalidValueErr(
                            "Date window not implemented for bootstrapping".to_string(),
                        ));
                    }
                    ExchangeGenerationMethod::Triangulation(_triangulation) => {
                        return Err(AtlasError::InvalidValueErr(
                            "Triangulation not implemented for bootstrapping".to_string(),
                        ));
                    }
                },
                None => spot,
            }
        };
        let mut cache = self
            .fx_cache
            .write()
            .map_err(|_| AtlasError::PoisonedCacheErr("fx_cache".into()))?;
        let entry = cache.entry(fx.clone()).or_insert(computed);
        Ok(*entry)
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        core::marketstore::MarketStore,
        currencies::enums::Currency,
        rates::{
            bootstrapping::bootstrappingmarketstore::{
                BootstrappingCurve, BootstrappingMarketStore,
            },
            indexstore::ReadIndex,
            traits::{HasReferenceDate, YieldProvider},
        },
        time::date::Date,
        utils::errors::Result,
    };

    #[test]
    fn test_bootstrapping_curve_add_date() -> Result<()> {
        let ref_date = Date::new(2022, 1, 1);
        let mut curve = BootstrappingCurve::new(ref_date, 1, Currency::USD);
        let date1 = Date::new(2023, 1, 1);
        let date2 = Date::new(2023, 6, 1);
        let date3 = Date::new(2023, 2, 1);

        curve.add_date(date1, 0)?;
        curve.add_date(date2, 1)?;
        curve.add_date(date3, 2)?;

        assert_eq!(curve.dates, vec![ref_date, date1, date3, date2]);
        assert_eq!(curve.discount_factors, vec![1.0, 1.0, 1.0, 1.0]);
        assert_eq!(
            curve.related_instrument_index,
            vec![None, Some(0), Some(2), Some(1)]
        );

        Ok(())
    }

    #[test]
    fn test_new_bootstrapping_index_store() -> Result<()> {
        let ref_date = Date::new(2022, 1, 1);
        let store = BootstrappingMarketStore::new(ref_date, Currency::USD);
        assert_eq!(store.reference_date(), ref_date);
        assert!(store.curves_map.is_empty());
        assert!(store.currency_curve.is_empty());
        Ok(())
    }

    #[test]
    fn test_add_currency_curve() -> Result<()> {
        let ref_date = Date::new(2022, 1, 1);
        let mut store = BootstrappingMarketStore::new(ref_date, Currency::USD);
        store.add_currency_curve(Currency::USD, 1);
        assert_eq!(store.get_currency_curve(Currency::USD)?, 1);
        Ok(())
    }

    #[test]
    fn test_add_curve_at_index() -> Result<()> {
        let ref_date = Date::new(2022, 1, 1);
        let mut store = BootstrappingMarketStore::new(ref_date, Currency::USD);
        store.add_curve(1, Currency::USD)?;
        assert!(store.curves_map.contains_key(&1));
        assert_eq!(store.curves_map[&1].currency(), Currency::USD);
        Ok(())
    }

    #[test]
    fn test_add_curve_duplicate_id() {
        let ref_date = Date::new(2022, 1, 1);
        let mut store = BootstrappingMarketStore::new(ref_date, Currency::USD);
        store.add_curve(1, Currency::USD).unwrap();
        let result = store.add_curve(1, Currency::USD);
        assert!(result.is_err());
    }

    #[test]
    fn test_add_date_before_reference_date() {
        let ref_date = Date::new(2022, 1, 1);
        let mut curve = BootstrappingCurve::new(ref_date, 1, Currency::USD);
        let date = Date::new(2021, 12, 31);
        let result = curve.add_date(date, 0);
        assert!(result.is_err());
    }

    #[test]
    fn test_add_date_duplicate() {
        let ref_date = Date::new(2022, 1, 1);
        let mut curve = BootstrappingCurve::new(ref_date, 1, Currency::USD);
        let date = Date::new(2023, 1, 1);
        curve.add_date(date, 0).unwrap();
        let result = curve.add_date(date, 1);
        assert!(result.is_err());
    }

    #[test]
    fn test_discount_factor_reference_date() {
        let ref_date = Date::new(2022, 1, 1);
        let curve = BootstrappingCurve::new(ref_date, 1, Currency::USD);
        let df = curve.discount_factor(ref_date).unwrap();
        assert_eq!(df, 1.0);
    }

    #[test]
    fn test_discount_factor_before_reference_date() {
        let ref_date = Date::new(2022, 1, 1);
        let curve = BootstrappingCurve::new(ref_date, 1, Currency::USD);
        let date = Date::new(2021, 12, 31);
        let result = curve.discount_factor(date);
        assert!(result.is_err());
    }

    #[test]
    fn test_exchange_rate_same_currency() {
        let ref_date = Date::new(2022, 1, 1);
        let store = BootstrappingMarketStore::new(ref_date, Currency::USD);
        let rate = store
            .get_discounted_exchange_rate(Currency::USD, Currency::USD)
            .unwrap();
        assert_eq!(rate, 1.0);
    }

    #[test]
    fn test_exchange_rate_direct() {
        let ref_date = Date::new(2022, 1, 1);
        let mut store = BootstrappingMarketStore::new(ref_date, Currency::USD);
        store.add_discounted_exchange_rate(Currency::USD, Currency::EUR, 0.9);
        let rate = store
            .get_discounted_exchange_rate(Currency::USD, Currency::EUR)
            .unwrap();
        assert_eq!(rate, 0.9);
        let reverse_rate = store
            .get_discounted_exchange_rate(Currency::EUR, Currency::USD)
            .unwrap();
        assert!((reverse_rate - 1.0 / 0.9).abs() < 1e-12);
    }

    #[test]
    fn test_exchange_rate_indirect() {
        let ref_date = Date::new(2022, 1, 1);
        let mut store = BootstrappingMarketStore::new(ref_date, Currency::USD);
        store.add_discounted_exchange_rate(Currency::USD, Currency::EUR, 0.9);
        store.add_discounted_exchange_rate(Currency::EUR, Currency::GBP, 0.8);
        let rate = store
            .get_discounted_exchange_rate(Currency::USD, Currency::GBP)
            .unwrap();
        assert!((rate - 0.9 * 0.8).abs() < 1e-12);
    }

    #[test]
    fn test_exchange_rate_not_found() {
        let ref_date = Date::new(2022, 1, 1);
        let store = BootstrappingMarketStore::new(ref_date, Currency::USD);
        let result = store.get_discounted_exchange_rate(Currency::USD, Currency::EUR);
        assert!(result.is_err());
    }

    #[test]
    fn test_currency_forescast_factor_same_currency() {
        let ref_date = Date::new(2022, 1, 1);
        let store = BootstrappingMarketStore::new(ref_date, Currency::USD);
        let date = Date::new(2023, 1, 1);
        let factor = store
            .currency_forescast_factor(Currency::USD, Currency::USD, date)
            .unwrap();
        assert_eq!(factor, 1.0);
    }

    #[test]
    fn test_get_currency_curve_not_found() {
        let ref_date = Date::new(2022, 1, 1);
        let store = BootstrappingMarketStore::new(ref_date, Currency::USD);
        let result = store.get_currency_curve(Currency::EUR);
        assert!(result.is_err());
    }

    #[test]
    fn test_discount_factor_interpolation() {
        let ref_date = Date::new(2022, 1, 1);
        let mut curve = BootstrappingCurve::new(ref_date, 1, Currency::USD);
        let date1 = Date::new(2023, 1, 1);
        let date2 = Date::new(2024, 1, 1);
        curve.add_date(date1, 0).unwrap();
        curve.add_date(date2, 1).unwrap();
        curve.discount_factors_mut()[1] = 0.95;
        curve.discount_factors_mut()[2] = 0.90;
        let mid_date = Date::new(2023, 7, 2);
        let df = curve.discount_factor(mid_date).unwrap();
        assert!(df < 0.95 && df > 0.90);
    }

    #[test]
    fn test_forward_rate_simple() {
        let ref_date = Date::new(2022, 1, 1);
        let mut curve = BootstrappingCurve::new(ref_date, 1, Currency::USD);
        let date1 = Date::new(2023, 1, 1);
        let date2 = Date::new(2024, 1, 1);
        curve.add_date(date1, 0).unwrap();
        curve.add_date(date2, 1).unwrap();
        curve.discount_factors_mut()[1] = 0.95;
        curve.discount_factors_mut()[2] = 0.90;
        let fwd = curve
            .forward_rate(
                date1,
                date2,
                crate::rates::enums::Compounding::Simple,
                crate::time::enums::Frequency::Annual,
                crate::time::daycounter::DayCounter::Actual360,
            )
            .unwrap();
        assert!(fwd > 0.0);
    }

    #[test]
    fn test_exchange_rate_cache() {
        let ref_date = Date::new(2022, 1, 1);
        let mut store = BootstrappingMarketStore::new(ref_date, Currency::USD);
        store.add_discounted_exchange_rate(Currency::USD, Currency::EUR, 0.9);
        store.add_discounted_exchange_rate(Currency::EUR, Currency::GBP, 0.8);
        // First call populates cache
        let rate1 = store
            .get_discounted_exchange_rate(Currency::USD, Currency::GBP)
            .unwrap();
        // Remove from map to ensure cache is used
        store.discounted_exchange_rate_map.clear();
        let rate2 = store
            .get_discounted_exchange_rate(Currency::USD, Currency::GBP)
            .unwrap();
        assert!((rate1 - rate2).abs() < 1e-12);
    }

    #[test]
    fn test_currency_forescast_factor_error_on_missing_curve() {
        let ref_date = Date::new(2022, 1, 1);
        let store = BootstrappingMarketStore::new(ref_date, Currency::USD);
        let date = Date::new(2023, 1, 1);
        // No curves added
        let result = store.currency_forescast_factor(Currency::USD, Currency::EUR, date);
        assert!(result.is_err());
    }

    #[test]
    fn test_add_date_inserts_sorted() {
        let ref_date = Date::new(2022, 1, 1);
        let mut curve = BootstrappingCurve::new(ref_date, 1, Currency::USD);
        let date1 = Date::new(2023, 6, 1);
        let date2 = Date::new(2023, 1, 1);
        let date3 = Date::new(2024, 1, 1);
        curve.add_date(date1, 0).unwrap();
        curve.add_date(date2, 1).unwrap();
        curve.add_date(date3, 2).unwrap();
        assert_eq!(curve.dates, vec![ref_date, date2, date1, date3]);
    }

    #[test]
    fn test_try_from_bootstrapping_market_store() -> Result<()> {
        let ref_date = Date::new(2022, 1, 1);
        let local_currency = Currency::USD;
        let mut store = BootstrappingMarketStore::new(ref_date, local_currency);
        store.add_curve(1, Currency::USD)?;
        store.add_discounted_exchange_rate(Currency::USD, Currency::EUR, 0.9);

        let market_store: MarketStore = (&store).try_into()?;
        assert_eq!(market_store.reference_date(), ref_date);
        assert_eq!(market_store.local_currency(), local_currency);
        Ok(())
    }

    #[test]
    fn test_try_from_bootstrapping_market_store_2() -> Result<()> {
        let ref_date = Date::new(2022, 1, 1);
        let local_currency = Currency::USD;
        let mut store = BootstrappingMarketStore::new(ref_date, local_currency);
        store.add_curve(1, Currency::USD)?;
        store.add_discounted_exchange_rate(Currency::USD, Currency::EUR, 0.9);
        store.add_discounted_exchange_rate(Currency::EUR, Currency::GBP, 0.8);

        let market_store: MarketStore = (&store).try_into()?;
        assert_eq!(market_store.reference_date(), ref_date);
        assert_eq!(market_store.local_currency(), local_currency);

        let fx = market_store
            .exchange_rate_store()
            .get_exchange_rate(Currency::USD, Currency::EUR)
            .unwrap();

        assert!((fx - 0.9).abs() < 1e-12);
        let fx = market_store
            .exchange_rate_store()
            .get_exchange_rate(Currency::EUR, Currency::GBP)
            .unwrap();
        assert!((fx - 0.8).abs() < 1e-12);

        let binding = market_store.get_index(1)?;
        let curve = binding.read_index()?;
        assert_eq!(curve.currency().unwrap().unwrap(), Currency::USD);

        Ok(())
    }
}

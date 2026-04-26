use crate::{
    currencies::enums::Currency,
    rates::{
        enums::Compounding,
        interestrate::RateDefinition,
        traits::{HasReferenceDate, YieldProvider},
        yieldtermstructure::traits::YieldTermStructureTrait,
    },
    time::{
        date::Date, daycounter::DayCounter, enums::{Frequency, TimeUnit}, period::Period,
    },
    utils::errors::{AtlasError, Result},
};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, RwLock},
};

use super::fixingdata::{FixingHistory, FixingKind};

use super::traits::{
    AdvanceInterestRateIndexInTime, FixingProvider, HasName, HasTenor, HasTermStructure,
    InterestRateIndexTrait, OverCurrency, RelinkableTermStructure,
};

/// # IborIndex
/// Term rate index (e.g. LIBOR, EURIBOR, TAB) that stores directly observed rates.
///
/// Historical fixings are stored in an `Arc<FixingHistory>` — shared across all
/// advanced instances without copying. Projected fixings generated during
/// `advance_to_period` are stored separately so each simulation path owns its
/// own projection without mutating the shared history.
///
/// ## Fixing lookup
/// `fixing(date)` searches `projected_fixings` first, then `historical_fixings`.
/// Projected values always take priority over historical ones.
///
/// ## Advancing in time
/// `advance_to_period` generates projected fixings for every calendar day in
/// `[reference_date, reference_date + period]` from the curve, then advances
/// the curve. Cost is O(days) per advance.
///
/// ## Example
/// ```
/// use rustatlas::prelude::*;
/// let ref_date = Date::new(2021, 1, 1);
/// let tenor = Period::new(1, TimeUnit::Months);
/// let rate_definition = RateDefinition::new(DayCounter::Actual360, Compounding::Simple, Frequency::Annual);
/// let ibor_index = IborIndex::new(ref_date).with_tenor(tenor).with_rate_definition(rate_definition);
/// assert_eq!(ibor_index.tenor(), tenor);
/// assert_eq!(ibor_index.rate_definition().compounding(), Compounding::Simple);
/// ```
#[derive(Clone)]
pub struct IborIndex {
    name: Option<String>,
    currency: Option<Currency>,
    tenor: Period,
    rate_definition: RateDefinition,
    /// Immutable observed history — shared via `Arc` across clones.
    historical_fixings: Option<Arc<FixingHistory>>,
    /// Fixings projected forward during `advance_to_period` — owned by this path.
    projected_fixings: BTreeMap<Date, f64>,
    term_structure: Option<Arc<dyn YieldTermStructureTrait>>,
    reference_date: Date,
}

impl IborIndex {
    pub fn new(reference_date: Date) -> IborIndex {
        IborIndex {
            name: None,
            currency: None,
            reference_date,
            tenor: Period::empty(),
            rate_definition: RateDefinition::default(),
            historical_fixings: None,
            projected_fixings: BTreeMap::new(),
            term_structure: None,
        }
    }

    pub fn rate_definition(&self) -> RateDefinition {
        self.rate_definition
    }

    pub fn with_name(mut self, name: Option<String>) -> Self {
        self.name = name;
        self
    }

    pub fn with_tenor(mut self, tenor: Period) -> Self {
        self.tenor = tenor;
        self
    }

    pub fn with_currency(mut self, currency: Option<Currency>) -> Self {
        self.currency = currency;
        self
    }
    
    /// Sets the tenor from a `Frequency` (e.g. `Annual` → `1Y`, `Monthly` → `1M`).
    pub fn with_frequency(mut self, frequency: Frequency) -> Result<Self> {
        self.tenor = Period::from_frequency(frequency).ok_or(AtlasError::InvalidValueErr(format!("Invalid frequency for ibor index ({})", frequency)))?;
        Ok(self)
    }

    pub fn with_rate_definition(mut self, rate_definition: RateDefinition) -> Self {
        self.rate_definition = rate_definition;
        self
    }

    /// Sets the historical fixings from a `FixingHistory`.
    pub fn with_historical_fixings(mut self, history: FixingHistory) -> Self {
        self.historical_fixings = Some(Arc::new(history));
        self
    }

    /// Sets the historical fixings from an already-shared `Arc<FixingHistory>`.
    pub fn with_shared_fixings(mut self, history: Arc<FixingHistory>) -> Self {
        self.historical_fixings = Some(history);
        self
    }

    /// Sets observed fixings from a `HashMap<Date, rate>`.
    #[deprecated(note = "Use `with_historical_fixings(FixingHistory::from_hashmap(ObservedRate, ...))` instead")]
    pub fn with_fixings(self, fixings: HashMap<Date, f64>) -> Self {
        let history = FixingHistory::from_hashmap(FixingKind::ObservedRate, crate::math::interpolation::enums::Interpolator::Linear, fixings);
        self.with_historical_fixings(history)
    }

    pub fn with_term_structure(mut self, term_structure: Arc<dyn YieldTermStructureTrait>) -> Self {
        self.term_structure = Some(term_structure);
        self
    }
}

impl IborIndex {
    fn lookup_fixing(&self, date: Date) -> Result<f64> {
        if let Some(v) = self.projected_fixings.get(&date) {
            return Ok(*v);
        }
        self.historical_fixings
            .as_ref()
            .ok_or_else(|| AtlasError::NotFoundErr(format!("No fixing for date {} for index {:?}", date, self.name)))?
            .get_or_interpolate(date)
    }
}

impl FixingProvider for IborIndex {
    fn fixing(&self, date: Date) -> Result<f64> {
        self.lookup_fixing(date)
    }

    fn has_fixing(&self, date: Date) -> bool {
        self.projected_fixings.contains_key(&date)
            || self.historical_fixings.as_ref().map_or(false, |h| h.get(date).is_some())
    }

    #[allow(deprecated)]
    fn fixings(&self) -> &HashMap<Date, f64> {
        Box::leak(Box::new(HashMap::new()))
    }

    #[allow(deprecated)]
    fn add_fixing(&mut self, date: Date, rate: f64) {
        if date > self.reference_date() {
            return;
        }
        self.projected_fixings.insert(date, rate);
    }

    #[allow(deprecated)]
    fn set_fixings(&mut self, fixings: HashMap<Date, f64>) -> Result<()> {
        let history = FixingHistory::from_hashmap(FixingKind::ObservedRate, crate::math::interpolation::enums::Interpolator::Linear, fixings);
        self.historical_fixings = Some(Arc::new(history));
        Ok(())
    }
}

impl HasReferenceDate for IborIndex {
    fn reference_date(&self) -> Date {
        self.reference_date
    }
}

impl HasTenor for IborIndex {
    fn tenor(&self) -> Period {
        self.tenor
    }
}

impl HasName for IborIndex {
    fn name(&self) -> Result<String> {
        self.name
            .clone()
            .ok_or(AtlasError::ValueNotSetErr("Name not set".to_string()))
    }
}

impl OverCurrency for IborIndex {
    fn currency(&self) -> Result<Option<Currency>> {
        Ok(self.currency)
    }
}

impl YieldProvider for IborIndex {
    fn discount_factor(&self, date: Date) -> Result<f64> {
        self.term_structure()?.discount_factor(date)
    }

    fn discount_factor_between_dates(&self, start_date: Date, end_date: Date) -> Result<f64> {
        self.term_structure()?.discount_factor_between_dates(start_date, end_date)
    }

    fn forward_rate(
        &self,
        start_date: Date,
        end_date: Date,
        comp: Compounding,
        freq: Frequency,
        day_counter: DayCounter,
    ) -> Result<f64> {
        if end_date < start_date {
            return Err(AtlasError::InvalidValueErr(format!(
                "End date {:?} is before start date {:?}",
                end_date, start_date
            )));
        }
        if start_date < self.reference_date() {
            return self.lookup_fixing(start_date);
        } else {
            return self
                .term_structure()?
                .forward_rate(start_date, end_date, comp, freq, day_counter);
        }
    }
}

impl HasTermStructure for IborIndex {
    fn term_structure(&self) -> Result<Arc<dyn YieldTermStructureTrait>> {
        self.term_structure
            .clone()
            .ok_or(AtlasError::ValueNotSetErr(
                "Term structure not set".to_string(),
            ))
    }
}

impl RelinkableTermStructure for IborIndex {
    fn link_to(&mut self, term_structure: Arc<dyn YieldTermStructureTrait>) {
        self.term_structure = Some(term_structure);
    }
    fn rename_to(&mut self, name: String) {
        self.name = Some(name);
    }
}

impl InterestRateIndexTrait for IborIndex {
    fn clone_box(&self) -> Arc<RwLock<dyn InterestRateIndexTrait>> {
        Arc::new(RwLock::new(self.clone()))
    }
}

impl AdvanceInterestRateIndexInTime for IborIndex {
    fn advance_to_period(&self, period: Period) -> Result<Arc<RwLock<dyn InterestRateIndexTrait>>> {
        let curve = self.term_structure()?;
        let end_date = self.reference_date.advance(period.length(), period.units());
        let mut projected = self.projected_fixings.clone();
        let mut seed = self.reference_date;
        while seed <= end_date {
            let rate = curve.forward_rate(
                seed,
                seed + self.tenor,
                self.rate_definition.compounding(),
                self.rate_definition.frequency(),
                self.rate_definition.day_counter(),
            )?;
            projected.insert(seed, rate);
            seed = seed.advance(1, TimeUnit::Days);
        }
        let new_curve = curve.advance_to_period(period)?;
        Ok(Arc::new(RwLock::new(IborIndex {
            name: self.name.clone(),
            currency: self.currency,
            tenor: self.tenor,
            rate_definition: self.rate_definition,
            historical_fixings: self.historical_fixings.clone(),
            projected_fixings: projected,
            term_structure: Some(new_curve),
            reference_date: end_date,
        })))
    }

    fn advance_to_date(&self, date: Date) -> Result<Arc<RwLock<dyn InterestRateIndexTrait>>> {
        let days = (date - self.reference_date()) as i32;
        if days < 0 {
            return Err(AtlasError::InvalidValueErr(format!(
                "Date {} is before reference date {}",
                date,
                self.reference_date()
            )));
        }
        let period = Period::new(days, TimeUnit::Days);
        self.advance_to_period(period)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        rates::{indexstore::ReadIndex, yieldtermstructure::{
            compositetermstructure::CompositeTermStructure,
            flatforwardtermstructure::FlatForwardTermStructure,
        }},
        time::{daycounter::DayCounter, enums::TimeUnit},
    };

    fn flat_curve(ref_date: Date, rate: f64) -> Arc<FlatForwardTermStructure> {
        Arc::new(FlatForwardTermStructure::new(ref_date, rate, RateDefinition::default()))
    }

    #[test]
    fn test_ibor_index() {
        let ref_date = Date::new(2021, 1, 1);
        let tenor = Period::new(1, TimeUnit::Months);
        let rate_definition = RateDefinition::new(
            DayCounter::Actual360,
            Compounding::Simple,
            Frequency::Annual,
        );
        let ibor_index = IborIndex::new(ref_date)
            .with_tenor(tenor)
            .with_rate_definition(rate_definition);
        assert_eq!(ibor_index.tenor(), tenor);
        assert_eq!(
            ibor_index.rate_definition().compounding(),
            Compounding::Simple
        );
        assert_eq!(ibor_index.rate_definition().frequency(), Frequency::Annual);
        assert_eq!(
            ibor_index.rate_definition().day_counter(),
            DayCounter::Actual360
        );
    }

    #[test]
    fn test_fixing_interpolation_ibor() -> Result<()> {
        use crate::{
            math::interpolation::enums::Interpolator,
            rates::interestrateindex::fixingdata::{FixingHistory, FixingKind},
        };
        let fixing: HashMap<Date, f64> = [
            (Date::new(2023, 6, 1), 21938.71),
            (Date::new(2023, 6, 2), 21945.57),
            (Date::new(2023, 6, 5), 21966.14),
            (Date::new(2023, 6, 6), 21973.0),
        ]
        .iter()
        .cloned()
        .collect();
        let history = FixingHistory::from_hashmap(FixingKind::ObservedRate, Interpolator::Linear, fixing);
        let filled = history.fill_gaps()?;
        assert!((filled.get_or_interpolate(Date::new(2023, 6, 3))? - 21952.4266666).abs() < 0.001);
        Ok(())
    }

    #[test]
    fn test_with_historical_fixings() -> Result<()> {
        use crate::{
            math::interpolation::enums::Interpolator,
            rates::interestrateindex::fixingdata::{FixingHistory, FixingKind},
        };
        let mut entries = std::collections::BTreeMap::new();
        entries.insert(Date::new(2021, 1, 1), 0.05);
        entries.insert(Date::new(2021, 1, 2), 0.06);
        let history = FixingHistory::new(FixingKind::ObservedRate, Interpolator::Linear, entries);
        let idx = IborIndex::new(Date::new(2021, 1, 2)).with_historical_fixings(history);
        assert_eq!(idx.fixing(Date::new(2021, 1, 1))?, 0.05);
        assert_eq!(idx.fixing(Date::new(2021, 1, 2))?, 0.06);
        Ok(())
    }

    #[test]
    fn test_projected_takes_priority_over_historical() -> Result<()> {
        use crate::{
            math::interpolation::enums::Interpolator,
            rates::interestrateindex::fixingdata::{FixingHistory, FixingKind},
        };
        let date = Date::new(2021, 1, 1);
        let mut entries = std::collections::BTreeMap::new();
        entries.insert(date, 0.05);
        let history = FixingHistory::new(FixingKind::ObservedRate, Interpolator::Linear, entries);
        let mut idx = IborIndex::new(date).with_historical_fixings(history);
        idx.projected_fixings.insert(date, 0.99);
        assert_eq!(idx.fixing(date)?, 0.99);
        Ok(())
    }

    #[test]
    fn test_advance_shares_historical_fixings() -> Result<()> {
        let date = Date::new(2021, 1, 1);
        let past = date - 1i64; // one day before reference_date
        #[allow(deprecated)]
        let idx = IborIndex::new(date)
            .with_fixings(HashMap::from([(past, 0.05)]))
            .with_name(Some("test".to_string()))
            .with_term_structure(flat_curve(date, 0.05));
        let advanced = idx.advance_to_period(Period::new(5, TimeUnit::Days))?;
        let guard = advanced.read_index()?;
        // historical fixing before reference_date still accessible via Arc<FixingHistory>
        assert_eq!(guard.fixing(past)?, 0.05);
        Ok(())
    }

    #[test]
    fn test_projected_fixings_do_not_mutate_original() -> Result<()> {
        let date = Date::new(2021, 1, 1);
        let idx = IborIndex::new(date)
            .with_name(Some("test".to_string()))
            .with_term_structure(flat_curve(date, 0.05));
        let _advanced = idx.advance_to_period(Period::new(5, TimeUnit::Days))?;
        assert!(idx.projected_fixings.is_empty());
        Ok(())
    }

    #[test]
    fn test_relink_term_structure() {
        let ref_date = Date::new(2021, 1, 1);
        let eval_date = ref_date + Period::new(1, TimeUnit::Years);
        let tenor = Period::new(1, TimeUnit::Months);
        let rate_definition = RateDefinition::new(
            DayCounter::Actual360,
            Compounding::Simple,
            Frequency::Annual,
        );
        let mut ibor_index = IborIndex::new(ref_date)
            .with_tenor(tenor)
            .with_rate_definition(rate_definition);

        let base_term_structure = Arc::new(FlatForwardTermStructure::new(
            ref_date,
            0.05,
            RateDefinition::default(),
        ));

        let spread_term_structure = Arc::new(FlatForwardTermStructure::new(
            ref_date,
            0.01,
            RateDefinition::default(),
        ));

        let new_term_structure = Arc::new(CompositeTermStructure::new(
            spread_term_structure.clone(),
            base_term_structure.clone(),
        ));

        ibor_index.link_to(base_term_structure.clone());
        let df = ibor_index
            .term_structure()
            .unwrap()
            .discount_factor(eval_date)
            .unwrap();

        assert_eq!(df, base_term_structure.discount_factor(eval_date).unwrap());

        ibor_index.link_to(new_term_structure.clone());

        let df = ibor_index
            .term_structure()
            .unwrap()
            .discount_factor(eval_date)
            .unwrap();

        assert_eq!(df, new_term_structure.discount_factor(eval_date).unwrap());
    }

    #[test]
    fn test_advance_to_period_with_currency() -> Result<()> {
        let date = Date::new(2021, 1, 1);
        let ibor_index = IborIndex::new(date)
            .with_currency(Some(Currency::USD))
            .with_name(Some("overnight_index_test".to_string()))
            .with_term_structure(Arc::new(FlatForwardTermStructure::new(
                date,
                0.2,
                RateDefinition::default(),
            )));

        let ibor_index = ibor_index.advance_to_period(Period::new(1, TimeUnit::Years))?;
        assert!(ibor_index.read_index()?.currency()? == Some(Currency::USD));
        Ok(())
    }
}

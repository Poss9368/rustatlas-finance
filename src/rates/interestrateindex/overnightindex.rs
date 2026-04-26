use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, RwLock},
};

use crate::{
    currencies::enums::Currency,
    rates::{
        enums::Compounding,
        interestrate::RateDefinition,
        traits::{HasReferenceDate, YieldProvider},
        yieldtermstructure::traits::YieldTermStructureTrait,
    },
    time::{
        date::Date,
        daycounter::DayCounter,
        enums::{Frequency, TimeUnit},
        period::Period,
    },
    utils::errors::{AtlasError, Result},
};

use super::{
    fixingdata::{FixingHistory, FixingKind},
    traits::{
        AdvanceInterestRateIndexInTime, FixingProvider, HasName, HasTenor, HasTermStructure,
        InterestRateIndexTrait, OverCurrency, RelinkableTermStructure,
    },
};

use crate::math::interpolation::enums::Interpolator;

/// # OvernightIndex
/// Overnight index backed by an accumulated price index (e.g. ICP, SOFR index).
///
/// Historical fixings are stored in an `Arc<FixingHistory>` — shared across all
/// advanced instances without copying. Projected fixings generated during
/// `advance_to_period` are stored separately so each simulation path owns its
/// own projection without mutating the shared history.
///
/// ## Fixing lookup
/// `fixing(date)` searches `projected_fixings` first, then interpolates within
/// `historical_fixings`. This means projected values always take priority.
///
/// ## `forward_rate` cases
/// - Both dates in the past (`<= reference_date`): uses `average_rate` from the index.
/// - Mixed (start past, end future): combines historical index with curve projection.
/// - Both dates in the future (`>= reference_date`): delegates to the term structure.
///
/// ## Advancing in time
/// `advance_to_period` projects the index day-by-day using
/// `index(t+1) = index(t) * P(t, t+1) / P(t+1, t+1)` where the ratio is computed
/// via `discount_factor_between_dates`. With continuous compounding this ratio is
/// invariant to the curve's `reference_date`, making double advance exact to the bit.
/// With simple compounding the ratio depends on `reference_date`, so only approximate
/// equality holds across chained advances.
#[derive(Clone)]
pub struct OvernightIndex {
    name: Option<String>,
    currency: Option<Currency>,
    /// Immutable observed history — shared via `Arc` across clones.
    historical_fixings: Option<Arc<FixingHistory>>,
    /// Fixings projected forward during `advance_to_period` — owned by this path.
    projected_fixings: BTreeMap<Date, f64>,
    term_structure: Option<Arc<dyn YieldTermStructureTrait>>,
    rate_definition: RateDefinition,
    tenor: Period,
    reference_date: Date,
}

impl OvernightIndex {
    pub fn new(reference_date: Date) -> Self {
        Self {
            name: None,
            currency: None,
            historical_fixings: None,
            projected_fixings: BTreeMap::new(),
            term_structure: None,
            rate_definition: RateDefinition::default(),
            tenor: Period::new(1, TimeUnit::Days),
            reference_date,
        }
    }

    pub fn with_name(mut self, name: Option<String>) -> Self {
        self.name = name;
        self
    }

    pub fn with_currency(mut self, currency: Option<Currency>) -> Self {
        self.currency = currency;
        self
    }

    pub fn with_rate_definition(mut self, rate_definition: RateDefinition) -> Self {
        self.rate_definition = rate_definition;
        self
    }

    pub fn with_term_structure(mut self, term_structure: Arc<dyn YieldTermStructureTrait>) -> Self {
        self.term_structure = Some(term_structure);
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

    /// Sets a single seed fixing at `reference_date` with value 10000.0.
    /// Useful when no historical data is available but a seed is needed
    /// to project the index forward via `advance_to_period`.
    pub fn with_default_seed(self) -> Self {
        use std::collections::BTreeMap;
        let mut entries = BTreeMap::new();
        entries.insert(self.reference_date, 10_000.0);
        let history = FixingHistory::new(
            FixingKind::PriceIndex,
            Interpolator::Linear,
            entries,
        );
        self.with_historical_fixings(history)
    }

    /// Sets historical fixings from a `HashMap<Date, price_index_value>`.
    /// The map is interpreted as a `PriceIndex` history.
    #[deprecated(note = "Use `with_historical_fixings(FixingHistory::from_hashmap(...))` instead")]
    pub fn with_fixings(self, fixings: HashMap<Date, f64>) -> Self {
        let history = FixingHistory::from_hashmap(
            FixingKind::PriceIndex,
            Interpolator::Linear,
            fixings,
        );
        self.with_historical_fixings(history)
    }

    /// Sets historical fixings by converting daily rates into an accumulated price index.
    #[deprecated(note = "Use `with_historical_fixings(FixingHistory::from_rates(...))` instead")]
    pub fn with_fixing_in_interest_rate_index(
        self,
        fixings: HashMap<Date, f64>,
        rate_definition: RateDefinition,
    ) -> Self {
        let history = FixingHistory::from_rates(Interpolator::Linear, fixings, rate_definition);
        self.with_historical_fixings(history)
    }

    pub fn rate_definition(&self) -> RateDefinition {
        self.rate_definition
    }

    /// Returns the compounded average rate between `start_date` and `end_date`
    /// using the price index ratio `end_index / start_index`.
    pub fn average_rate(&self, start_date: Date, end_date: Date) -> Result<f64> {
        let start_index = self.fixing(start_date)?;
        let end_index = self.fixing(end_date)?;
        let comp = end_index / start_index;
        Ok(self.rate_definition.implied_rate_from_dates(start_date, end_date, comp)?.rate())
    }

    /// Looks up a fixing value, searching `projected_fixings` first then `historical_fixings`.
    /// Interpolates within `historical_fixings` if the exact date is not present.
    fn lookup_fixing(&self, date: Date) -> Result<f64> {
        if let Some(v) = self.projected_fixings.get(&date) {
            return Ok(*v);
        }
        self.historical_fixings
            .as_ref()
            .ok_or_else(|| AtlasError::NotFoundErr(format!("No fixing for date {}", date)))?
            .get_or_interpolate(date)
    }
}

// --- trait implementations ---

impl FixingProvider for OvernightIndex {
    fn fixing(&self, date: Date) -> Result<f64> {
        self.lookup_fixing(date)
    }

    fn has_fixing(&self, date: Date) -> bool {
        self.projected_fixings.contains_key(&date)
            || self
                .historical_fixings
                .as_ref()
                .map_or(false, |h| h.get(date).is_some())
    }

    #[allow(deprecated)]
    fn fixings(&self) -> &HashMap<Date, f64> {
        // Returns an empty map — kept only for trait compatibility during migration.
        Box::leak(Box::new(HashMap::new()))
    }

    #[allow(deprecated)]
    fn add_fixing(&mut self, date: Date, value: f64) {
        self.projected_fixings.insert(date, value);
    }

    #[allow(deprecated)]
    fn set_fixings(&mut self, fixings: HashMap<Date, f64>) -> Result<()> {
        let history = FixingHistory::from_hashmap(FixingKind::PriceIndex, Interpolator::Linear, fixings);
        self.historical_fixings = Some(Arc::new(history));
        Ok(())
    }
}

impl HasReferenceDate for OvernightIndex {
    fn reference_date(&self) -> Date {
        self.reference_date
    }
}

impl HasTenor for OvernightIndex {
    fn tenor(&self) -> Period {
        self.tenor
    }
}

impl HasName for OvernightIndex {
    fn name(&self) -> Result<String> {
        self.name
            .clone()
            .ok_or(AtlasError::ValueNotSetErr("Name not set".to_string()))
    }
}

impl OverCurrency for OvernightIndex {
    fn currency(&self) -> Result<Option<Currency>> {
        Ok(self.currency)
    }
}

impl YieldProvider for OvernightIndex {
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
        // mixed: start in the past, end in the future
        if start_date < self.reference_date && end_date > self.reference_date {
            let start_index = self.lookup_fixing(start_date)?;
            let ref_index = self.lookup_fixing(self.reference_date)?;
            let df = self.term_structure()?.discount_factor(end_date)?;
            let end_index = ref_index / df;
            let comp_factor = end_index / start_index;
            let rate_def = RateDefinition::new(day_counter, comp, freq);
            let yf = day_counter.year_fraction(start_date, end_date);
            return Ok(rate_def.implied_rate(comp_factor, yf)?.rate());
        }
        // fully historical
        if start_date < self.reference_date && end_date <= self.reference_date {
            return self.average_rate(start_date, end_date);
        }
        // fully forward
        if start_date >= self.reference_date {
            return self.term_structure()?.forward_rate(start_date, end_date, comp, freq, day_counter);
        }
        Err(AtlasError::InvalidValueErr(format!(
            "Invalid dates: start={} end={}",
            start_date, end_date
        )))
    }
}

impl AdvanceInterestRateIndexInTime for OvernightIndex {
    fn advance_to_period(&self, period: Period) -> Result<Arc<RwLock<dyn InterestRateIndexTrait>>> {
        let curve = self.term_structure()?;
        let end_date = self.reference_date.advance(period.length(), period.units());
        let mut projected = self.projected_fixings.clone();

        // Seed: value at reference_date, or last known value if there is a gap.
        let seed_result = self.lookup_fixing(self.reference_date).or_else(|_| {
            self.projected_fixings
                .values()
                .next_back()
                .copied()
                .or_else(|| {
                    self.historical_fixings
                        .as_ref()
                        .and_then(|h| h.last_date().and_then(|d| h.get(d)))
                })
                .ok_or_else(|| {
                    AtlasError::NotFoundErr(
                        "No seed fixing available to project forward".to_string(),
                    )
                })
        });

        if let Ok(seed_value) = seed_result {
            let mut seed_date = self.reference_date;
            while seed_date < end_date {
                let next_date = seed_date.advance(1, TimeUnit::Days);
                // Use discount_factor_between_dates so the ratio is invariant
                // to the curve's reference_date — this makes double advance exact.
                let ratio = curve.discount_factor_between_dates(next_date, seed_date)?;
                let current = projected.get(&seed_date).copied().unwrap_or(seed_value);
                projected.insert(next_date, current * ratio);
                seed_date = next_date;
            }
        }

        let new_curve = curve.advance_to_period(period)?;
        Ok(Arc::new(RwLock::new(Self {
            name: self.name.clone(),
            currency: self.currency,
            historical_fixings: self.historical_fixings.clone(),
            projected_fixings: projected,
            term_structure: Some(new_curve),
            rate_definition: self.rate_definition,
            tenor: self.tenor,
            reference_date: end_date,
        })))
    }

    fn advance_to_date(&self, date: Date) -> Result<Arc<RwLock<dyn InterestRateIndexTrait>>> {
        let days = (date - self.reference_date) as i32;
        self.advance_to_period(Period::new(days, TimeUnit::Days))
    }
}

impl HasTermStructure for OvernightIndex {
    fn term_structure(&self) -> Result<Arc<dyn YieldTermStructureTrait>> {
        self.term_structure
            .clone()
            .ok_or(AtlasError::ValueNotSetErr("Term structure not set".to_string()))
    }
}

impl RelinkableTermStructure for OvernightIndex {
    fn link_to(&mut self, term_structure: Arc<dyn YieldTermStructureTrait>) {
        self.term_structure = Some(term_structure);
    }

    fn rename_to(&mut self, name: String) {
        self.name = Some(name);
    }
}

impl InterestRateIndexTrait for OvernightIndex {
    fn clone_box(&self) -> Arc<RwLock<dyn InterestRateIndexTrait>> {
        Arc::new(RwLock::new(self.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        math::interpolation::enums::Interpolator,
        rates::{indexstore::ReadIndex, yieldtermstructure::flatforwardtermstructure::FlatForwardTermStructure},
    };

    fn flat_curve(ref_date: Date, rate: f64) -> Arc<FlatForwardTermStructure> {
        Arc::new(FlatForwardTermStructure::new(ref_date, rate, RateDefinition::default()))
    }

    #[test]
    fn test_new_overnight_index() {
        let date = Date::new(2021, 1, 1);
        let idx = OvernightIndex::new(date);
        assert!(idx.historical_fixings.is_none());
        assert!(idx.projected_fixings.is_empty());
        assert!(idx.term_structure.is_none());
    }

    #[test]
    fn test_with_rate_definition() {
        let idx = OvernightIndex::new(Date::new(2021, 1, 1))
            .with_rate_definition(RateDefinition::default());
        assert_eq!(idx.rate_definition, RateDefinition::default());
    }

    #[test]
    fn test_with_historical_fixings() {
        use crate::rates::interestrateindex::fixingdata::FixingHistory;
        use std::collections::BTreeMap;
        let mut entries = BTreeMap::new();
        entries.insert(Date::new(2021, 1, 1), 1000.0);
        let history = FixingHistory::new(FixingKind::PriceIndex, Interpolator::Linear, entries);
        let idx = OvernightIndex::new(Date::new(2021, 1, 1)).with_historical_fixings(history);
        assert!(idx.historical_fixings.is_some());
    }

    #[test]
    fn test_fixing_from_historical() -> Result<()> {
        let mut map = HashMap::new();
        map.insert(Date::new(2021, 1, 1), 1000.0);
        map.insert(Date::new(2021, 1, 2), 1005.0);
        #[allow(deprecated)]
        let idx = OvernightIndex::new(Date::new(2021, 1, 2)).with_fixings(map);
        assert_eq!(idx.fixing(Date::new(2021, 1, 1))?, 1000.0);
        assert_eq!(idx.fixing(Date::new(2021, 1, 2))?, 1005.0);
        Ok(())
    }

    #[test]
    fn test_fixing_interpolates_missing_date() -> Result<()> {
        let mut map = HashMap::new();
        map.insert(Date::new(2021, 1, 1), 1000.0);
        map.insert(Date::new(2021, 1, 3), 1006.0);
        #[allow(deprecated)]
        let idx = OvernightIndex::new(Date::new(2021, 1, 3)).with_fixings(map);
        let v = idx.fixing(Date::new(2021, 1, 2))?;
        assert!((v - 1003.0).abs() < 1e-9, "got {v}");
        Ok(())
    }

    #[test]
    fn test_average_rate() -> Result<()> {
        let mut map = HashMap::new();
        map.insert(Date::new(2021, 1, 1), 100.0);
        map.insert(Date::new(2022, 1, 1), 105.0);
        #[allow(deprecated)]
        let idx = OvernightIndex::new(Date::new(2022, 1, 1))
            .with_fixings(map)
            .with_rate_definition(RateDefinition::default());
        assert!(idx.average_rate(Date::new(2021, 1, 1), Date::new(2022, 1, 1))? > 0.0);
        Ok(())
    }

    #[test]
    fn test_with_fixing_in_interest_rate_index_deprecated() -> Result<()> {
        let mut rates = HashMap::new();
        rates.insert(Date::new(2021, 1, 1), 0.02);
        #[allow(deprecated)]
        let idx = OvernightIndex::new(Date::new(2021, 1, 1))
            .with_fixing_in_interest_rate_index(rates, RateDefinition::default());
        assert_eq!(idx.fixing(Date::new(2021, 1, 1))?, 1000.0);
        Ok(())
    }

    #[test]
    fn test_advance_to_period_with_currency() -> Result<()> {
        let date = Date::new(2021, 1, 1);
        let idx = OvernightIndex::new(date)
            .with_currency(Some(Currency::USD))
            .with_name(Some("test".to_string()))
            .with_term_structure(flat_curve(date, 0.2));
        let advanced = idx.advance_to_period(Period::new(1, TimeUnit::Years))?;
        assert_eq!(advanced.read_index()?.currency()?, Some(Currency::USD));
        Ok(())
    }

    #[test]
    fn test_advance_shares_historical_fixings() -> Result<()> {
        let date = Date::new(2021, 1, 1);
        let mut map = HashMap::new();
        map.insert(date, 1000.0);
        #[allow(deprecated)]
        let idx = OvernightIndex::new(date)
            .with_fixings(map)
            .with_name(Some("test".to_string()))
            .with_term_structure(flat_curve(date, 0.05));
        let advanced = idx.advance_to_period(Period::new(30, TimeUnit::Days))?;
        let guard = advanced.read_index()?;
        // historical fixing at origin still accessible
        assert_eq!(guard.fixing(date)?, 1000.0);
        Ok(())
    }

    #[test]
    fn test_projected_fixings_do_not_mutate_original() -> Result<()> {
        let date = Date::new(2021, 1, 1);
        let mut map = HashMap::new();
        map.insert(date, 1000.0);
        #[allow(deprecated)]
        let idx = OvernightIndex::new(date)
            .with_fixings(map)
            .with_name(Some("test".to_string()))
            .with_term_structure(flat_curve(date, 0.05));
        let _advanced = idx.advance_to_period(Period::new(5, TimeUnit::Days))?;
        // original projected_fixings unchanged
        assert!(idx.projected_fixings.is_empty());
        Ok(())
    }

    #[test]
    fn test_reference_date() {
        let date = Date::new(2021, 1, 1);
        let idx = OvernightIndex::new(date);
        assert_eq!(idx.reference_date(), date);
    }

    #[test]
    fn test_average_rate_from_rates() -> Result<()> {
        let date = Date::new(2021, 1, 1);
        let mut rates = HashMap::new();
        for i in 0..6i64 {
            rates.insert(date + i, 0.02 + i as f64 * 0.005);
        }
        #[allow(deprecated)]
        let idx = OvernightIndex::new(date + 5)
            .with_fixing_in_interest_rate_index(rates, RateDefinition::default());
        let avg = idx.average_rate(date + 1, date + 4)?;
        assert!(avg > 0.0);
        Ok(())
    }

    // --- edge cases ---

    #[test]
    fn test_advance_without_historical_fixings_produces_no_projections() -> Result<()> {
        // No historical fixings, no projected fixings → no seed → projected stays empty.
        let date = Date::new(2021, 1, 1);
        let idx = OvernightIndex::new(date)
            .with_name(Some("test".to_string()))
            .with_term_structure(flat_curve(date, 0.05));
        let advanced = idx.advance_to_period(Period::new(5, TimeUnit::Days))?;
        let guard = advanced.read_index()?;
        // No fixing available — should return Err
        assert!(guard.fixing(date + 1).is_err());
        assert!(guard.fixing(date + 5).is_err());
        Ok(())
    }

    #[test]
    fn test_advance_without_term_structure_fails() {
        let date = Date::new(2021, 1, 1);
        let mut map = HashMap::new();
        map.insert(date, 1000.0);
        #[allow(deprecated)]
        let idx = OvernightIndex::new(date).with_fixings(map);
        // No term_structure → advance must fail
        assert!(idx.advance_to_period(Period::new(1, TimeUnit::Days)).is_err());
    }

    #[test]
    fn test_advance_zero_period_produces_no_new_projections() -> Result<()> {
        let date = Date::new(2021, 1, 1);
        let mut map = HashMap::new();
        map.insert(date, 1000.0);
        #[allow(deprecated)]
        let idx = OvernightIndex::new(date)
            .with_fixings(map)
            .with_name(Some("test".to_string()))
            .with_term_structure(flat_curve(date, 0.05));
        let advanced = idx.advance_to_period(Period::new(0, TimeUnit::Days))?;
        let guard = advanced.read_index()?;
        // reference_date unchanged, historical fixing still accessible
        assert_eq!(guard.reference_date(), date);
        assert_eq!(guard.fixing(date)?, 1000.0);
        Ok(())
    }

    #[test]
    fn test_advance_with_gap_between_last_historical_and_reference_date() -> Result<()> {
        // historical: Jan1=1000, Jan3=1003
        // reference_date: Jan5 (gap of 2 days)
        // advance 3 days → end_date = Jan8
        // Expected: seed from last historical (Jan3=1003), project Jan4..Jan8
        let ref_date = Date::new(2021, 1, 5);
        let mut map = HashMap::new();
        map.insert(Date::new(2021, 1, 1), 1000.0);
        map.insert(Date::new(2021, 1, 3), 1003.0);
        #[allow(deprecated)]
        let idx = OvernightIndex::new(ref_date)
            .with_fixings(map)
            .with_name(Some("test".to_string()))
            .with_term_structure(flat_curve(ref_date, 0.05));
        let advanced = idx.advance_to_period(Period::new(3, TimeUnit::Days))?;
        let guard = advanced.read_index()?;
        // projected fixings for Jan6, Jan7, Jan8 must exist
        assert!(guard.fixing(Date::new(2021, 1, 6)).is_ok());
        assert!(guard.fixing(Date::new(2021, 1, 7)).is_ok());
        assert!(guard.fixing(Date::new(2021, 1, 8)).is_ok());
        // values must be monotonically increasing (positive rate)
        let v6 = guard.fixing(Date::new(2021, 1, 6))?;
        let v7 = guard.fixing(Date::new(2021, 1, 7))?;
        let v8 = guard.fixing(Date::new(2021, 1, 8))?;
        assert!(v6 > 1003.0, "v6={v6}");
        assert!(v7 > v6, "v7={v7}");
        assert!(v8 > v7, "v8={v8}");
        Ok(())
    }

    #[test]
    fn test_advance_gap_projected_values_consistent_with_curve() -> Result<()> {
        // With a flat 5% curve, each day the index grows by df(t)/df(t+1).
        // Verify the projected value at Jan4 is consistent with the curve.
        let ref_date = Date::new(2021, 1, 3);
        let mut map = HashMap::new();
        map.insert(Date::new(2021, 1, 1), 1000.0);
        map.insert(ref_date, 1003.0);
        #[allow(deprecated)]
        let idx = OvernightIndex::new(ref_date)
            .with_fixings(map)
            .with_name(Some("test".to_string()))
            .with_term_structure(flat_curve(ref_date, 0.05));
        let advanced = idx.advance_to_period(Period::new(1, TimeUnit::Days))?;
        let guard = advanced.read_index()?;
        let jan4 = Date::new(2021, 1, 4);
        let v = guard.fixing(jan4)?;
        // expected: 1003 * df(Jan3)/df(Jan4)
        let curve = flat_curve(ref_date, 0.05);
        let df3 = curve.discount_factor(ref_date)?;
        let df4 = curve.discount_factor(jan4)?;
        let expected = 1003.0 * df3 / df4;
        assert!((v - expected).abs() < 1e-10, "got={v} expected={expected}");
        Ok(())
    }

    #[test]
    fn test_double_advance_consistent_with_single_advance() -> Result<()> {
        // With continuous compounding the ratio df(t)/df(t+1) is invariant to
        // the curve's reference_date, so double advance is exact to the bit.
        // With simple compounding the ratio depends on reference_date, so only
        // approximate equality holds.
        use crate::rates::{enums::Compounding, interestrate::RateDefinition};
        use crate::time::{daycounter::DayCounter, enums::Frequency};
        let date = Date::new(2021, 1, 1);
        let rate_def = RateDefinition::new(DayCounter::Actual360, Compounding::Continuous, Frequency::Annual);
        let curve = || Arc::new(FlatForwardTermStructure::new(date, 0.05, rate_def));
        let mut map = HashMap::new();
        map.insert(date, 1000.0);
        #[allow(deprecated)]
        let make_idx = || {
            OvernightIndex::new(date)
                .with_fixings(map.clone())
                .with_name(Some("test".to_string()))
                .with_term_structure(curve())
        };
        let target = date + 5;
        let v_single = {
            let advanced = make_idx().advance_to_period(Period::new(5, TimeUnit::Days))?;
            let guard = advanced.read_index()?;
            guard.fixing(target)?
        };
        let v_chained = {
            let step1 = make_idx().advance_to_period(Period::new(2, TimeUnit::Days))?;
            let step1_guard = step1.read_index()?;
            let step2 = step1_guard.advance_to_period(Period::new(3, TimeUnit::Days))?;
            let step2_guard = step2.read_index()?;
            step2_guard.fixing(target)?
        };
        assert_eq!(v_single, v_chained, "double advance must be exact with continuous compounding");
        Ok(())
    }

    #[test]
    fn test_with_default_seed_sets_10000_at_reference_date() -> Result<()> {
        let date = Date::new(2021, 1, 1);
        let idx = OvernightIndex::new(date).with_default_seed();
        assert_eq!(idx.fixing(date)?, 10_000.0);
        Ok(())
    }

    #[test]
    fn test_with_default_seed_allows_advance() -> Result<()> {
        let date = Date::new(2021, 1, 1);
        let idx = OvernightIndex::new(date)
            .with_default_seed()
            .with_name(Some("test".to_string()))
            .with_term_structure(flat_curve(date, 0.05));
        let advanced = idx.advance_to_period(Period::new(3, TimeUnit::Days))?;
        let guard = advanced.read_index()?;
        // projected fixings must exist and grow from 10000
        let v = guard.fixing(date + 3)?;
        assert!(v > 10_000.0, "v={v}");
        Ok(())
    }

    #[test]
    fn test_with_default_seed_double_advance_exact() -> Result<()> {
        use crate::rates::{enums::Compounding, interestrate::RateDefinition};
        use crate::time::{daycounter::DayCounter, enums::Frequency};
        let date = Date::new(2021, 1, 1);
        let rate_def = RateDefinition::new(DayCounter::Actual360, Compounding::Continuous, Frequency::Annual);
        let curve = || Arc::new(FlatForwardTermStructure::new(date, 0.05, rate_def));
        let make_idx = || {
            OvernightIndex::new(date)
                .with_default_seed()
                .with_name(Some("test".to_string()))
                .with_term_structure(curve())
        };
        let target = date + 5;
        let v_single = {
            let a = make_idx().advance_to_period(Period::new(5, TimeUnit::Days))?;
            let g = a.read_index()?;
            g.fixing(target)?
        };
        let v_chained = {
            let s1 = make_idx().advance_to_period(Period::new(2, TimeUnit::Days))?;
            let g1 = s1.read_index()?;
            let s2 = g1.advance_to_period(Period::new(3, TimeUnit::Days))?;
            let g2 = s2.read_index()?;
            g2.fixing(target)?
        };
        assert_eq!(v_single, v_chained);
        Ok(())
    }

    #[test]
    fn test_fixing_no_historical_no_projected_returns_err() {
        let idx = OvernightIndex::new(Date::new(2021, 1, 1));
        assert!(idx.fixing(Date::new(2021, 1, 1)).is_err());
    }

    #[test]
    fn test_has_fixing_returns_false_when_no_data() {
        let idx = OvernightIndex::new(Date::new(2021, 1, 1));
        assert!(!idx.has_fixing(Date::new(2021, 1, 1)));
    }

    #[test]
    fn test_has_fixing_returns_true_for_historical() {
        let mut map = HashMap::new();
        map.insert(Date::new(2021, 1, 1), 1000.0);
        #[allow(deprecated)]
        let idx = OvernightIndex::new(Date::new(2021, 1, 1)).with_fixings(map);
        assert!(idx.has_fixing(Date::new(2021, 1, 1)));
        assert!(!idx.has_fixing(Date::new(2021, 1, 2)));
    }

    #[test]
    fn test_projected_takes_priority_over_historical() -> Result<()> {
        // If the same date exists in both projected and historical,
        // projected must win.
        let date = Date::new(2021, 1, 1);
        let mut map = HashMap::new();
        map.insert(date, 1000.0);
        #[allow(deprecated)]
        let mut idx = OvernightIndex::new(date).with_fixings(map);
        // manually insert a different value in projected
        idx.projected_fixings.insert(date, 9999.0);
        assert_eq!(idx.fixing(date)?, 9999.0);
        Ok(())
    }
}

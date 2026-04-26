use std::collections::{BTreeMap, HashMap};

use crate::{
    math::interpolation::enums::Interpolator,
    time::{date::Date, enums::TimeUnit, period::Period},
    utils::errors::{AtlasError, Result},
};

/// How the stored fixing values should be interpreted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FixingKind {
    /// Accumulated price index (e.g. ICP = 21945.57). Rate = `implied_rate(end / start)`.
    PriceIndex,
    /// Directly observed interest rate (e.g. 0.05). Stored and returned as-is.
    ObservedRate,
}

/// # FixingHistory
/// Chronologically ordered history of fixing observations for a single index.
/// Wrapped in `Arc` at the index level so cloning an index shares the data without copying.
///
/// Interpolation vectors are pre-computed at construction time so that
/// `get_or_interpolate` is O(log n) per call instead of O(n).
///
/// ## Example
/// ```
/// use rustatlas::rates::interestrateindex::fixingdata::{FixingHistory, FixingKind};
/// use rustatlas::math::interpolation::enums::Interpolator;
/// use rustatlas::time::date::Date;
/// use std::collections::BTreeMap;
///
/// let mut entries = BTreeMap::new();
/// entries.insert(Date::new(2024, 1, 1), 21000.0);
/// entries.insert(Date::new(2024, 1, 3), 21060.0);
/// let h = FixingHistory::new(FixingKind::PriceIndex, Interpolator::Linear, entries);
/// assert_eq!(h.get_or_interpolate(Date::new(2024, 1, 2)).unwrap(), 21030.0);
/// ```
#[derive(Clone, Debug)]
pub struct FixingHistory {
    pub kind: FixingKind,
    pub interpolation: Interpolator,
    entries: BTreeMap<Date, f64>,
    // pre-computed interpolation vectors — derived from entries, never stale
    xs: Vec<f64>,
    ys: Vec<f64>,
}

impl FixingHistory {
    /// Creates a `FixingHistory` from a `BTreeMap`.
    pub fn new(kind: FixingKind, interpolation: Interpolator, entries: BTreeMap<Date, f64>) -> Self {
        let (xs, ys) = build_interp_vecs(&entries);
        Self { kind, interpolation, entries, xs, ys }
    }

    /// Creates a `FixingHistory` from a `HashMap` (order is inferred from keys).
    pub fn from_hashmap(kind: FixingKind, interpolation: Interpolator, map: HashMap<Date, f64>) -> Self {
        let entries: BTreeMap<Date, f64> = map.into_iter().collect();
        Self::new(kind, interpolation, entries)
    }

    /// Creates a `FixingHistory` from two parallel slices of equal length.
    /// `dates` and `values` must have the same length.
    /// Returns `Err` if lengths differ.
    pub fn from_vecs(
        kind: FixingKind,
        interpolation: Interpolator,
        dates: Vec<Date>,
        values: Vec<f64>,
    ) -> Result<Self> {
        if dates.len() != values.len() {
            return Err(AtlasError::InvalidValueErr(
                "dates and values must have the same length".to_string(),
            ));
        }
        let entries: BTreeMap<Date, f64> = dates.into_iter().zip(values).collect();
        Ok(Self::new(kind, interpolation, entries))
    }

    /// Creates a `FixingHistory` with `PriceIndex` kind from a map of daily rates.
    /// Each rate is compounded into an accumulated index starting at 1000.0.
    pub fn from_rates(
        interpolation: Interpolator,
        rates: HashMap<Date, f64>,
        rate_definition: crate::rates::interestrate::RateDefinition,
    ) -> Self {
        let mut sorted: Vec<(Date, f64)> = rates.into_iter().collect();
        sorted.sort_by_key(|(d, _)| *d);
        let mut entries = BTreeMap::new();
        let mut index = 1000.0_f64;
        entries.insert(sorted[0].0, index);
        for i in 1..sorted.len() {
            let (prev_date, prev_rate) = sorted[i - 1];
            let (date, _) = sorted[i];
            let yf = rate_definition.day_counter().year_fraction(prev_date, date);
            index *= 1.0 + prev_rate * yf;
            entries.insert(date, index);
        }
        Self::new(FixingKind::PriceIndex, interpolation, entries)
    }

    /// Creates an empty `FixingHistory`.
    pub fn empty(kind: FixingKind, interpolation: Interpolator) -> Self {
        Self { kind, interpolation, entries: BTreeMap::new(), xs: Vec::new(), ys: Vec::new() }
    }

    /// Returns the fixing for `date` using the stored interpolation method.
    /// Returns `Err` if the history is empty or `date` is outside the covered range.
    pub fn get_or_interpolate(&self, date: Date) -> Result<f64> {
        if self.entries.is_empty() {
            return Err(AtlasError::ValueNotSetErr("FixingHistory is empty".to_string()));
        }
        // exact hit — also handles the single-entry case
        if let Some(v) = self.entries.get(&date) {
            return Ok(*v);
        }
        if self.entries.len() < 2 {
            return Err(AtlasError::InterpolationErr(
                "FixingHistory needs at least 2 entries to interpolate".to_string(),
            ));
        }
        let first = self.first_date().unwrap();
        let x = (date - first) as f64;
        self.interpolation.interpolate(x, &self.xs, &self.ys, false)
    }

    /// Returns the exact fixing for `date`, or `None` if not present.
    pub fn get(&self, date: Date) -> Option<f64> {
        self.entries.get(&date).copied()
    }

    /// Returns the exact fixing for `date`, or `Err` if not present.
    pub fn get_or_err(&self, date: Date) -> Result<f64> {
        self.entries.get(&date).copied().ok_or_else(|| {
            AtlasError::NotFoundErr(format!("No fixing for date {}", date))
        })
    }

    /// Returns a new `FixingHistory` with all missing dates between `first_date`
    /// and `last_date` filled using the stored interpolation method. The original is unchanged.
    pub fn fill_gaps(&self) -> Result<Self> {
        if self.entries.len() < 2 {
            return Ok(self.clone());
        }
        let first = self.first_date().unwrap();
        let last = self.last_date().unwrap();
        let mut filled = self.entries.clone();
        let mut current = first;
        while current <= last {
            if !filled.contains_key(&current) {
                let x = (current - first) as f64;
                let v = self.interpolation.interpolate(x, &self.xs, &self.ys, false)?;
                filled.insert(current, v);
            }
            current = current + Period::new(1, TimeUnit::Days);
        }
        Ok(Self::new(self.kind, self.interpolation, filled))
    }

    pub fn entries(&self) -> &BTreeMap<Date, f64> {
        &self.entries
    }

    pub fn first_date(&self) -> Option<Date> {
        self.entries.keys().next().copied()
    }

    pub fn last_date(&self) -> Option<Date> {
        self.entries.keys().next_back().copied()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }
}

/// Builds the interpolation vectors from a `BTreeMap`.
/// `xs` are days from the first date; `ys` are the corresponding values.
fn build_interp_vecs(entries: &BTreeMap<Date, f64>) -> (Vec<f64>, Vec<f64>) {
    if entries.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let first = *entries.keys().next().unwrap();
    entries
        .iter()
        .map(|(d, v)| ((*d - first) as f64, *v))
        .unzip()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{math::interpolation::enums::Interpolator, time::date::Date};

    fn make_history() -> FixingHistory {
        let mut entries = BTreeMap::new();
        entries.insert(Date::new(2024, 1, 1), 21000.0);
        entries.insert(Date::new(2024, 1, 3), 21060.0);
        entries.insert(Date::new(2024, 1, 5), 21120.0);
        FixingHistory::new(FixingKind::PriceIndex, Interpolator::Linear, entries)
    }

    // --- constructors ---

    #[test]
    fn test_new_from_btreemap() {
        let h = make_history();
        assert_eq!(h.len(), 3);
        assert_eq!(h.first_date(), Some(Date::new(2024, 1, 1)));
    }

    #[test]
    fn test_from_hashmap_orders_entries() {
        let mut map = HashMap::new();
        map.insert(Date::new(2024, 1, 3), 21060.0);
        map.insert(Date::new(2024, 1, 1), 21000.0);
        map.insert(Date::new(2024, 1, 5), 21120.0);
        let h = FixingHistory::from_hashmap(FixingKind::PriceIndex, Interpolator::Linear, map);
        assert_eq!(h.first_date(), Some(Date::new(2024, 1, 1)));
        assert_eq!(h.last_date(), Some(Date::new(2024, 1, 5)));
        assert_eq!(h.len(), 3);
    }

    #[test]
    fn test_from_vecs_ok() -> Result<()> {
        let dates = vec![Date::new(2024, 1, 1), Date::new(2024, 1, 3)];
        let values = vec![21000.0, 21060.0];
        let h = FixingHistory::from_vecs(FixingKind::PriceIndex, Interpolator::Linear, dates, values)?;
        assert_eq!(h.len(), 2);
        assert_eq!(h.get(Date::new(2024, 1, 1)), Some(21000.0));
        Ok(())
    }

    #[test]
    fn test_from_vecs_mismatched_lengths_fails() {
        let dates = vec![Date::new(2024, 1, 1), Date::new(2024, 1, 3)];
        let values = vec![21000.0];
        assert!(FixingHistory::from_vecs(FixingKind::PriceIndex, Interpolator::Linear, dates, values).is_err());
    }

    #[test]
    fn test_empty() {
        let h = FixingHistory::empty(FixingKind::ObservedRate, Interpolator::Linear);
        assert!(h.is_empty());
        assert_eq!(h.first_date(), None);
        assert_eq!(h.last_date(), None);
    }

    // --- get / get_or_err ---

    #[test]
    fn test_get_existing_date() {
        let h = make_history();
        assert_eq!(h.get(Date::new(2024, 1, 1)), Some(21000.0));
        assert_eq!(h.get(Date::new(2024, 1, 3)), Some(21060.0));
    }

    #[test]
    fn test_get_missing_date_returns_none() {
        let h = make_history();
        assert_eq!(h.get(Date::new(2024, 1, 2)), None);
    }

    #[test]
    fn test_get_or_err_missing_returns_err() {
        let h = make_history();
        assert!(h.get_or_err(Date::new(2024, 1, 2)).is_err());
    }

    // --- get_or_interpolate ---

    #[test]
    fn test_get_or_interpolate_exact_hit() -> Result<()> {
        let h = make_history();
        assert_eq!(h.get_or_interpolate(Date::new(2024, 1, 1))?, 21000.0);
        assert_eq!(h.get_or_interpolate(Date::new(2024, 1, 3))?, 21060.0);
        Ok(())
    }

    #[test]
    fn test_get_or_interpolate_midpoint() -> Result<()> {
        // Jan1=21000, Jan3=21060 → Jan2 = 21030 (linear midpoint)
        let h = make_history();
        let v = h.get_or_interpolate(Date::new(2024, 1, 2))?;
        assert!((v - 21030.0).abs() < 1e-9, "got {v}");
        Ok(())
    }

    #[test]
    fn test_get_or_interpolate_empty_returns_err() {
        let h = FixingHistory::empty(FixingKind::PriceIndex, Interpolator::Linear);
        assert!(h.get_or_interpolate(Date::new(2024, 1, 1)).is_err());
    }

    #[test]
    fn test_get_or_interpolate_out_of_range_returns_err() {
        let h = make_history();
        assert!(h.get_or_interpolate(Date::new(2023, 12, 31)).is_err());
    }

    #[test]
    fn test_get_or_interpolate_consistent_with_get_on_exact_dates() -> Result<()> {
        let h = make_history();
        for date in [Date::new(2024, 1, 1), Date::new(2024, 1, 3), Date::new(2024, 1, 5)] {
            let exact = h.get(date).unwrap();
            let interp = h.get_or_interpolate(date)?;
            assert!((exact - interp).abs() < 1e-12, "date={date} exact={exact} interp={interp}");
        }
        Ok(())
    }

    #[test]
    fn test_get_or_interpolate_from_hashmap_same_result() -> Result<()> {
        let mut map = HashMap::new();
        map.insert(Date::new(2024, 1, 1), 21000.0);
        map.insert(Date::new(2024, 1, 3), 21060.0);
        map.insert(Date::new(2024, 1, 5), 21120.0);
        let h = FixingHistory::from_hashmap(FixingKind::PriceIndex, Interpolator::Linear, map);
        let v = h.get_or_interpolate(Date::new(2024, 1, 2))?;
        assert!((v - 21030.0).abs() < 1e-9, "got {v}");
        Ok(())
    }

    #[test]
    fn test_get_or_interpolate_from_vecs_same_result() -> Result<()> {
        let dates = vec![Date::new(2024, 1, 1), Date::new(2024, 1, 3), Date::new(2024, 1, 5)];
        let values = vec![21000.0, 21060.0, 21120.0];
        let h = FixingHistory::from_vecs(FixingKind::PriceIndex, Interpolator::Linear, dates, values)?;
        let v = h.get_or_interpolate(Date::new(2024, 1, 2))?;
        assert!((v - 21030.0).abs() < 1e-9, "got {v}");
        Ok(())
    }

    // --- fill_gaps ---

    #[test]
    fn test_fill_gaps_fills_missing_dates() -> Result<()> {
        let h = make_history();
        let filled = h.fill_gaps()?;
        assert!(filled.get(Date::new(2024, 1, 2)).is_some());
        assert!(filled.get(Date::new(2024, 1, 4)).is_some());
        assert_eq!(filled.len(), 5);
        Ok(())
    }

    #[test]
    fn test_fill_gaps_preserves_existing_values() -> Result<()> {
        let h = make_history();
        let filled = h.fill_gaps()?;
        assert_eq!(filled.get(Date::new(2024, 1, 1)), Some(21000.0));
        assert_eq!(filled.get(Date::new(2024, 1, 3)), Some(21060.0));
        assert_eq!(filled.get(Date::new(2024, 1, 5)), Some(21120.0));
        Ok(())
    }

    #[test]
    fn test_fill_gaps_interpolated_value_matches_get_or_interpolate() -> Result<()> {
        let h = make_history();
        let filled = h.fill_gaps()?;
        let v_filled = filled.get(Date::new(2024, 1, 2)).unwrap();
        let v_interp = h.get_or_interpolate(Date::new(2024, 1, 2))?;
        assert!((v_filled - v_interp).abs() < 1e-9);
        Ok(())
    }

    #[test]
    fn test_fill_gaps_single_entry_unchanged() -> Result<()> {
        let dates = vec![Date::new(2024, 1, 1)];
        let values = vec![21000.0];
        let h = FixingHistory::from_vecs(FixingKind::PriceIndex, Interpolator::Linear, dates, values)?;
        let filled = h.fill_gaps()?;
        assert_eq!(filled.len(), 1);
        Ok(())
    }

    #[test]
    fn test_fill_gaps_returns_new_instance() -> Result<()> {
        let h = make_history();
        let filled = h.fill_gaps()?;
        assert_eq!(h.len(), 3);
        assert_eq!(filled.len(), 5);
        Ok(())
    }

    #[test]
    fn test_fill_gaps_cache_valid_after_fill() -> Result<()> {
        // filled instance should also interpolate correctly via its own cache
        let h = make_history();
        let filled = h.fill_gaps()?;
        let v = filled.get_or_interpolate(Date::new(2024, 1, 2))?;
        assert!((v - 21030.0).abs() < 1e-9, "got {v}");
        Ok(())
    }

    // --- from_rates ---

    #[test]
    fn test_from_rates_produces_price_index() {
        use crate::rates::interestrate::RateDefinition;
        let mut rates = HashMap::new();
        rates.insert(Date::new(2024, 1, 1), 0.02);
        rates.insert(Date::new(2024, 1, 2), 0.02);
        rates.insert(Date::new(2024, 1, 3), 0.02);
        let h = FixingHistory::from_rates(Interpolator::Linear, rates, RateDefinition::default());
        assert_eq!(h.kind, FixingKind::PriceIndex);
        // starts at 1000.0
        assert_eq!(h.get(Date::new(2024, 1, 1)), Some(1000.0));
        // index grows each day with rate 0.02 and yf = 1/360
        let yf = 1.0_f64 / 360.0;
        let expected_day2 = 1000.0 * (1.0 + 0.02 * yf);
        let expected_day3 = expected_day2 * (1.0 + 0.02 * yf);
        assert!((h.get(Date::new(2024, 1, 2)).unwrap() - expected_day2).abs() < 1e-10);
        assert!((h.get(Date::new(2024, 1, 3)).unwrap() - expected_day3).abs() < 1e-10);
    }

    // --- clone_preserves_cache ---

    #[test]
    fn test_entries_are_chronological() {
        let h = make_history();
        let dates: Vec<Date> = h.entries().keys().copied().collect();
        assert!(dates.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn test_clone_preserves_cache() -> Result<()> {
        let h = make_history();
        let h2 = h.clone();
        let v1 = h.get_or_interpolate(Date::new(2024, 1, 2))?;
        let v2 = h2.get_or_interpolate(Date::new(2024, 1, 2))?;
        assert!((v1 - v2).abs() < 1e-12);
        Ok(())
    }
}

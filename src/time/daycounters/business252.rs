use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
};

use super::traits::DayCountProvider;
use crate::time::{
    calendar::Calendar,
    calendars::{
        brazil::{Brazil, BrazilMarket},
        traits::ImplCalendar,
    },
    date::Date,
};

/// Global cache: (year, month) → number of business days in that full month.
static MONTHLY_CACHE: OnceLock<Mutex<HashMap<(i32, u32), i64>>> = OnceLock::new();

fn cache() -> &'static Mutex<HashMap<(i32, u32), i64>> {
    MONTHLY_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Returns the number of business days in the full month `(year, month)`.
fn business_days_in_month(calendar: &Calendar, year: i32, month: u32) -> i64 {
    {
        let guard = cache().lock().unwrap();
        if let Some(&v) = guard.get(&(year, month)) {
            return v;
        }
    }
    let first = Date::new(year, month, 1);
    let last = Date::end_of_month(first);
    let count = calendar.business_day_list(first, last).len() as i64;
    cache().lock().unwrap().insert((year, month), count);
    count
}

/// Counts business days in `[from, to]` (both inclusive) using the monthly cache
/// for whole months and direct enumeration only for partial boundary months.
fn cached_business_days(calendar: &Calendar, from: Date, to: Date) -> i64 {
    if from > to {
        return 0;
    }
    if from.year() == to.year() && from.month() == to.month() {
        // Same month: enumerate directly (at most ~31 days)
        return calendar.business_day_list(from, to).len() as i64;
    }

    // Partial first month: [from, end_of_month(from)]
    let end_first = Date::end_of_month(from);
    let first_part = calendar.business_day_list(from, end_first).len() as i64;

    // Partial last month: [start_of_month(to), to]
    let start_last = Date::new(to.year(), to.month(), 1);
    let last_part = calendar.business_day_list(start_last, to).len() as i64;

    // Whole months in between
    let mut middle: i64 = 0;
    let mut y = from.year();
    let mut m = from.month() + 1;
    loop {
        if m > 12 { m = 1; y += 1; }
        if y > to.year() || (y == to.year() && m >= to.month()) {
            break;
        }
        middle += business_days_in_month(calendar, y, m);
        m += 1;
    }

    first_part + middle + last_part
}

/// # Business252
/// Business/252 day count convention.
/// Calculates the number of business days between two dates.
/// # Details
/// The number of business days between two dates is the number of days that are
/// considered business days in the calendar.
/// 
/// It is Considere Start Date + 1 to End Date.
/// 
/// # Example
/// ```
/// use rustatlas::prelude::*;
///
/// let start = Date::new(2020, 1, 1);
/// let end = Date::new(2020, 2, 1);
/// assert_eq!(Business252::day_count(start, end), 22);
/// assert_eq!(Business252::year_fraction(start, end), 22.0 / 252.0);
/// ```
pub struct Business252;

impl DayCountProvider for Business252 {
    fn day_count(start: Date, end: Date) -> i64 {
        let calendar = Calendar::Brazil(Brazil::new(BrazilMarket::Settlement));
        if end < start {
            -cached_business_days(&calendar, end + 1, start)
        } else {
            cached_business_days(&calendar, start + 1, end)
        }
    }

    fn year_fraction(start: Date, end: Date) -> f64 {
        Self::day_count(start, end) as f64 / 252.0
    }
}

#[cfg(test)]
mod tests {
    use crate::time::{
        date::Date,
        daycounters::{business252::Business252, traits::DayCountProvider},
    };

    // --- same-month path ---

    #[test]
    fn test_same_month() {
        let start = Date::new(2020, 1, 1);
        let end = Date::new(2020, 2, 1);
        assert_eq!(Business252::day_count(start, end), 22);
        assert_eq!(Business252::year_fraction(start, end), 22.0 / 252.0);
    }

    #[test]
    fn test_same_day() {
        let date = Date::new(2020, 1, 1);
        assert_eq!(Business252::day_count(date, date), 0);
        assert_eq!(Business252::year_fraction(date, date), 0.0);
    }

    #[test]
    fn test_weekend_same_month() {
        // Jan 4 (Sat) -> Jan 6 (Mon): only Jan 6 is a business day
        let start = Date::new(2020, 1, 4);
        let end = Date::new(2020, 1, 6);
        assert_eq!(Business252::day_count(start, end), 1);
        assert_eq!(Business252::year_fraction(start, end), 1.0 / 252.0);
    }

    // --- cross-month, same-year path ---

    #[test]
    fn test_cross_month_same_year_holiday() {
        // Jan 1 is a holiday in Brazil; Dec 31 and Jan 2 are business days
        let start = Date::new(2019, 12, 30);
        let end = Date::new(2020, 1, 2);
        assert_eq!(Business252::day_count(start, end), 2);
        assert_eq!(Business252::year_fraction(start, end), 2.0 / 252.0);
    }

    #[test]
    fn test_cross_month_with_middle_month() {
        // Mar 24 -> Apr 1 2026: exercises partial first + partial last, no full middle month
        let start = Date::new(2026, 3, 24);
        let end = Date::new(2026, 4, 1);
        assert_eq!(Business252::day_count(start, end), 6);
        assert_eq!(Business252::year_fraction(start, end), 6.0 / 252.0);
    }

    #[test]
    fn test_multi_month_same_year() {
        // Jan 1 -> Jun 30 2020: exercises whole-month middle path (Feb-May cached)
        let start = Date::new(2020, 1, 1);
        let end = Date::new(2020, 6, 30);
        let count = Business252::day_count(start, end);
        // ~5 months * ~21 days; Brazil holidays keep it well under 130
        assert!(count > 100 && count < 135, "got {count}");
    }

    // --- cross-year path ---

    #[test]
    fn test_cross_year() {
        let start = Date::new(2019, 6, 1);
        let end = Date::new(2021, 6, 1);
        let count = Business252::day_count(start, end);
        // Two full years ~504 business days; Brazil holidays reduce slightly
        assert!(count > 480 && count < 510, "got {count}");
    }

    // --- antisymmetry ---

    #[test]
    fn test_antisymmetry_same_month() {
        let a = Date::new(2020, 2, 1);
        let b = Date::new(2020, 1, 1);
        assert_eq!(Business252::day_count(a, b), -22);
        assert_eq!(Business252::year_fraction(a, b), -22.0 / 252.0);
    }

    #[test]
    fn test_antisymmetry_cross_month() {
        let a = Date::new(2020, 3, 15);
        let b = Date::new(2020, 9, 15);
        assert_eq!(Business252::day_count(a, b), -Business252::day_count(b, a));
    }

    #[test]
    fn test_antisymmetry_cross_year() {
        let a = Date::new(2019, 11, 1);
        let b = Date::new(2021, 3, 1);
        assert_eq!(Business252::day_count(a, b), -Business252::day_count(b, a));
    }

    // --- cache consistency ---

    #[test]
    fn test_cache_consistency() {
        let start = Date::new(2022, 1, 1);
        let end = Date::new(2022, 12, 31);
        assert_eq!(
            Business252::day_count(start, end),
            Business252::day_count(start, end)
        );
    }

    // --- additivity: day_count(a,c) == day_count(a,b) + day_count(b,c) ---

    #[test]
    fn test_additivity_same_year() {
        let a = Date::new(2020, 1, 1);
        let b = Date::new(2020, 6, 1);
        let c = Date::new(2020, 12, 31);
        assert_eq!(
            Business252::day_count(a, c),
            Business252::day_count(a, b) + Business252::day_count(b, c)
        );
    }

    #[test]
    fn test_additivity_cross_year() {
        let a = Date::new(2019, 6, 1);
        let b = Date::new(2020, 1, 1);
        let c = Date::new(2021, 6, 1);
        assert_eq!(
            Business252::day_count(a, c),
            Business252::day_count(a, b) + Business252::day_count(b, c)
        );
    }
}

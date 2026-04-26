use crate::time::date::Date;

/// Trait for day count convention implementations.
///
/// Implementors compute the number of days and the year fraction between two dates
/// according to a specific convention (Actual/360, Actual/365, 30/360, Business/252, etc.).
pub trait DayCountProvider {
    /// Returns the number of days between `start` and `end` according to the convention.
    /// A negative value is returned when `end < start`.
    fn day_count(start: Date, end: Date) -> i64;

    /// Returns the year fraction between `start` and `end` according to the convention.
    /// Equivalent to `day_count(start, end) / basis` where `basis` depends on the convention.
    fn year_fraction(start: Date, end: Date) -> f64;
}

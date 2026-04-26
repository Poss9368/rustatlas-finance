use std::collections::BTreeMap;

use crate::{
    core::{
        meta::{DiscountFactorRequest, ExchangeRateRequest, ForwardRateRequest},
        traits::HasCurrency,
    },
    currencies::{enums::Currency, exchangerategeneration::ExchangeGenerationMethod},
    time::date::Date,
    utils::errors::Result,
};

use super::side::Side;

/// # InterestAccrual
/// Defines the accrual period and accrued interest calculation for coupon cashflows.
///
/// Implemented by `FixedRateCoupon`, `FloatingRateCoupon`, and any instrument
/// that aggregates coupons (`FixedRateInstrument`, `FloatingRateInstrument`, etc.).
///
/// **Not** implemented by non-coupon cashflows (`SimpleCashflow`, `IndexFxCashflow`).
///
/// ## Methods
/// - `accrual_start_date` / `accrual_end_date` — the period over which interest accrues.
/// - `accrued_amount(start, end)` — interest accrued between two dates (clipped to the accrual period).
/// - `accrued_amount_map` — daily accrual map from `accrual_start_date` to `accrual_end_date`.
///   Default implementation iterates day by day; override for performance if needed.
/// - `relevant_accrual_dates(start, end)` — clips `[start, end]` to the accrual period.
///   Returns `(Date::empty(), Date::empty())` if the ranges do not overlap.
///
pub trait InterestAccrual {
    fn accrual_start_date(&self) -> Result<Date>;
    fn accrual_end_date(&self) -> Result<Date>;
    fn accrued_amount(&self, start_date: Date, end_date: Date) -> Result<f64>;
    fn accrued_amount_map(&self) -> Result<BTreeMap<Date, f64>>;
    fn relevant_accrual_dates(&self, start_date: Date, end_date: Date) -> Result<(Date, Date)> {
        let accrual_start = self.accrual_start_date()?;
        let accrual_end = self.accrual_end_date()?;

        // Check if the ranges intersect
        if start_date <= accrual_end && end_date >= accrual_start {
            // The ranges intersect, so we find the relevant accrual dates
            let relevant_start = if accrual_start >= start_date {
                accrual_start
            } else {
                start_date
            };

            let relevant_end = if accrual_end <= end_date {
                accrual_end
            } else {
                end_date
            };

            Ok((relevant_start, relevant_end))
        } else {
            // The ranges do not intersect, so return Date::empty()
            Ok((Date::empty(), Date::empty()))
        }
    }
}

/// # RequiresFixingRate
/// Marks a coupon that needs a forward rate resolved before its amount can be computed.
///
/// Implemented only by `FloatingRateCoupon`. Calling `set_fixing_rate` stores the
/// resolved forward rate and recomputes the coupon amount.
///
/// ## Methods
/// - `set_fixing_rate` — stores the resolved forward rate and triggers amount recomputation.
/// - `fixing_start_date` / `fixing_end_date` — the observation window for the forward rate.
///   Typically equal to the accrual period, but can differ (e.g. in-arrears coupons).
///   Return `Ok(None)` for cashflow types that do not require a fixing.
pub trait RequiresFixingRate {
    fn set_fixing_rate(&mut self, fixing_rate: f64);

    fn fixing_start_date(&self) -> Result<Option<Date>>;

    fn fixing_end_date(&self) -> Result<Option<Date>>;
}

/// # RequiresFixingExchangeRate
/// Marks a cashflow that needs a spot FX rate resolved before its amount can be computed.
///
/// Intended for `IndexFxCashflow` — cashflows whose notional is expressed in a
/// reference currency and must be converted at a fixing rate.
///
/// Currently defined but not yet implemented on any cashflow type.
/// Reserved for future use.
pub trait RequiresFixingExchangeRate {
    fn set_fixing_exchange_rate(&mut self, fixing_exchange_rate: f64);
}

/// # Payable
/// Core trait for any cashflow that produces a payment.
///
/// Every variant of the `Cashflow` enum implements this trait.
///
/// ## Methods
/// - `amount` — the payment amount in `currency`. Returns `Err` if not yet computed
///   (e.g. a `FloatingRateCoupon` before `set_fixing_rate` is called).
/// - `side` — direction of the payment (`Pay` = outflow, `Receive` = inflow).
/// - `payment_date` — the calendar date on which the payment is made.
/// - `payment_currency` — the currency in which the payment is settled.
///   Defaults to `currency` if no explicit payment currency is set.
/// - `exchange_fixing_method` — how the FX rate is determined when
///   `payment_currency != currency`. `None` means no FX conversion needed.
pub trait Payable {
    fn amount(&self) -> Result<f64>;
    fn side(&self) -> Side;
    fn payment_date(&self) -> Date;
    fn payment_currency(&self) -> Result<Currency>;
    fn exchange_fixing_method(&self) -> Result<&Option<ExchangeGenerationMethod>>;
}

/// # Expires
/// Determines whether a cashflow has already been paid as of a given date.
///
/// A cashflow is considered expired when its `payment_date` is strictly before
/// the evaluation date (i.e. `payment_date < date`).
pub trait Expires {
    fn is_expired(&self, date: Date) -> bool;
}

/// # Scalable
/// Allows a cashflow or instrument to be scaled by a numeric factor.
///
/// Used by the ALM simulation engine to resize positions (e.g. apply a growth
/// factor or a redemption ratio). Scaling typically multiplies both the notional
/// and the pre-computed amount by `factor`.
pub trait Scalable {
    fn scale(&mut self, factor: f64) -> Result<()>;
}

/// # HasDiscountCurveId
/// Provides the ID of the discount curve used to present-value this cashflow.
///
/// The ID references an entry in `IndexStore`. Returns `Err` if no discount
/// curve has been assigned yet.
pub trait HasDiscountCurveId {
    fn discount_curve_id(&self) -> Result<usize>;
}

/// # HasForecastCurveId
/// Provides the ID of the forecast curve used to project the forward rate for
/// floating-rate coupons.
///
/// The ID references an entry in `IndexStore`. Returns `Err` for cashflow types
/// that do not use a forecast curve (`SimpleCashflow`, `FixedRateCoupon`,
/// `IndexFxCashflow`).
pub trait HasForecastCurveId {
    fn forecast_curve_id(&self) -> Result<usize>;
}

/// # Registrable
/// A cashflow that can generate market data requests for the pricing engine.
///
/// Before a cashflow can be priced, the `SimpleModel` resolves all required
/// market data (discount factors, forward rates, FX rates) by collecting
/// requests from each cashflow via this trait.
///
/// ## Supertrait requirements
/// - `HasDiscountCurveId` — to build the discount factor request.
/// - `HasForecastCurveId` — to build the forward rate request (floating coupons).
/// - `HasCurrency` — to build FX conversion requests.
///
/// ## Request methods
/// - `df_request` — discount factor needed to PV this cashflow.
/// - `fwd_request` — forward rate needed to fix a floating coupon. `None` for fixed/simple cashflows.
/// - `fx_request` — spot FX rate for currency conversion of the payment.
/// - `fx_fwd_request` — forward FX rate when `payment_currency != currency`.
/// - `fx_fixing_request` — FX fixing for indexed cashflows (`IndexFxCashflow`). `None` for others.
pub trait Registrable: HasDiscountCurveId + HasForecastCurveId + HasCurrency {
    fn id(&self) -> Result<usize>;
    fn set_id(&mut self, id: usize);
    fn df_request(&self) -> Result<Option<DiscountFactorRequest>>;
    fn fwd_request(&self) -> Result<Option<ForwardRateRequest>>;
    fn fx_request(&self) -> Result<Option<ExchangeRateRequest>>;
    fn fx_fwd_request(&self) -> Result<Option<ExchangeRateRequest>>;
    fn fx_fixing_request(&self) -> Result<Option<ExchangeRateRequest>>;
}

#[cfg(test)]
mod tests {
    use crate::{
        cashflows::fixedratecoupon::FixedRateCoupon,
        currencies::enums::Currency,
        rates::{enums::Compounding, interestrate::InterestRate},
        time::{daycounter::DayCounter, enums::Frequency},
    };

    use super::*;

    #[test]
    fn test_delta_accrued_amount_simple() {
        let notional = 10000.0;
        let rate = InterestRate::new(
            0.05,
            Compounding::Simple,
            Frequency::Annual,
            DayCounter::Thirty360,
        );
        let accrual_start_date = Date::new(2023, 1, 1);
        let accrual_end_date = Date::new(2023, 3, 31);
        let payment_date = Date::new(2023, 3, 31);
        let currency = Currency::JPY;

        let coupon = FixedRateCoupon::new(
            notional,
            rate,
            accrual_start_date,
            accrual_end_date,
            payment_date,
            currency,
            Side::Pay,
        );

        let mut start_date = Date::new(2023, 1, 1);
        let mut end_date = Date::new(2023, 3, 31);
        let mut accrued_amount =
            coupon.accrued_amount(start_date, end_date).unwrap() * Side::Pay.sign();
        assert!((accrued_amount - 125.0).abs() < 0.00001);

        start_date = Date::new(2023, 1, 15);
        end_date = Date::new(2023, 1, 16);
        accrued_amount = coupon.accrued_amount(start_date, end_date).unwrap() * Side::Pay.sign();
        assert!((accrued_amount - 125.0 / 90.0).abs() < 0.00001);
    }

    #[test]
    fn test_delta_accrued_amount_compounded() {
        let notional = 10000.0;
        let rate = InterestRate::new(
            0.05,
            Compounding::Compounded,
            Frequency::Annual,
            DayCounter::Thirty360,
        );
        let accrual_start_date = Date::new(2023, 1, 30);
        let accrual_end_date = Date::new(2023, 3, 31);
        let payment_date = Date::new(2023, 3, 31);
        let currency = Currency::JPY;

        let coupon = FixedRateCoupon::new(
            notional,
            rate,
            accrual_start_date,
            accrual_end_date,
            payment_date,
            currency,
            Side::Pay,
        );

        let start_date = Date::new(2023, 1, 30);
        let end_date = Date::new(2023, 3, 31);
        let accrued_amount = coupon.clone().accrued_amount(start_date, end_date).unwrap();
        // Thirty360: yf(Jan30 -> Mar31) = 60/360
        // accrued_amount includes side sign (Pay = -1)
        let yf = DayCounter::Thirty360.year_fraction(accrual_start_date, accrual_end_date);
        let expected = notional * ((1.0 + 0.05_f64).powf(yf) - 1.0) * Side::Pay.sign();
        assert!((accrued_amount - expected).abs() < 1e-8);
    }

    #[test]
    fn test_requires_fixing_rate_trait_defaults() {
        struct DummyFixing {
            start: Date,
            end: Date,
            fixing_rate: f64,
        }
        impl InterestAccrual for DummyFixing {
            fn accrual_start_date(&self) -> Result<Date> {
                Ok(self.start)
            }
            fn accrual_end_date(&self) -> Result<Date> {
                Ok(self.end)
            }
            fn accrued_amount(&self, _start_date: Date, _end_date: Date) -> Result<f64> {
                Ok(self.fixing_rate)
            }
            fn accrued_amount_map(&self) -> Result<BTreeMap<Date, f64>> {
                Ok(BTreeMap::new())
            }
        }
        impl RequiresFixingRate for DummyFixing {
            fn set_fixing_rate(&mut self, fixing_rate: f64) {
                self.fixing_rate = fixing_rate;
            }

            fn fixing_end_date(&self) -> Result<Option<Date>> {
                Ok(Some(self.end))
            }

            fn fixing_start_date(&self) -> Result<Option<Date>> {
                Ok(Some(self.start))
            }
        }

        let mut dummy = DummyFixing {
            start: Date::new(2023, 1, 1),
            end: Date::new(2023, 3, 31),
            fixing_rate: 0.0,
        };
        dummy.set_fixing_rate(0.07);
        assert_eq!(
            dummy.fixing_start_date().unwrap(),
            Some(Date::new(2023, 1, 1))
        );
        assert_eq!(
            dummy.fixing_end_date().unwrap(),
            Some(Date::new(2023, 3, 31))
        );
        assert_eq!(
            dummy
                .accrued_amount(Date::new(2023, 1, 1), Date::new(2023, 3, 31))
                .unwrap(),
            0.07
        );
    }

    #[test]
    fn test_payable_trait() {
        struct DummyPayable;
        impl Payable for DummyPayable {
            fn amount(&self) -> Result<f64> {
                Ok(100.0)
            }
            fn side(&self) -> Side {
                Side::Receive
            }
            fn payment_date(&self) -> Date {
                Date::new(2024, 1, 1)
            }
            fn payment_currency(&self) -> Result<Currency> {
                Ok(Currency::USD)
            }
            fn exchange_fixing_method(&self) -> Result<&Option<ExchangeGenerationMethod>> {
                Ok(&None)
            }
        }

        let dummy = DummyPayable;
        assert_eq!(dummy.amount().unwrap(), 100.0);
        assert_eq!(dummy.side(), Side::Receive);
        assert_eq!(dummy.payment_date(), Date::new(2024, 1, 1));
        assert_eq!(dummy.payment_currency().unwrap(), Currency::USD);
        assert_eq!(dummy.exchange_fixing_method().unwrap(), &None);
    }

    #[test]
    fn test_expires_trait() {
        struct DummyExpires(Date);
        impl Expires for DummyExpires {
            fn is_expired(&self, date: Date) -> bool {
                date > self.0
            }
        }
        let dummy = DummyExpires(Date::new(2023, 6, 30));
        // payment_date == date → not expired
        assert!(!dummy.is_expired(Date::new(2023, 6, 30)));
        // payment_date < date → expired
        assert!(dummy.is_expired(Date::new(2023, 7, 1)));
        // payment_date > date → not expired
        assert!(!dummy.is_expired(Date::new(2023, 6, 29)));
    }

    #[test]
    fn test_scalable_trait() {
        struct DummyScalable {
            value: f64,
        }
        impl Scalable for DummyScalable {
            fn scale(&mut self, factor: f64) -> Result<()> {
                self.value *= factor;
                Ok(())
            }
        }
        let mut dummy = DummyScalable { value: 10.0 };
        dummy.scale(2.5).unwrap();
        assert!((dummy.value - 25.0).abs() < 1e-8);
    }

    #[test]
    fn test_requires_fixing_rate_with_floating_coupon() {
        use crate::{
            cashflows::floatingratecoupon::FloatingRateCoupon, rates::enums::Compounding,
            rates::interestrate::RateDefinition, time::daycounter::DayCounter,
            time::enums::Frequency,
        };
        let rate_def = RateDefinition::new(
            DayCounter::Actual360,
            Compounding::Simple,
            Frequency::Annual,
        );
        let start = Date::new(2023, 1, 1);
        let end = Date::new(2023, 6, 30);
        let mut coupon = FloatingRateCoupon::new(
            10_000.0,
            0.01,
            start,
            end,
            end,
            rate_def,
            Currency::USD,
            Side::Receive,
        );
        // fixing dates default to accrual dates when not explicitly set
        assert_eq!(coupon.fixing_start_date().unwrap(), Some(start));
        assert_eq!(coupon.fixing_end_date().unwrap(), Some(end));
        // after overriding, fixing dates differ from accrual dates
        let fix_start = Date::new(2023, 1, 3);
        let fix_end = Date::new(2023, 7, 3);
        coupon.set_fixing_dates(fix_start, fix_end);
        assert_eq!(coupon.fixing_start_date().unwrap(), Some(fix_start));
        assert_eq!(coupon.fixing_end_date().unwrap(), Some(fix_end));
        // accrual dates are unchanged
        assert_eq!(coupon.accrual_start_date().unwrap(), start);
        assert_eq!(coupon.accrual_end_date().unwrap(), end);
    }

    #[test]
    fn test_relevant_accrual_dates() {
        let rate = InterestRate::new(
            0.05,
            Compounding::Simple,
            Frequency::Annual,
            DayCounter::Thirty360,
        );
        let coupon = FixedRateCoupon::new(
            1000.0,
            rate,
            Date::new(2023, 3, 1),
            Date::new(2023, 9, 1),
            Date::new(2023, 9, 1),
            Currency::USD,
            Side::Receive,
        );
        // query window fully inside accrual period
        let (d1, d2) = coupon
            .relevant_accrual_dates(Date::new(2023, 4, 1), Date::new(2023, 8, 1))
            .unwrap();
        assert_eq!(d1, Date::new(2023, 4, 1));
        assert_eq!(d2, Date::new(2023, 8, 1));
        // query window overlaps start — clipped to accrual_start
        let (d1, d2) = coupon
            .relevant_accrual_dates(Date::new(2023, 1, 1), Date::new(2023, 5, 1))
            .unwrap();
        assert_eq!(d1, Date::new(2023, 3, 1));
        assert_eq!(d2, Date::new(2023, 5, 1));
        // query window overlaps end — clipped to accrual_end
        let (d1, d2) = coupon
            .relevant_accrual_dates(Date::new(2023, 7, 1), Date::new(2023, 12, 1))
            .unwrap();
        assert_eq!(d1, Date::new(2023, 7, 1));
        assert_eq!(d2, Date::new(2023, 9, 1));
        // query window fully outside — no overlap
        let (d1, d2) = coupon
            .relevant_accrual_dates(Date::new(2023, 10, 1), Date::new(2023, 12, 1))
            .unwrap();
        assert_eq!(d1, Date::empty());
        assert_eq!(d2, Date::empty());
    }
}

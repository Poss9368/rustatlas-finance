use std::{
    collections::BTreeMap,
    fmt::{Display, Formatter},
};

use serde::{Deserialize, Serialize};

use crate::{
    cashflows::indexfxcashflow::IndexFxCashflow,
    core::{
        meta::{DiscountFactorRequest, ExchangeRateRequest, ForwardRateRequest},
        traits::HasCurrency,
    },
    currencies::{enums::Currency, exchangerategeneration::ExchangeGenerationMethod},
    time::date::Date,
    utils::errors::{AtlasError, Result},
};

use super::{
    fixedratecoupon::FixedRateCoupon,
    floatingratecoupon::FloatingRateCoupon,
    side::Side,
    simplecashflow::SimpleCashflow,
    traits::{
        HasDiscountCurveId, HasForecastCurveId, InterestAccrual, Payable, Registrable,
        RequiresFixingExchangeRate, RequiresFixingRate, Scalable,
    },
};

/// # Cashflow
/// The central enum of the cashflow system. Every financial instrument is composed
/// of a `Vec<Cashflow>` that the visitor pattern traverses to compute analytics.
///
/// ## Variants
/// - `Redemption` — principal repayment (outflow from borrower, inflow to lender).
/// - `Disbursement` — principal disbursement (inflow to borrower, outflow from lender).
/// - `FixedRateCoupon` — interest payment at a fixed rate over an accrual period.
/// - `FloatingRateCoupon` — interest payment at a floating rate; requires `FixingVisitor`
///   to resolve the forward rate before pricing.
/// - `IndexFxCashflow` — principal payment indexed to an FX rate; requires `FixingFxVisitor`
///   to resolve the FX rate before pricing.
///
/// ## Trait implementations
/// All variants implement `Payable`, `HasCurrency`, `HasDiscountCurveId`, `Registrable`,
/// and `Scalable` by delegating to the inner type.
/// `InterestAccrual` and `RequiresFixingRate` are implemented with variant-specific
/// behaviour (non-coupon variants return `Err` or `Ok(None)` respectively).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum Cashflow {
    Redemption(SimpleCashflow),
    Disbursement(SimpleCashflow),
    FixedRateCoupon(FixedRateCoupon),
    FloatingRateCoupon(FloatingRateCoupon),
    IndexFxCashflow(IndexFxCashflow),
}

/// Delegates a method call to the inner type of each `Cashflow` variant.
/// All variants must implement the method with the same signature.
///
/// Usage: `delegate!(self, method_name, arg1, arg2, ...)`
macro_rules! delegate {
    ($self:expr, $method:ident $(, $arg:expr)*) => {
        match $self {
            Cashflow::Redemption(c)         => c.$method($($arg),*),
            Cashflow::Disbursement(c)       => c.$method($($arg),*),
            Cashflow::FixedRateCoupon(c)    => c.$method($($arg),*),
            Cashflow::FloatingRateCoupon(c) => c.$method($($arg),*),
            Cashflow::IndexFxCashflow(c)    => c.$method($($arg),*),
        }
    };
}

impl Cashflow {
    pub fn set_discount_curve_id(&mut self, id: usize) {
        delegate!(self, set_discount_curve_id, id)
    }

    pub fn set_forecast_curve_id(&mut self, id: usize) {
        match self {
            Cashflow::FloatingRateCoupon(coupon) => coupon.set_forecast_curve_id(id),
            _ => (),
        }
    }
}

impl From<CashflowType> for String {
    fn from(cashflow_type: CashflowType) -> Self {
        match cashflow_type {
            CashflowType::Redemption => "Redemption".to_string(),
            CashflowType::Disbursement => "Disbursement".to_string(),
            CashflowType::FixedRateCoupon => "FixedRateCoupon".to_string(),
            CashflowType::FloatingRateCoupon => "FloatingRateCoupon".to_string(),
            CashflowType::IndexFxCashflow => "IndexFxCashflow".to_string(),
        }
    }
}

impl Payable for Cashflow {
    fn amount(&self) -> Result<f64> {
        delegate!(self, amount)
    }
    fn side(&self) -> Side {
        delegate!(self, side)
    }
    fn payment_date(&self) -> Date {
        delegate!(self, payment_date)
    }
    fn payment_currency(&self) -> Result<Currency> {
        delegate!(self, payment_currency)
    }
    fn exchange_fixing_method(&self) -> Result<&Option<ExchangeGenerationMethod>> {
        delegate!(self, exchange_fixing_method)
    }
}

impl HasCurrency for Cashflow {
    fn currency(&self) -> Result<Currency> {
        delegate!(self, currency)
    }
}

impl HasDiscountCurveId for Cashflow {
    fn discount_curve_id(&self) -> Result<usize> {
        delegate!(self, discount_curve_id)
    }
}

impl HasForecastCurveId for Cashflow {
    fn forecast_curve_id(&self) -> Result<usize> {
        delegate!(self, forecast_curve_id)
    }
}

impl Registrable for Cashflow {
    fn set_id(&mut self, id: usize) {
        delegate!(self, set_id, id)
    }
    fn id(&self) -> Result<usize> {
        delegate!(self, id)
    }
    fn df_request(&self) -> Result<Option<DiscountFactorRequest>> {
        delegate!(self, df_request)
    }
    fn fwd_request(&self) -> Result<Option<ForwardRateRequest>> {
        delegate!(self, fwd_request)
    }
    fn fx_request(&self) -> Result<Option<ExchangeRateRequest>> {
        delegate!(self, fx_request)
    }
    fn fx_fwd_request(&self) -> Result<Option<ExchangeRateRequest>> {
        delegate!(self, fx_fwd_request)
    }
    fn fx_fixing_request(&self) -> Result<Option<ExchangeRateRequest>> {
        delegate!(self, fx_fixing_request)
    }
}

impl InterestAccrual for Cashflow {
    fn accrual_end_date(&self) -> Result<Date> {
        match self {
            Cashflow::FixedRateCoupon(coupon) => coupon.accrual_end_date(),
            Cashflow::FloatingRateCoupon(coupon) => coupon.accrual_end_date(),
            Cashflow::Disbursement(_) | Cashflow::Redemption(_) | Cashflow::IndexFxCashflow(_) => {
                Err(AtlasError::InvalidValueErr(
                    "Disbursement, Redemption and IndexFxCashflow cashflows do not have an accrual end date"
                        .to_string(),
                ))
            }

        }
    }

    fn accrual_start_date(&self) -> Result<Date> {
        match self {
            Cashflow::FixedRateCoupon(coupon) => coupon.accrual_start_date(),
            Cashflow::FloatingRateCoupon(coupon) => coupon.accrual_start_date(),
            Cashflow::Disbursement(_) | Cashflow::Redemption(_) | Cashflow::IndexFxCashflow(_) => {
                Err(AtlasError::InvalidValueErr(
                    "Disbursement, Redemption and IndexFxCashflow cashflows do not have an accrual start date"
                        .to_string(),
                ))
            }
        }
    }

    fn accrued_amount(&self, start_date: Date, end_date: Date) -> Result<f64> {
        match self {
            Cashflow::FixedRateCoupon(coupon) => coupon.accrued_amount(start_date, end_date),
            Cashflow::FloatingRateCoupon(coupon) => coupon.accrued_amount(start_date, end_date),
            _ => Ok(0.0),
        }
    }

    fn accrued_amount_map(&self) -> Result<BTreeMap<Date, f64>> {
        match self {
            Cashflow::FixedRateCoupon(coupon) => coupon.accrued_amount_map(),
            Cashflow::FloatingRateCoupon(coupon) => coupon.accrued_amount_map(),
            _ => Ok(BTreeMap::new()),
        }
    }
}

impl RequiresFixingExchangeRate for Cashflow {
    fn set_fixing_exchange_rate(&mut self, fixing_exchange_rate: f64) {
        match self {
            Cashflow::IndexFxCashflow(cf) => cf.set_fixing_exchange_rate(fixing_exchange_rate),
            _ => (),
        }
    }
}

impl RequiresFixingRate for Cashflow {
    fn set_fixing_rate(&mut self, fixing_rate: f64) {
        match self {
            Cashflow::FloatingRateCoupon(coupon) => coupon.set_fixing_rate(fixing_rate),
            _ => (),
        }
    }

    fn fixing_start_date(&self) -> Result<Option<Date>> {
        match self {
            Cashflow::FloatingRateCoupon(coupon) => coupon.fixing_start_date(),
            _ => Ok(None),
        }
    }

    fn fixing_end_date(&self) -> Result<Option<Date>> {
        match self {
            Cashflow::FloatingRateCoupon(coupon) => coupon.fixing_end_date(),
            _ => Ok(None),
        }
    }
}

impl Scalable for Cashflow {
    fn scale(&mut self, factor: f64) -> Result<()> {
        delegate!(self, scale, factor)
    }
}

use colored::*;
impl Display for Cashflow {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        let amount = self.amount().unwrap_or(0.0);
        let currency = self.currency().map_err(|_| std::fmt::Error)?;
        let payment_currency = self.payment_currency().map_err(|_| std::fmt::Error)?;
        match self {
            Cashflow::Redemption(cashflow) => write!(
                f,
                "{} {} {} {} {} {} {} {} {}",
                "Pay date:".bold().yellow(),
                cashflow.payment_date().to_string().cyan(),
                "type:".bold().yellow(),
                "redemp".cyan(),
                " - ".white().bold(),
                "amount:".bold().yellow(),
                format!("{:.2} {} pay in {}", amount, currency, payment_currency).cyan(),
                "side:".bold().yellow(),
                format!("{:?}", cashflow.side()).cyan()
            ),
            Cashflow::Disbursement(cashflow) => write!(
                f,
                "{} {} {} {} {} {} {} {} {}",
                "Pay date:".bold().yellow(),
                cashflow.payment_date().to_string().cyan(),
                "type:".bold().yellow(),
                "disb".cyan(),
                " - ".white().bold(),
                "amount:".bold().yellow(),
                format!("{:.2} {} pay in {}", amount, currency, payment_currency).cyan(),
                "side:".bold().yellow(),
                format!("{:?}", cashflow.side()).cyan()
            ),
            Cashflow::FixedRateCoupon(coupon) => write!(
                f,
                "{} {} {} {} {} {} {} {} {} {} {} {} {}",
                "Pay date:".bold().yellow(),
                coupon.payment_date().to_string().cyan(),
                "type:".bold().yellow(),
                "fix cpn".cyan(),
                " - ".white().bold(),
                "amount:".bold().yellow(),
                format!("{:.2} {} pay in {}", amount, currency, payment_currency).cyan(),
                "side:".bold().yellow(),
                format!("{}", coupon.side()).cyan(),
                "rate:".bold().yellow(),
                format!("{:.5}", coupon.rate().rate()).cyan(),
                "acc ".bold().yellow(),
                format!(
                    "{} - {}",
                    coupon
                        .accrual_start_date()
                        .unwrap_or_else(|_| Date::empty()),
                    coupon.accrual_end_date().unwrap_or_else(|_| Date::empty())
                )
                .cyan()
            ),
            Cashflow::FloatingRateCoupon(coupon) => write!(
                f,
                "{} {} {} {} {} {} {} {} {} {} {} {} {} {} {}",
                "Pay date:".bold().yellow(),
                coupon.payment_date().to_string().cyan(),
                "type:".bold().yellow(),
                "float cpn".cyan(),
                " - ".white().bold(),
                "amount:".bold().yellow(),
                format!("{:.2} {} pay in {}", amount, currency, payment_currency).cyan(),
                "side:".bold().yellow(),
                format!("{}", coupon.side()).cyan(),
                "fix rate:".bold().yellow(),
                format!("{:.5}", coupon.fixing_rate().unwrap_or(0.0)).cyan(),
                "acc ".bold().yellow(),
                format!(
                    "{} - {}",
                    coupon
                        .accrual_start_date()
                        .unwrap_or_else(|_| Date::empty()),
                    coupon.accrual_end_date().unwrap_or_else(|_| Date::empty())
                )
                .cyan(),
                "fix ".bold().yellow(),
                format!(
                    "{} - {}",
                    coupon
                        .fixing_start_date()
                        .ok()
                        .flatten()
                        .unwrap_or_else(Date::empty),
                    coupon
                        .fixing_end_date()
                        .ok()
                        .flatten()
                        .unwrap_or_else(Date::empty)
                )
                .cyan()
            ),
            Cashflow::IndexFxCashflow(cashflow) => write!(
                f,
                "{} {} {} {} {} {} {} {} {}",
                "Pay date:".bold().yellow(),
                cashflow.payment_date().to_string().cyan(),
                "type:".bold().yellow(),
                "indexfx".cyan(),
                " - ".white().bold(),
                "amount: ".bold().yellow(),
                format!("{:.2} {} pay in {}", amount, currency, payment_currency).cyan(),
                "side:".bold().yellow(),
                format!("{:?}", cashflow.side()).cyan()
            ),
        }
    }
}

/// # CashflowType
/// Lightweight tag enum identifying the variant of a `Cashflow` without carrying data.
/// Useful for filtering, grouping, and serialization metadata.
///
/// Use `CashflowType::from(&cashflow)` to obtain the type of an existing cashflow.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CashflowType {
    Redemption,
    Disbursement,
    FixedRateCoupon,
    FloatingRateCoupon,
    IndexFxCashflow,
}

impl From<&Cashflow> for CashflowType {
    fn from(cf: &Cashflow) -> Self {
        match cf {
            Cashflow::Redemption(_) => CashflowType::Redemption,
            Cashflow::Disbursement(_) => CashflowType::Disbursement,
            Cashflow::FixedRateCoupon(_) => CashflowType::FixedRateCoupon,
            Cashflow::FloatingRateCoupon(_) => CashflowType::FloatingRateCoupon,
            Cashflow::IndexFxCashflow(_) => CashflowType::IndexFxCashflow,
        }
    }
}

#[cfg(test)]
mod tests {

    use crate::cashflows::side::Side;

    use super::*;

    #[test]
    fn serialization_test() {
        let cashflow = Cashflow::Redemption(SimpleCashflow::new(
            Date::new(2024, 1, 1),
            Currency::USD,
            Side::Receive,
        ));
        let serialized = serde_json::to_string(&cashflow).unwrap();
        println!("{}", serialized);

        let deserialized: Cashflow = serde_json::from_str(&serialized).unwrap();
        assert_eq!(cashflow, deserialized);
    }

    #[test]
    fn display_redemption_test() {
        let cashflow = Cashflow::Redemption(SimpleCashflow::new(
            Date::new(2024, 1, 1),
            Currency::USD,
            Side::Pay,
        ));
        let display = format!("{}", cashflow);
        assert!(display.contains("Pay date:"));
        assert!(display.contains("redemp"));
        assert!(display.contains("USD"));
    }

    #[test]
    fn scale_redemption_test() {
        let mut cashflow = Cashflow::Redemption(SimpleCashflow::new(
            Date::new(2024, 1, 1),
            Currency::USD,
            Side::Receive,
        ));
        assert!(cashflow.scale(2.0).is_ok());
    }

    #[test]
    fn set_and_get_discount_curve_id() {
        let mut cashflow = Cashflow::Redemption(SimpleCashflow::new(
            Date::new(2024, 1, 1),
            Currency::USD,
            Side::Receive,
        ));
        cashflow.set_discount_curve_id(42);
        assert_eq!(cashflow.discount_curve_id().unwrap(), 42);
    }

    #[test]
    fn cashflow_type_to_string() {
        assert_eq!(String::from(CashflowType::Redemption), "Redemption");
        assert_eq!(String::from(CashflowType::Disbursement), "Disbursement");
        assert_eq!(
            String::from(CashflowType::FixedRateCoupon),
            "FixedRateCoupon"
        );
        assert_eq!(
            String::from(CashflowType::FloatingRateCoupon),
            "FloatingRateCoupon"
        );
    }

    #[test]
    fn interest_accrual_error_on_redemption() {
        let cashflow = Cashflow::Redemption(SimpleCashflow::new(
            Date::new(2024, 1, 1),
            Currency::USD,
            Side::Receive,
        ));
        assert!(cashflow.accrual_start_date().is_err());
        assert!(cashflow.accrual_end_date().is_err());
    }

    #[test]
    fn requires_fixing_rate_none_on_redemption() {
        let cashflow = Cashflow::Redemption(SimpleCashflow::new(
            Date::new(2024, 1, 1),
            Currency::USD,
            Side::Receive,
        ));
        assert!(matches!(cashflow.fixing_start_date(), Ok(None)));
        assert!(matches!(cashflow.fixing_end_date(), Ok(None)));
    }

    #[test]
    fn cashflow_type_from_cashflow() {
        use crate::cashflows::{
            fixedratecoupon::FixedRateCoupon, floatingratecoupon::FloatingRateCoupon,
            indexfxcashflow::IndexFxCashflow,
        };
        use crate::rates::{
            enums::Compounding,
            interestrate::{InterestRate, RateDefinition},
        };
        use crate::time::{daycounter::DayCounter, enums::Frequency};

        let date = Date::new(2024, 1, 1);
        let rate = InterestRate::new(
            0.05,
            Compounding::Compounded,
            Frequency::Annual,
            DayCounter::Actual360,
        );
        let rate_def = RateDefinition::new(
            DayCounter::Actual360,
            Compounding::Simple,
            Frequency::Annual,
        );

        let redemption =
            Cashflow::Redemption(SimpleCashflow::new(date, Currency::USD, Side::Receive));
        let disbursement =
            Cashflow::Disbursement(SimpleCashflow::new(date, Currency::USD, Side::Pay));
        let fixed = Cashflow::FixedRateCoupon(FixedRateCoupon::new(
            1000.0,
            rate,
            date,
            date,
            date,
            Currency::USD,
            Side::Receive,
        ));
        let floating = Cashflow::FloatingRateCoupon(FloatingRateCoupon::new(
            1000.0,
            0.01,
            date,
            date,
            date,
            rate_def,
            Currency::USD,
            Side::Receive,
        ));
        let indexfx = Cashflow::IndexFxCashflow(IndexFxCashflow::new(
            1000.0,
            Currency::CLP,
            Currency::USD,
            date,
            Side::Receive,
        ));

        assert_eq!(CashflowType::from(&redemption), CashflowType::Redemption);
        assert_eq!(
            CashflowType::from(&disbursement),
            CashflowType::Disbursement
        );
        assert_eq!(CashflowType::from(&fixed), CashflowType::FixedRateCoupon);
        assert_eq!(
            CashflowType::from(&floating),
            CashflowType::FloatingRateCoupon
        );
        assert_eq!(CashflowType::from(&indexfx), CashflowType::IndexFxCashflow);
    }

    #[test]
    fn cashflow_type_to_string_all_variants() {
        assert_eq!(String::from(CashflowType::Redemption), "Redemption");
        assert_eq!(String::from(CashflowType::Disbursement), "Disbursement");
        assert_eq!(
            String::from(CashflowType::FixedRateCoupon),
            "FixedRateCoupon"
        );
        assert_eq!(
            String::from(CashflowType::FloatingRateCoupon),
            "FloatingRateCoupon"
        );
        assert_eq!(
            String::from(CashflowType::IndexFxCashflow),
            "IndexFxCashflow"
        );
    }

    #[test]
    fn set_forecast_curve_id_only_affects_floating() {
        use crate::cashflows::floatingratecoupon::FloatingRateCoupon;
        use crate::cashflows::traits::HasForecastCurveId;
        use crate::rates::enums::Compounding;
        use crate::rates::interestrate::RateDefinition;
        use crate::time::{daycounter::DayCounter, enums::Frequency};

        let date = Date::new(2024, 1, 1);
        let rate_def = RateDefinition::new(
            DayCounter::Actual360,
            Compounding::Simple,
            Frequency::Annual,
        );

        let mut floating = Cashflow::FloatingRateCoupon(FloatingRateCoupon::new(
            1000.0,
            0.01,
            date,
            date,
            date,
            rate_def,
            Currency::USD,
            Side::Receive,
        ));
        let mut redemption =
            Cashflow::Redemption(SimpleCashflow::new(date, Currency::USD, Side::Receive));

        floating.set_forecast_curve_id(99);
        assert_eq!(floating.forecast_curve_id().unwrap(), 99);

        // silently ignored for non-floating variants
        redemption.set_forecast_curve_id(99);
        assert!(redemption.forecast_curve_id().is_err());
    }

    #[test]
    fn display_all_variants() {
        use crate::cashflows::{
            fixedratecoupon::FixedRateCoupon, floatingratecoupon::FloatingRateCoupon,
            indexfxcashflow::IndexFxCashflow,
        };
        use crate::rates::{
            enums::Compounding,
            interestrate::{InterestRate, RateDefinition},
        };
        use crate::time::{daycounter::DayCounter, enums::Frequency};

        let date = Date::new(2024, 1, 1);
        let rate = InterestRate::new(
            0.05,
            Compounding::Compounded,
            Frequency::Annual,
            DayCounter::Actual360,
        );
        let rate_def = RateDefinition::new(
            DayCounter::Actual360,
            Compounding::Simple,
            Frequency::Annual,
        );

        let cases: Vec<(&str, Cashflow)> = vec![
            (
                "redemp",
                Cashflow::Redemption(
                    SimpleCashflow::new(date, Currency::USD, Side::Receive).with_amount(100.0),
                ),
            ),
            (
                "disb",
                Cashflow::Disbursement(
                    SimpleCashflow::new(date, Currency::USD, Side::Pay).with_amount(100.0),
                ),
            ),
            (
                "fix cpn",
                Cashflow::FixedRateCoupon(
                    FixedRateCoupon::new(
                        1000.0,
                        rate,
                        date,
                        date,
                        date,
                        Currency::USD,
                        Side::Receive,
                    )
                    .with_discount_curve_id(1),
                ),
            ),
            (
                "float cpn",
                Cashflow::FloatingRateCoupon(
                    FloatingRateCoupon::new(
                        1000.0,
                        0.01,
                        date,
                        date,
                        date,
                        rate_def,
                        Currency::USD,
                        Side::Receive,
                    )
                    .with_discount_curve_id(1),
                ),
            ),
            (
                "indexfx",
                Cashflow::IndexFxCashflow(
                    IndexFxCashflow::new(1000.0, Currency::CLP, Currency::USD, date, Side::Receive)
                        .with_discount_curve_id(1),
                ),
            ),
        ];

        for (expected_type, cf) in &cases {
            let display = format!("{}", cf);
            assert!(
                display.contains("Pay date:"),
                "missing 'Pay date:' for {}",
                expected_type
            );
            assert!(
                display.contains(expected_type),
                "missing type '{}'",
                expected_type
            );
        }
    }
}

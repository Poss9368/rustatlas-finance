use crate::{
    cashflows::{cashflow::Cashflow, traits::Payable},
    instruments::bonds::traits::HasYieldRate,
    models::traits::Model,
    rates::enums::Compounding,
    utils::errors::{AtlasError, Result},
    visitors::traits::{ConstVisit, HasCashflows},
};

/// Selects the duration variant computed by `YieldDurationConstVisitor`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum YieldDurationType {
    /// Rate sensitivity of price: `-1/P · dP/dy`, discounted at the instrument's yield rate.
    Modified,
    /// `(1 + y/N) · D_modified`. Requires `Compounded` compounding.
    Macaulay,
}

/// Calculates Modified or Macaulay duration using the yield rate embedded in the instrument.
///
/// Requires `T: HasCashflows + HasYieldRate`. The analytical derivative `dB/dy` is
/// delegated to `InterestRate::discount_factor_dr_from_yf` — no reimplementation here.
/// Use `DurationConstVisitor` instead when no yield rate is embedded in the instrument.
pub struct YieldDurationConstVisitor<'a> {
    model: &'a dyn Model,
    duration_type: YieldDurationType,
}

impl<'a> YieldDurationConstVisitor<'a> {
    pub fn new(model: &'a dyn Model) -> Self {
        YieldDurationConstVisitor {
            model,
            duration_type: YieldDurationType::Modified,
        }
    }

    pub fn with_duration_type(mut self, duration_type: YieldDurationType) -> Self {
        self.duration_type = duration_type;
        self
    }
}

impl<'a, T: HasCashflows + HasYieldRate> ConstVisit<T> for YieldDurationConstVisitor<'a> {
    type Output = Result<f64>;

    fn visit(&self, visitable: &T) -> Self::Output {
        let yield_rate = visitable
            .yield_rate()
            .ok_or_else(|| AtlasError::ValueNotSetErr("yield_rate not set on instrument".into()))?;

        match self.duration_type {
            YieldDurationType::Modified => self.modified(visitable, yield_rate),
            YieldDurationType::Macaulay => {
                if yield_rate.compounding() != Compounding::Compounded {
                    return Err(AtlasError::InvalidValueErr(
                        "Macaulay duration requires Compounded compounding".into(),
                    ));
                }
                let r = yield_rate.rate();
                let n = yield_rate.frequency() as i64 as f64;
                Ok((1.0 + r / n) * self.modified(visitable, yield_rate)?)
            }
        }
    }
}

impl<'a> YieldDurationConstVisitor<'a> {
    fn modified<T: HasCashflows + HasYieldRate>(
        &self,
        v: &T,
        yield_rate: crate::rates::interestrate::InterestRate,
    ) -> Result<f64> {
        let ref_date = self.model.reference_date();
        let dc = yield_rate.day_counter();

        let (p, dpdr) = v
            .cashflows()
            .try_fold((0.0_f64, 0.0_f64), |mut acc, cf| -> Result<_> {
                if matches!(cf, Cashflow::Disbursement(_)) || cf.payment_date() <= ref_date {
                    return Ok(acc);
                }
                let t = dc.year_fraction(ref_date, cf.payment_date());
                let c = cf.amount()? * cf.side().sign();
                acc.0 += c * yield_rate.discount_factor_from_yf(t);
                acc.1 += c * yield_rate.discount_factor_dr_from_yf(t);
                Ok(acc)
            })?;

        if p == 0.0 {
            return Ok(0.0);
        }
        Ok(-dpdr / p)
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        cashflows::side::Side,
        core::marketstore::MarketStore,
        currencies::enums::Currency,
        instruments::{
            bonds::traits::HasYieldRate, constructors::makefixedratebond::MakeFixedRateBond,
        },
        models::simplemodel::SimpleModel,
        rates::{
            enums::Compounding,
            interestrate::{InterestRate, RateDefinition},
            interestrateindex::iborindex::IborIndex,
            traits::HasReferenceDate,
            yieldtermstructure::flatforwardtermstructure::FlatForwardTermStructure,
        },
        time::{
            date::Date,
            daycounter::DayCounter,
            enums::{Frequency, TimeUnit},
            period::Period,
        },
        utils::errors::Result,
        visitors::traits::{ConstVisit, HasCashflows},
    };
    use std::sync::{Arc, RwLock};

    use super::*;

    fn create_store() -> Result<MarketStore> {
        let ref_date = Date::new(2021, 9, 1);
        let mut market_store = MarketStore::new(ref_date, Currency::USD);
        let discount_curve = Arc::new(FlatForwardTermStructure::new(
            ref_date,
            0.05,
            RateDefinition::default(),
        ));
        let index =
            IborIndex::new(discount_curve.reference_date()).with_term_structure(discount_curve);
        market_store
            .mut_index_store()
            .add_index(0, Arc::new(RwLock::new(index)))?;
        Ok(market_store)
    }

    fn build_bond() -> Result<impl HasCashflows + HasYieldRate> {
        let start = Date::new(2021, 9, 1);
        let end = start + Period::new(5, TimeUnit::Years);
        let coupon_rate = InterestRate::new(
            0.05,
            Compounding::Compounded,
            Frequency::Annual,
            DayCounter::Actual365,
        );
        let yield_rate = InterestRate::new(
            0.05,
            Compounding::Compounded,
            Frequency::Annual,
            DayCounter::Actual365,
        );
        MakeFixedRateBond::new()
            .with_start_date(start)
            .with_end_date(end)
            .with_payment_frequency(Frequency::Annual)
            .with_rate(coupon_rate)
            .with_yield_rate(yield_rate)
            .with_notional(100_000.0)
            .with_side(Side::Receive)
            .with_currency(Currency::USD)
            .bullet()
            .build()
    }

    #[test]
    fn test_modified_duration() -> Result<()> {
        let market_store = create_store()?;
        let model = SimpleModel::new(&market_store);
        let bond = build_bond()?;

        let d_mod = YieldDurationConstVisitor::new(&model).visit(&bond)?;
        assert!(d_mod > 1.0 && d_mod < 5.0, "modified duration = {}", d_mod);
        Ok(())
    }

    #[test]
    fn test_macaulay_duration() -> Result<()> {
        let market_store = create_store()?;
        let model = SimpleModel::new(&market_store);
        let bond = build_bond()?;

        let d_mod = YieldDurationConstVisitor::new(&model).visit(&bond)?;
        let d_mac = YieldDurationConstVisitor::new(&model)
            .with_duration_type(YieldDurationType::Macaulay)
            .visit(&bond)?;

        let yield_rate = bond.yield_rate().unwrap();
        let n = yield_rate.frequency() as i64 as f64;
        let expected = (1.0 + yield_rate.rate() / n) * d_mod;
        assert!(
            (d_mac - expected).abs() < 1e-10,
            "macaulay={}, expected={}",
            d_mac,
            expected
        );
        Ok(())
    }

    #[test]
    fn test_macaulay_requires_compounded() -> Result<()> {
        let market_store = create_store()?;
        let model = SimpleModel::new(&market_store);
        let start = Date::new(2021, 9, 1);
        let end = start + Period::new(5, TimeUnit::Years);
        let rate = InterestRate::new(
            0.05,
            Compounding::Continuous,
            Frequency::Annual,
            DayCounter::Actual365,
        );
        let bond = MakeFixedRateBond::new()
            .with_start_date(start)
            .with_end_date(end)
            .with_payment_frequency(Frequency::Annual)
            .with_rate(rate)
            .with_yield_rate(rate)
            .with_notional(100_000.0)
            .with_side(Side::Receive)
            .with_currency(Currency::USD)
            .bullet()
            .build()?;

        let result = YieldDurationConstVisitor::new(&model)
            .with_duration_type(YieldDurationType::Macaulay)
            .visit(&bond);
        assert!(result.is_err());
        Ok(())
    }
}

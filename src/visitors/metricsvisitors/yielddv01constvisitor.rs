use crate::{
    instruments::bonds::traits::{AmortizedCostAccrual, HasYieldRate},
    models::traits::Model,
    utils::errors::Result,
    visitors::{
        metricsvisitors::yielddurationconstvisitor::{YieldDurationConstVisitor, YieldDurationType},
        traits::{ConstVisit, HasCashflows},
    },
};

/// Calculates the DV01 of an instrument using its embedded yield rate.
///
/// `DV01 = D_modified(yield) · |dirty_price| · 0.0001`
///
/// Requires `T: HasCashflows + HasYieldRate + AmortizedCostAccrual`.
/// Use `DV01ConstVisitor` when no yield rate is embedded in the instrument.
pub struct YieldDV01ConstVisitor<'a> {
    model: &'a dyn Model,
}

impl<'a> YieldDV01ConstVisitor<'a> {
    pub fn new(model: &'a dyn Model) -> Self {
        YieldDV01ConstVisitor { model }
    }
}

impl<'a, T: HasCashflows + HasYieldRate + AmortizedCostAccrual> ConstVisit<T> for YieldDV01ConstVisitor<'a> {
    type Output = Result<f64>;

    fn visit(&self, visitable: &T) -> Self::Output {
        let d_mod = YieldDurationConstVisitor::new(self.model)
            .with_duration_type(YieldDurationType::Modified)
            .visit(visitable)?;

        let price = visitable.dirty_price(self.model.reference_date())?;

        Ok(d_mod * price.abs() * 0.0001)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, RwLock};

    use crate::{
        cashflows::side::Side,
        core::marketstore::MarketStore,
        currencies::enums::Currency,
        instruments::{
            bonds::traits::{AmortizedCostAccrual, HasYieldRate},
            constructors::makefixedratebond::MakeFixedRateBond,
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

    fn build_bond(notional: f64) -> Result<impl HasCashflows + HasYieldRate + AmortizedCostAccrual> {
        let start = Date::new(2021, 9, 1);
        let end = start + Period::new(10, TimeUnit::Years);
        let rate = InterestRate::new(
            0.05,
            Compounding::Compounded,
            Frequency::Annual,
            DayCounter::Actual365,
        );
        MakeFixedRateBond::new()
            .with_start_date(start)
            .with_end_date(end)
            .with_payment_frequency(Frequency::Annual)
            .with_rate(rate)
            .with_yield_rate(rate)
            .with_notional(notional)
            .with_side(Side::Receive)
            .with_currency(Currency::USD)
            .bullet()
            .build()
    }

    #[test]
    fn test_yield_dv01_positive() -> Result<()> {
        let market_store = create_store()?;
        let model = SimpleModel::new(&market_store);
        let bond = build_bond(100_000.0)?;

        let dv01 = YieldDV01ConstVisitor::new(&model).visit(&bond)?;
        assert!(dv01 > 0.0, "yield dv01 = {}", dv01);
        Ok(())
    }

    #[test]
    fn test_yield_dv01_scales_with_notional() -> Result<()> {
        let market_store = create_store()?;
        let model = SimpleModel::new(&market_store);

        let dv01_100k = YieldDV01ConstVisitor::new(&model).visit(&build_bond(100_000.0)?)?;
        let dv01_200k = YieldDV01ConstVisitor::new(&model).visit(&build_bond(200_000.0)?)?;

        assert!(
            (dv01_200k - 2.0 * dv01_100k).abs() < 1e-6,
            "yield dv01 should scale linearly with notional"
        );
        Ok(())
    }

    #[test]
    fn test_yield_dv01_equals_duration_times_price() -> Result<()> {
        use crate::visitors::metricsvisitors::yielddurationconstvisitor::{
            YieldDurationConstVisitor, YieldDurationType,
        };

        let market_store = create_store()?;
        let model = SimpleModel::new(&market_store);
        let bond = build_bond(100_000.0)?;

        let d_mod = YieldDurationConstVisitor::new(&model)
            .with_duration_type(YieldDurationType::Modified)
            .visit(&bond)?;
        let price = bond.dirty_price(model.reference_date())?;
        let expected = d_mod * price.abs() * 0.0001;

        let dv01 = YieldDV01ConstVisitor::new(&model).visit(&bond)?;
        assert!((dv01 - expected).abs() < 1e-10, "dv01={}, expected={}", dv01, expected);
        Ok(())
    }
}

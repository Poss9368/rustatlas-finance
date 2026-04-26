use crate::{
    models::traits::Model,
    rates::{
        enums::Compounding,
        interestrate::RateDefinition,
    },
    time::{
        daycounter::DayCounter,
        enums::Frequency,
    },
    utils::errors::Result,
    visitors::{
        metricsvisitors::durationconstvisitor::{DurationConstVisitor, DurationType},
        npvvisitors::npvconstvisitor::NPVConstVisitor,
        traits::{ConstVisit, HasCashflows},
    },
};

/// Calculates the DV01 (dollar value of 1 basis point) using the market curve.
///
/// `DV01 = D_modified · |P| · 0.0001`
///
/// Both `D_modified` and `P` are computed from the model's discount factors.
/// The rate convention for `dB/dr` is configurable via `with_rate_definition`
/// (default: Continuous/Annual/Actual365).
pub struct DV01ConstVisitor<'a> {
    model: &'a dyn Model,
    rate_definition: RateDefinition,
}

impl<'a> DV01ConstVisitor<'a> {
    pub fn new(model: &'a dyn Model) -> Self {
        DV01ConstVisitor {
            model,
            rate_definition: RateDefinition::new(
                DayCounter::Actual365,
                Compounding::Continuous,
                Frequency::Annual,
            ),
        }
    }

    pub fn with_rate_definition(mut self, rate_definition: RateDefinition) -> Self {
        self.rate_definition = rate_definition;
        self
    }
}

impl<'a, T: HasCashflows> ConstVisit<T> for DV01ConstVisitor<'a> {
    type Output = Result<f64>;

    fn visit(&self, visitable: &T) -> Self::Output {
        let d_mod = DurationConstVisitor::new(self.model)
            .with_duration_type(DurationType::Modified)
            .with_rate_definition(self.rate_definition)
            .visit(visitable)?;

        let price = NPVConstVisitor::new(self.model, false).visit(visitable)?;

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
        instruments::constructors::makefixedrateinstrument::MakeFixedRateInstrument,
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
        visitors::traits::ConstVisit,
    };

    use super::*;

    fn create_store() -> Result<MarketStore> {
        let ref_date = Date::new(2021, 9, 1);
        let mut market_store = MarketStore::new(ref_date, Currency::USD);
        let discount_curve = Arc::new(FlatForwardTermStructure::new(
            ref_date,
            0.05,
            RateDefinition::new(
                DayCounter::Actual365,
                Compounding::Continuous,
                Frequency::Annual,
            ),
        ));
        let index =
            IborIndex::new(discount_curve.reference_date()).with_term_structure(discount_curve);
        market_store
            .mut_index_store()
            .add_index(0, Arc::new(RwLock::new(index)))?;
        Ok(market_store)
    }

    fn build_instrument(market_store: &MarketStore, notional: f64) -> Result<impl HasCashflows> {
        let ref_date = market_store.reference_date();
        let rate = InterestRate::new(
            0.05,
            Compounding::Continuous,
            Frequency::Annual,
            DayCounter::Actual365,
        );
        MakeFixedRateInstrument::new()
            .with_start_date(ref_date)
            .with_end_date(ref_date + Period::new(10, TimeUnit::Years))
            .with_rate(rate)
            .with_payment_frequency(Frequency::Annual)
            .with_side(Side::Receive)
            .with_currency(Currency::USD)
            .bullet()
            .with_discount_curve_id(Some(0))
            .with_notional(notional)
            .build()
    }

    #[test]
    fn test_dv01_positive() -> Result<()> {
        let market_store = create_store()?;
        let model = SimpleModel::new(&market_store);
        let instrument = build_instrument(&market_store, 100_000.0)?;

        let dv01 = DV01ConstVisitor::new(&model).visit(&instrument)?;
        // DV01 of a receiver should be positive (price falls when rates rise)
        assert!(dv01 > 0.0, "dv01 = {}", dv01);
        Ok(())
    }

    #[test]
    fn test_dv01_scales_with_notional() -> Result<()> {
        let market_store = create_store()?;
        let model = SimpleModel::new(&market_store);

        let dv01_100k = DV01ConstVisitor::new(&model)
            .visit(&build_instrument(&market_store, 100_000.0)?)?;
        let dv01_200k = DV01ConstVisitor::new(&model)
            .visit(&build_instrument(&market_store, 200_000.0)?)?;

        assert!((dv01_200k - 2.0 * dv01_100k).abs() < 1e-6, "dv01 should scale linearly with notional");
        Ok(())
    }

    #[test]
    fn test_dv01_equals_duration_times_price() -> Result<()> {
        use crate::visitors::metricsvisitors::durationconstvisitor::{
            DurationConstVisitor, DurationType,
        };
        use crate::visitors::npvvisitors::npvconstvisitor::NPVConstVisitor;

        let market_store = create_store()?;
        let model = SimpleModel::new(&market_store);
        let instrument = build_instrument(&market_store, 100_000.0)?;

        let d_mod = DurationConstVisitor::new(&model)
            .with_duration_type(DurationType::Modified)
            .visit(&instrument)?;
        let price = NPVConstVisitor::new(&model, false).visit(&instrument)?;
        let expected = d_mod * price.abs() * 0.0001;

        let dv01 = DV01ConstVisitor::new(&model).visit(&instrument)?;
        assert!((dv01 - expected).abs() < 1e-10, "dv01={}, expected={}", dv01, expected);
        Ok(())
    }
}

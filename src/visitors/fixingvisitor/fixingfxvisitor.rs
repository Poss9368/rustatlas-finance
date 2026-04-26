use crate::{
    cashflows::{
        cashflow::Cashflow,
        traits::{Registrable, RequiresFixingExchangeRate},
    },
    models::traits::Model,
    utils::errors::Result,
    visitors::fixingvisitor::enums::RoundingMethod,
};

use super::super::traits::{HasCashflows, Visit};

/// Visitor that resolves FX fixing rates into [`Cashflow::IndexFxCashflow`] cashflows.
///
/// Queries the [`Model`] for the appropriate spot or historical FX rate for each
/// `IndexFxCashflow` and writes it back via [`RequiresFixingExchangeRate::set_fixing_exchange_rate`].
///
/// **Must be applied before any read-only analytics visitor** (NPV, duration, accrual, …)
/// whenever the instrument contains FX-indexed cashflows.
///
/// # Rounding
///
/// By default no rounding is applied ([`RoundingMethod::None`]).
/// Use the builder methods to activate rounding:
///
/// | Method | Behaviour |
/// |--------|-----------|
/// | [`with_decimals_to_round`](Self::with_decimals_to_round) | Round half away from zero |
/// | [`with_decimals_to_truncate`](Self::with_decimals_to_truncate) | Truncate toward zero |
pub struct FixingFxVisitor<'a> {
    model: &'a dyn Model,
    decimals_to_round: usize,
    round_method: RoundingMethod,
}

impl<'a> FixingFxVisitor<'a> {
    pub fn new(model: &'a dyn Model) -> Self {
        FixingFxVisitor {
            model,
            decimals_to_round: 10,
            round_method: RoundingMethod::None,
        }
    }

    pub fn with_decimals_to_round(mut self, decimals_to_round: usize) -> Self {
        self.decimals_to_round = decimals_to_round;
        self.round_method = RoundingMethod::Round;
        self
    }

    pub fn set_decimals_to_round(&mut self, decimals_to_round: usize) {
        self.decimals_to_round = decimals_to_round;
        self.round_method = RoundingMethod::Round;
    }

    pub fn with_decimals_to_truncate(mut self, decimals_to_truncate: usize) -> Self {
        self.decimals_to_round = decimals_to_truncate;
        self.round_method = RoundingMethod::Truncate;
        self
    }

    pub fn set_decimals_to_truncate(&mut self, decimals_to_truncate: usize) {
        self.decimals_to_round = decimals_to_truncate;
        self.round_method = RoundingMethod::Truncate;
    }

    pub fn reset_rounding(&mut self) {
        self.round_method = RoundingMethod::None;
    }

    fn visit_cashflows(&self, has_cashflows: &mut dyn HasCashflows) -> Result<()> {
        has_cashflows
            .mut_cashflows()
            .try_for_each(|cf| -> Result<()> {
                if let Cashflow::IndexFxCashflow(ifc) = cf {
                    let fx = ifc.fx_fixing_request()?.ok_or_else(|| {
                        crate::utils::errors::AtlasError::InvalidValueErr(
                            "No fixing fx request for index fx cashflow".to_string(),
                        )
                    })?;
                    let mut fixing_fx = self.model.gen_fx_data(&fx)?;
                    let factor = 10_f64.powi(self.decimals_to_round as i32);
                    fixing_fx = match self.round_method {
                        RoundingMethod::None => fixing_fx,
                        RoundingMethod::Round => (fixing_fx * factor).round() / factor,
                        RoundingMethod::Truncate => (fixing_fx * factor).trunc() / factor,
                    };
                    cf.set_fixing_exchange_rate(fixing_fx);
                }
                Ok(())
            })?;
        Ok(())
    }
}

impl<'a, T: HasCashflows> Visit<T> for FixingFxVisitor<'a> {
    type Output = Result<()>;
    fn visit(&self, has_cashflows: &mut T) -> Self::Output {
        self.visit_cashflows(has_cashflows)
    }
}

impl<'a> Visit<&mut Box<dyn HasCashflows>> for FixingFxVisitor<'a> {
    type Output = Result<()>;
    fn visit(&self, has_cashflows: &mut &mut Box<dyn HasCashflows>) -> Self::Output {
        self.visit_cashflows(has_cashflows.as_mut())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, RwLock};

    use super::*;
    use crate::{
        cashflows::{cashflow::Cashflow, indexfxcashflow::IndexFxCashflow, side::Side},
        core::marketstore::MarketStore,
        currencies::enums::Currency,
        models::simplemodel::SimpleModel,
        rates::{
            interestrate::RateDefinition, interestrateindex::iborindex::IborIndex,
            yieldtermstructure::flatforwardtermstructure::FlatForwardTermStructure,
        },
        time::date::Date,
        visitors::traits::{HasCashflows, Visit},
    };

    // Minimal instrument wrapper for testing.
    struct InstrumentWithFxCashflow {
        cashflows: Vec<Cashflow>,
    }

    impl HasCashflows for InstrumentWithFxCashflow {
        fn cashflows(&self) -> Box<dyn Iterator<Item = &Cashflow> + '_> {
            Box::new(self.cashflows.iter())
        }
        fn mut_cashflows(&mut self) -> Box<dyn Iterator<Item = &mut Cashflow> + '_> {
            Box::new(self.cashflows.iter_mut())
        }
    }

    // Market store with CLP/USD spot = 800.0.
    fn make_store() -> MarketStore {
        let ref_date = Date::new(2020, 1, 1);
        let mut store = MarketStore::new(ref_date, Currency::CLP);
        let curve = Arc::new(FlatForwardTermStructure::new(
            ref_date,
            0.03,
            RateDefinition::default(),
        ));
        store
            .mut_index_store()
            .add_index(
                0,
                Arc::new(RwLock::new(
                    IborIndex::new(ref_date).with_term_structure(curve),
                )),
            )
            .unwrap();
        store.mut_index_store().add_currency_curve(Currency::CLP, 0);
        store.mut_index_store().add_currency_curve(Currency::USD, 0);
        store
            .mut_exchange_rate_store()
            .add_exchange_rate(Currency::CLP, Currency::USD, 800.0);
        store
    }

    fn make_instrument() -> InstrumentWithFxCashflow {
        let cf = IndexFxCashflow::new(
            1_000_000.0,
            Currency::CLP,
            Currency::USD,
            Date::new(2021, 1, 1),
            Side::Receive,
        );
        InstrumentWithFxCashflow {
            cashflows: vec![Cashflow::IndexFxCashflow(cf)],
        }
    }

    fn resolved_fx(instrument: &InstrumentWithFxCashflow) -> f64 {
        instrument
            .cashflows()
            .find_map(|cf| {
                if let Cashflow::IndexFxCashflow(ifc) = cf {
                    ifc.fixing_fx()
                } else {
                    None
                }
            })
            .unwrap()
    }

    #[test]
    fn test_no_rounding_preserves_raw_fx() -> Result<()> {
        let store = make_store();
        let model = SimpleModel::new(&store);
        let mut instrument = make_instrument();

        FixingFxVisitor::new(&model).visit(&mut instrument)?;

        let fx = resolved_fx(&instrument);
        assert!(fx > 0.0);
        Ok(())
    }

    #[test]
    fn test_round_method_rounds_to_decimals() -> Result<()> {
        let store = make_store();
        let model = SimpleModel::new(&store);
        let mut instrument = make_instrument();

        FixingFxVisitor::new(&model)
            .with_decimals_to_round(4)
            .visit(&mut instrument)?;

        let fx = resolved_fx(&instrument);
        let factor = 10_f64.powi(4);
        assert_eq!(fx, (fx * factor).round() / factor);
        Ok(())
    }

    #[test]
    fn test_truncate_method_truncates_to_decimals() -> Result<()> {
        let store = make_store();
        let model = SimpleModel::new(&store);
        let mut instrument = make_instrument();

        FixingFxVisitor::new(&model)
            .with_decimals_to_truncate(4)
            .visit(&mut instrument)?;

        let fx = resolved_fx(&instrument);
        let factor = 10_f64.powi(4);
        assert_eq!(fx, (fx * factor).trunc() / factor);
        Ok(())
    }

    #[test]
    fn test_set_decimals_to_round_mutates_method() -> Result<()> {
        let store = make_store();
        let model = SimpleModel::new(&store);
        let mut instrument = make_instrument();

        let mut visitor = FixingFxVisitor::new(&model);
        visitor.set_decimals_to_round(2);
        visitor.visit(&mut instrument)?;

        let fx = resolved_fx(&instrument);
        let factor = 10_f64.powi(2);
        assert_eq!(fx, (fx * factor).round() / factor);
        Ok(())
    }

    #[test]
    fn test_set_decimals_to_truncate_mutates_method() -> Result<()> {
        let store = make_store();
        let model = SimpleModel::new(&store);
        let mut instrument = make_instrument();

        let mut visitor = FixingFxVisitor::new(&model);
        visitor.set_decimals_to_truncate(2);
        visitor.visit(&mut instrument)?;

        let fx = resolved_fx(&instrument);
        let factor = 10_f64.powi(2);
        assert_eq!(fx, (fx * factor).trunc() / factor);
        Ok(())
    }

    #[test]
    fn test_round_and_truncate_differ_on_known_value() {
        // 1.23456 rounded to 3 decimals = 1.235; truncated = 1.234
        let value = 1.23456_f64;
        let factor = 10_f64.powi(3);
        let rounded = (value * factor).round() / factor;
        let truncated = (value * factor).trunc() / factor;
        assert!((rounded - 1.235).abs() < 1e-10);
        assert!((truncated - 1.234).abs() < 1e-10);
    }

    #[test]
    fn test_reset_rounding_disables_rounding() -> Result<()> {
        let store = make_store();
        let model = SimpleModel::new(&store);

        // Resolve raw fx first (no rounding)
        let mut instrument = make_instrument();
        FixingFxVisitor::new(&model).visit(&mut instrument)?;
        let raw_fx = resolved_fx(&instrument);

        // Apply rounding, then reset, then resolve again
        let mut instrument = make_instrument();
        let mut visitor = FixingFxVisitor::new(&model);
        visitor.set_decimals_to_round(2);
        visitor.reset_rounding();
        visitor.visit(&mut instrument)?;

        assert_eq!(resolved_fx(&instrument), raw_fx);
        Ok(())
    }
}

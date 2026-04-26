use crate::{
    cashflows::{cashflow::Cashflow, traits::RequiresFixingRate},
    models::traits::Model,
    utils::errors::Result,
    visitors::fixingvisitor::enums::RoundingMethod,
};

use super::super::traits::{HasCashflows, Visit};

/// Visitor that resolves forward rates into [`Cashflow::FloatingRateCoupon`] cashflows.
///
/// Queries the [`Model`] for the forward rate for each `FloatingRateCoupon` and writes
/// it back via [`RequiresFixingRate::set_fixing_rate`].
///
/// **Must be applied before any read-only analytics visitor** (NPV, duration, accrual, …)
/// whenever the instrument contains floating-rate cashflows.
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
pub struct FixingVisitor<'a> {
    model: &'a dyn Model,
    decimals_to_round: usize,
    round_method: RoundingMethod,
}

impl<'a> FixingVisitor<'a> {
    pub fn new(model: &'a dyn Model) -> Self {
        FixingVisitor {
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
                if let Cashflow::FloatingRateCoupon(frcf) = cf {
                    let fwd = frcf.fixing_request()?;
                    let mut fixing_rate = self.model.gen_fwd_data(&fwd)?;
                    let factor = 10_f64.powi(self.decimals_to_round as i32);
                    fixing_rate = match self.round_method {
                        RoundingMethod::None => fixing_rate,
                        RoundingMethod::Round => (fixing_rate * factor).round() / factor,
                        RoundingMethod::Truncate => (fixing_rate * factor).trunc() / factor,
                    };
                    frcf.set_fixing_rate(fixing_rate);
                }
                Ok(())
            })?;
        Ok(())
    }
}

/// [`Visit`] implementation for concrete types that implement [`HasCashflows`].
impl<'a, T: HasCashflows> Visit<T> for FixingVisitor<'a> {
    type Output = Result<()>;
    fn visit(&self, has_cashflows: &mut T) -> Self::Output {
        self.visit_cashflows(has_cashflows)
    }
}

/// [`Visit`] implementation for boxed [`HasCashflows`] trait objects.
impl<'a> Visit<&mut Box<dyn HasCashflows>> for FixingVisitor<'a> {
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
        cashflows::{
            cashflow::Cashflow, floatingratecoupon::FloatingRateCoupon, side::Side,
        },
        core::marketstore::MarketStore,
        currencies::enums::Currency,
        models::simplemodel::SimpleModel,
        rates::{
            interestrate::RateDefinition,
            interestrateindex::iborindex::IborIndex,
            yieldtermstructure::flatforwardtermstructure::FlatForwardTermStructure,
            enums::Compounding,
        },
        time::{date::Date, daycounter::DayCounter, enums::Frequency},
        visitors::traits::{HasCashflows, Visit},
    };

    struct InstrumentWithFloatingCoupon {
        cashflows: Vec<Cashflow>,
    }

    impl HasCashflows for InstrumentWithFloatingCoupon {
        fn cashflows(&self) -> Box<dyn Iterator<Item = &Cashflow> + '_> {
            Box::new(self.cashflows.iter())
        }
        fn mut_cashflows(&mut self) -> Box<dyn Iterator<Item = &mut Cashflow> + '_> {
            Box::new(self.cashflows.iter_mut())
        }
    }

    // Market store with a flat forward curve at 3% on index 0.
    fn make_store() -> MarketStore {
        let ref_date = Date::new(2020, 1, 1);
        let mut store = MarketStore::new(ref_date, Currency::USD);
        let curve = Arc::new(FlatForwardTermStructure::new(
            ref_date,
            0.03,
            RateDefinition::default(),
        ));
        store
            .mut_index_store()
            .add_index(0, Arc::new(RwLock::new(IborIndex::new(ref_date).with_term_structure(curve))))
            .unwrap();
        store
    }

    fn make_instrument() -> InstrumentWithFloatingCoupon {
        let start = Date::new(2020, 1, 1);
        let end = Date::new(2021, 1, 1);
        let rate_def = RateDefinition::new(DayCounter::Actual360, Compounding::Simple, Frequency::Annual);
        let cf = FloatingRateCoupon::new(
            1_000_000.0, 0.0, start, end, end, rate_def, Currency::USD, Side::Receive,
        )
        .with_forecast_curve_id(0)
        .with_discount_curve_id(0);
        InstrumentWithFloatingCoupon {
            cashflows: vec![Cashflow::FloatingRateCoupon(cf)],
        }
    }

    fn resolved_rate(instrument: &InstrumentWithFloatingCoupon) -> f64 {
        instrument.cashflows().find_map(|cf| {
            if let Cashflow::FloatingRateCoupon(frc) = cf {
                frc.fixing_rate()
            } else {
                None
            }
        }).unwrap()
    }

    #[test]
    fn test_no_rounding_preserves_raw_rate() -> Result<()> {
        let store = make_store();
        let model = SimpleModel::new(&store);
        let mut instrument = make_instrument();

        FixingVisitor::new(&model).visit(&mut instrument)?;

        assert!(resolved_rate(&instrument) > 0.0);
        Ok(())
    }

    #[test]
    fn test_round_method_rounds_to_decimals() -> Result<()> {
        let store = make_store();
        let model = SimpleModel::new(&store);
        let mut instrument = make_instrument();

        FixingVisitor::new(&model)
            .with_decimals_to_round(4)
            .visit(&mut instrument)?;

        let rate = resolved_rate(&instrument);
        let factor = 10_f64.powi(4);
        assert_eq!(rate, (rate * factor).round() / factor);
        Ok(())
    }

    #[test]
    fn test_truncate_method_truncates_to_decimals() -> Result<()> {
        let store = make_store();
        let model = SimpleModel::new(&store);
        let mut instrument = make_instrument();

        FixingVisitor::new(&model)
            .with_decimals_to_truncate(4)
            .visit(&mut instrument)?;

        let rate = resolved_rate(&instrument);
        let factor = 10_f64.powi(4);
        assert_eq!(rate, (rate * factor).trunc() / factor);
        Ok(())
    }

    #[test]
    fn test_set_decimals_to_round_mutates_method() -> Result<()> {
        let store = make_store();
        let model = SimpleModel::new(&store);
        let mut instrument = make_instrument();

        let mut visitor = FixingVisitor::new(&model);
        visitor.set_decimals_to_round(2);
        visitor.visit(&mut instrument)?;

        let rate = resolved_rate(&instrument);
        let factor = 10_f64.powi(2);
        assert_eq!(rate, (rate * factor).round() / factor);
        Ok(())
    }

    #[test]
    fn test_set_decimals_to_truncate_mutates_method() -> Result<()> {
        let store = make_store();
        let model = SimpleModel::new(&store);
        let mut instrument = make_instrument();

        let mut visitor = FixingVisitor::new(&model);
        visitor.set_decimals_to_truncate(2);
        visitor.visit(&mut instrument)?;

        let rate = resolved_rate(&instrument);
        let factor = 10_f64.powi(2);
        assert_eq!(rate, (rate * factor).trunc() / factor);
        Ok(())
    }

    #[test]
    fn test_round_and_truncate_differ_on_known_value() {
        let value = 0.034567_f64;
        let factor = 10_f64.powi(4);
        let rounded = (value * factor).round() / factor;
        let truncated = (value * factor).trunc() / factor;
        assert!((rounded - 0.0346).abs() < 1e-10);
        assert!((truncated - 0.0345).abs() < 1e-10);
    }

    #[test]
    fn test_reset_rounding_disables_rounding() -> Result<()> {
        let store = make_store();
        let model = SimpleModel::new(&store);

        // Resolve raw rate first (no rounding)
        let mut instrument = make_instrument();
        FixingVisitor::new(&model).visit(&mut instrument)?;
        let raw_rate = resolved_rate(&instrument);

        // Apply rounding, then reset, then resolve again
        let mut instrument = make_instrument();
        let mut visitor = FixingVisitor::new(&model);
        visitor.set_decimals_to_round(2);
        visitor.reset_rounding();
        visitor.visit(&mut instrument)?;

        assert_eq!(resolved_rate(&instrument), raw_rate);
        Ok(())
    }
}

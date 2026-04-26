use crate::{
    cashflows::{
        cashflow::Cashflow,
        traits::{Payable, Registrable},
    },
    models::traits::Model,
    rates::enums::Compounding,
    rates::interestrate::{InterestRate, RateDefinition},
    time::daycounter::DayCounter,
    time::enums::Frequency,
    utils::errors::{AtlasError, Result},
    visitors::traits::{ConstVisit, HasCashflows},
};

/// Selects the duration variant computed by `DurationConstVisitor`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DurationType {
    /// Weighted-average time of cashflows discounted by the market curve:
    /// `D = Σ(t_i · PV_i) / P`
    Macaulay,
    /// Rate sensitivity of price: `-1/P · dP/dr`.
    /// The model DF is converted to an `InterestRate` under `rate_definition`
    /// and `dB/dr` is computed analytically via `discount_factor_dr_from_yf`.
    Modified,
}

/// Calculates Macaulay or Modified duration using discount factors from the market model.
///
/// For `Modified`, the rate convention used to express each model DF is configurable via
/// `with_rate_definition` (default: Continuous/Annual/Actual365). This determines how
/// `dB/dr` is computed — use the same convention as the curve's native rate definition
/// for the most consistent result.
pub struct DurationConstVisitor<'a> {
    model: &'a dyn Model,
    duration_type: DurationType,
    day_counter: DayCounter,
    rate_definition: RateDefinition,
}

impl<'a> DurationConstVisitor<'a> {
    pub fn new(model: &'a dyn Model) -> Self {
        DurationConstVisitor {
            model,
            duration_type: DurationType::Macaulay,
            day_counter: DayCounter::Actual365,
            rate_definition: RateDefinition::new(
                DayCounter::Actual365,
                Compounding::Continuous,
                Frequency::Annual,
            ),
        }
    }

    pub fn with_duration_type(mut self, duration_type: DurationType) -> Self {
        self.duration_type = duration_type;
        self
    }

    pub fn with_day_counter(mut self, day_counter: DayCounter) -> Self {
        self.day_counter = day_counter;
        self
    }

    /// Sets the rate convention used to express the model DF when computing dB/dr
    /// in Modified duration. Defaults to Continuous/Annual/Actual365.
    pub fn with_rate_definition(mut self, rate_definition: RateDefinition) -> Self {
        self.rate_definition = rate_definition;
        self
    }
}

impl<'a, T: HasCashflows> ConstVisit<T> for DurationConstVisitor<'a> {
    type Output = Result<f64>;

    fn visit(&self, visitable: &T) -> Self::Output {
        match self.duration_type {
            DurationType::Macaulay => self.macaulay(visitable),
            DurationType::Modified => self.modified(visitable),
        }
    }
}

impl<'a> DurationConstVisitor<'a> {
    fn macaulay<T: HasCashflows>(&self, v: &T) -> Result<f64> {
        let ref_date = self.model.reference_date();
        let (wt, p) = v
            .cashflows()
            .try_fold((0.0_f64, 0.0_f64), |mut acc, cf| -> Result<_> {
                if matches!(cf, Cashflow::Disbursement(_)) || cf.payment_date() <= ref_date {
                    return Ok(acc);
                }
                let df = self.model.gen_df_data(
                    &cf.df_request()?
                        .ok_or_else(|| AtlasError::NotFoundErr("df request".into()))?,
                )?;
                let fx = self.model.gen_fx_data(
                    &cf.fx_request()?
                        .ok_or_else(|| AtlasError::NotFoundErr("fx request".into()))?,
                )?;
                let t = self.day_counter.year_fraction(ref_date, cf.payment_date());
                let pv = cf.amount()? * df / fx * cf.side().sign();
                acc.0 += pv * t;
                acc.1 += pv;
                Ok(acc)
            })?;
        if p == 0.0 {
            return Ok(0.0);
        }
        Ok(wt / p)
    }

    fn modified<T: HasCashflows>(&self, v: &T) -> Result<f64> {
        let ref_date = self.model.reference_date();
        let (p, dpdr) = v
            .cashflows()
            .try_fold((0.0_f64, 0.0_f64), |mut acc, cf| -> Result<_> {
                if matches!(cf, Cashflow::Disbursement(_)) || cf.payment_date() <= ref_date {
                    return Ok(acc);
                }
                let df = self.model.gen_df_data(
                    &cf.df_request()?
                        .ok_or_else(|| AtlasError::NotFoundErr("df request".into()))?,
                )?;
                let fx = self.model.gen_fx_data(
                    &cf.fx_request()?
                        .ok_or_else(|| AtlasError::NotFoundErr("fx request".into()))?,
                )?;
                let t = self.day_counter.year_fraction(ref_date, cf.payment_date());
                let c = cf.amount()? / fx * cf.side().sign();

                // express the model DF as an InterestRate under the configured convention
                let implied: InterestRate = self.rate_definition.implied_rate(1.0 / df, t)?;

                acc.0 += c * df;
                acc.1 += c * implied.discount_factor_dr_from_yf(t);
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
    use std::{
        collections::HashMap,
        sync::{Arc, RwLock},
    };

    use crate::{
        cashflows::side::Side,
        core::marketstore::MarketStore,
        currencies::enums::Currency,
        instruments::{
            constructors::makefixedrateinstrument::MakeFixedRateInstrument,
            loandepos::fixedrateinstrument::FixedRateInstrument,
        },
        models::simplemodel::SimpleModel,
        rates::{
            enums::Compounding,
            interestrate::{InterestRate, RateDefinition},
            interestrateindex::{iborindex::IborIndex, overnightindex::OvernightIndex},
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

    pub fn create_store() -> Result<MarketStore> {
        let ref_date = Date::new(2021, 9, 1);
        let local_currency = Currency::USD;
        let mut market_store = MarketStore::new(ref_date, local_currency);

        let forecast_curve_1 = Arc::new(FlatForwardTermStructure::new(
            ref_date,
            0.02,
            RateDefinition::default(),
        ));
        let forecast_curve_2 = Arc::new(FlatForwardTermStructure::new(
            ref_date,
            0.03,
            RateDefinition::default(),
        ));
        let discount_curve = Arc::new(FlatForwardTermStructure::new(
            ref_date,
            0.05,
            RateDefinition::default(),
        ));

        let mut ibor_fixings = HashMap::new();
        ibor_fixings.insert(Date::new(2021, 9, 1), 0.02);
        ibor_fixings.insert(Date::new(2021, 8, 31), 0.02);

        let ibor_index = IborIndex::new(forecast_curve_1.reference_date())
            .with_fixings(ibor_fixings)
            .with_term_structure(forecast_curve_1)
            .with_frequency(Frequency::Annual)?;

        let overnight_fixings =
            make_fixings(ref_date - Period::new(1, TimeUnit::Years), ref_date, 0.06);
        let overnight_index = OvernightIndex::new(forecast_curve_2.reference_date())
            .with_term_structure(forecast_curve_2)
            .with_fixings(overnight_fixings);

        market_store
            .mut_index_store()
            .add_index(0, Arc::new(RwLock::new(ibor_index)))?;
        market_store
            .mut_index_store()
            .add_index(1, Arc::new(RwLock::new(overnight_index)))?;

        let discount_index =
            IborIndex::new(discount_curve.reference_date()).with_term_structure(discount_curve);
        market_store
            .mut_index_store()
            .add_index(2, Arc::new(RwLock::new(discount_index)))?;

        Ok(market_store)
    }

    fn make_fixings(start: Date, end: Date, rate: f64) -> HashMap<Date, f64> {
        let mut fixings = HashMap::new();
        let mut seed = start;
        let mut init = 100.0;
        while seed <= end {
            fixings.insert(seed, init);
            seed = seed + Period::new(1, TimeUnit::Days);
            init = init * (1.0 + rate * 1.0 / 360.0);
        }
        fixings
    }

    fn build_instrument(market_store: &MarketStore) -> Result<FixedRateInstrument> {
        let ref_date = market_store.reference_date();
        let rate = InterestRate::new(
            0.05,
            Compounding::Compounded,
            Frequency::Semiannual,
            DayCounter::Actual365,
        );
        MakeFixedRateInstrument::new()
            .with_start_date(ref_date)
            .with_end_date(ref_date + Period::new(10, TimeUnit::Years))
            .with_rate(rate)
            .with_payment_frequency(Frequency::Semiannual)
            .with_side(Side::Receive)
            .with_currency(Currency::USD)
            .bullet()
            .with_discount_curve_id(Some(2))
            .with_notional(100_000.0)
            .build()
    }

    #[test]
    fn test_macaulay_duration() -> Result<()> {
        let market_store = create_store()?;
        let model = SimpleModel::new(&market_store);
        let instrument = build_instrument(&market_store)?;

        let duration = DurationConstVisitor::new(&model).visit(&instrument)?;
        assert!(
            duration > 1.0 && duration < 10.0,
            "macaulay duration = {}",
            duration
        );
        Ok(())
    }

    #[test]
    fn test_modified_duration_default_convention() -> Result<()> {
        let market_store = create_store()?;
        let model = SimpleModel::new(&market_store);
        let instrument = build_instrument(&market_store)?;

        let duration = DurationConstVisitor::new(&model)
            .with_duration_type(DurationType::Modified)
            .visit(&instrument)?;

        assert!(
            duration > 1.0 && duration < 10.0,
            "modified duration = {}",
            duration
        );
        Ok(())
    }

    #[test]
    fn test_modified_duration_compounded_convention() -> Result<()> {
        let market_store = create_store()?;
        let model = SimpleModel::new(&market_store);
        let instrument = build_instrument(&market_store)?;

        let rd = RateDefinition::new(
            DayCounter::Actual365,
            Compounding::Compounded,
            Frequency::Semiannual,
        );
        let duration = DurationConstVisitor::new(&model)
            .with_duration_type(DurationType::Modified)
            .with_rate_definition(rd)
            .visit(&instrument)?;

        assert!(
            duration > 1.0 && duration < 10.0,
            "modified duration (compounded) = {}",
            duration
        );
        Ok(())
    }

    #[test]
    fn test_modified_less_than_macaulay_compounded() -> Result<()> {
        // For Compounded convention, Modified < Macaulay always holds
        let market_store = create_store()?;
        let model = SimpleModel::new(&market_store);
        let instrument = build_instrument(&market_store)?;

        let rd = RateDefinition::new(
            DayCounter::Actual365,
            Compounding::Compounded,
            Frequency::Semiannual,
        );
        let d_mac = DurationConstVisitor::new(&model).visit(&instrument)?;
        let d_mod = DurationConstVisitor::new(&model)
            .with_duration_type(DurationType::Modified)
            .with_rate_definition(rd)
            .visit(&instrument)?;

        assert!(
            d_mod < d_mac,
            "modified={} should be < macaulay={}",
            d_mod,
            d_mac
        );
        Ok(())
    }
}

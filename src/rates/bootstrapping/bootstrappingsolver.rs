use crate::{
    math::solver::{
        gaussnewton::GaussNewton,
        traits::{Hessian, Jacobian, Residual},
    },
    rates::bootstrapping::{
        bootstrappingengine::BootstrappingEngine, bootstrappingmarketstore::BootstrappingModel,
    },
    utils::errors::Result,
    visitors::{
        fixingvisitor::fixingvisitor::FixingVisitor,
        npvvisitors::npvconstvisitor::NPVConstVisitor,
        traits::{ConstVisit, Visit},
    },
};

use nalgebra::{DMatrix, DVector};
use std::cell::RefCell;

/// # BootstrappingSolver
/// BootstrappingSolver is a solver that optimizes the bootstrapping process.
/// it implements the Residual and Jacobian traits to compute the residuals and Jacobian matrix for the bootstrapping process.
///
/// ## Parameters
/// * `engine` - The bootstrapping engine
/// * `indexer` - The indexing visitor
///
pub struct BootstrappingSolver<'a> {
    engine: &'a RefCell<BootstrappingEngine>,
    optimization_order: Option<Vec<Vec<(usize, usize)>>>,
    max_iterations: usize, // Maximum number of iterations for the optimization
    tolerance: f64,        // Tolerance for convergence
    epsilon: f64,          // Epsilon for numerical differentiation
    inv_epsilon: f64,      // Inverse epsilon for numerical differentiation
    jacobian_non_zero_cache: RefCell<Option<Vec<Vec<usize>>>>, // Cache for the non-zero elements of the Jacobian matrix
    print: bool,
}

impl<'a> BootstrappingSolver<'a> {
    pub fn new(engine: &'a RefCell<BootstrappingEngine>) -> Result<Self> {
        Ok(BootstrappingSolver {
            engine,
            optimization_order: None,
            max_iterations: 500,
            tolerance: 1e-14,
            epsilon: 1e-10,
            inv_epsilon: 1.0 / 1e-10,
            jacobian_non_zero_cache: RefCell::new(None),
            print: false,
        })
    }

    pub fn jacobian_non_zero_cache(&self) -> Option<Vec<Vec<usize>>> {
        self.jacobian_non_zero_cache.borrow().clone()
    }

    pub fn with_optimization_order(mut self, optimization_order: Vec<Vec<(usize, usize)>>) -> Self {
        self.optimization_order = Some(optimization_order);
        self
    }

    pub fn set_optimization_order(&mut self, optimization_order: Vec<Vec<(usize, usize)>>) {
        self.optimization_order = Some(optimization_order);
    }

    pub fn with_optimization_order_by_curve_id(mut self, curve_ids: Vec<Vec<usize>>) -> Self {
        let binding = self.engine.borrow();
        let order: Vec<Vec<(usize, usize)>> = curve_ids
            .into_iter()
            .map(|group| {
                group
                    .into_iter()
                    .flat_map(|curve_id| binding.estimated_relevant_discount_factors(curve_id))
                    .collect()
            })
            .collect();
        self.optimization_order = Some(order);
        self
    }

    pub fn set_optimization_order_by_curve_id(&mut self, curve_ids: Vec<Vec<usize>>) {
        let binding = self.engine.borrow();
        let order: Vec<Vec<(usize, usize)>> = curve_ids
            .into_iter()
            .map(|group| {
                group
                    .into_iter()
                    .flat_map(|curve_id| binding.estimated_relevant_discount_factors(curve_id))
                    .collect()
            })
            .collect();
        self.optimization_order = Some(order);
    }

    pub fn estimate_optimization_order(&self) -> Result<Vec<Vec<(usize, usize)>>> {
        self.jacobian_non_zero_cache.replace(None);

        let flat_order: Vec<(usize, usize)> = {
            let binding = self.engine.borrow();
            let all_curve_ids: Vec<usize> = binding
                .market_store()
                .curves_map()
                .keys()
                .cloned()
                .collect();
            all_curve_ids
                .into_iter()
                .flat_map(|curve_id| binding.estimated_relevant_discount_factors(curve_id))
                .collect()
        };

        let n = flat_order.len();
        self.engine
            .borrow_mut()
            .set_optimization_order(flat_order.clone()); // ahora es seguro

        let init = self.engine.borrow().relevant_discount_factors();
        let jacobian = self.compute_jacobian(&init)?;

        // Build dependency map: instrument j depends on DF indices i where J[i][j] != 0
        // J is indexed as jacobian[i][j] = d(residual_j) / d(df_i)
        let mut df_deps: Vec<Vec<usize>> = vec![Vec::new(); n];
        for i in 0..n {
            for j in 0..n {
                if jacobian[i][j] != 0.0 {
                    df_deps[j].push(i); // instrument j depends on df i
                }
            }
        }

        // Topological sort: assign each instrument to the earliest batch
        // where all its dependencies (except itself) are already resolved
        let mut resolved: Vec<bool> = vec![false; n];
        let mut batches: Vec<Vec<(usize, usize)>> = Vec::new();

        while resolved.iter().any(|&r| !r) {
            let mut batch = Vec::new();
            for j in 0..n {
                if resolved[j] {
                    continue;
                }
                // j can be resolved if all its deps except j itself are already resolved
                let can_resolve = df_deps[j].iter().filter(|&&i| i != j).all(|&i| resolved[i]);
                if can_resolve {
                    batch.push(j);
                }
            }
            if batch.is_empty() {
                // Cycle or unsolvable: put remaining together
                let remaining: Vec<(usize, usize)> = (0..n)
                    .filter(|&j| !resolved[j])
                    .map(|j| flat_order[j])
                    .collect();
                batches.push(remaining);
                break;
            }
            batches.push(batch.iter().map(|&j| flat_order[j]).collect());
            for j in &batch {
                resolved[*j] = true;
            }
        }

        if self.print {
            println!(
                "\t\t Estimated optimization order ({} batches):",
                batches.len()
            );
            for (i, batch) in batches.iter().enumerate() {
                println!("\t\t Batch {}: {:?}", i, batch);
            }
        }

        Ok(batches)
    }

    pub fn with_max_iterations(mut self, max_iterations: usize) -> Self {
        self.max_iterations = max_iterations;
        self
    }

    pub fn with_tolerance(mut self, tolerance: f64) -> Self {
        self.tolerance = tolerance;
        self
    }

    pub fn with_epsilon(mut self, epsilon: f64) -> Self {
        self.epsilon = epsilon;
        self.inv_epsilon = 1.0 / epsilon;
        self
    }

    pub fn with_print(mut self, print: bool) -> Self {
        self.print = print;
        self
    }

    pub fn set_jacobian_non_zero_cache(
        &mut self,
        jacobian_non_zero_cache: Option<Vec<Vec<usize>>>,
    ) {
        self.jacobian_non_zero_cache
            .replace(jacobian_non_zero_cache);
    }

    pub fn configure(&mut self, max_iterations: usize, tolerance: f64, epsilon: f64) -> &mut Self {
        self.max_iterations = max_iterations;
        self.tolerance = tolerance;
        self.epsilon = epsilon;
        self
    }

    pub fn run_optimization(&self) -> Result<()> {
        let init = self.engine.borrow().relevant_discount_factors();
        let init_guess = DVector::from_vec(init.clone());
        let solver = GaussNewton::new(self, init_guess)
            .with_max_iterations(self.max_iterations)
            .with_tolerance(self.tolerance);
        let res = solver.solve()?;
        let solution = res.solution;
        if self.print {
            println!(
                "\t\t Optimization completed with n iterations: {} and max residual: {:.2e}",
                res.iterations, res.max_residual
            );
        }
        let mut engine = self.engine.borrow_mut();
        engine.update_discount_factors(solution.as_slice())?;
        Ok(())
    }

    pub fn run(&self) -> Result<()> {
        let start_time = std::time::Instant::now();
        if self.print {
            println!("\t Starting bootstrapping optimization...");
        }

        let optimization_orders = match &self.optimization_order {
            Some(orders) if !orders.is_empty() => orders.clone(),
            _ => {
                if self.print {
                    println!(
                        "\t No optimization orders provided, setting from estimation process."
                    );
                }
                self.estimate_optimization_order()?
            }
        };

        for order in optimization_orders {
            self.engine.borrow_mut().set_optimization_order(order);
            self.engine
                .borrow_mut()
                .market_store_mut()
                .update_discounted_exchange_rates()?;
            self.jacobian_non_zero_cache.replace(None);
            self.run_optimization()?;
        }

        let duration = start_time.elapsed();
        if self.print {
            println!("\t Optimization took {:?}", duration);
        }
        Ok(())
    }

    pub fn compute_residuals(&self, discount_factors: &Vec<f64>) -> Result<Vec<f64>> {
        let mut engine = self.engine.borrow_mut();
        engine.update_discount_factors(discount_factors)?;
        let relevant_instruments = engine.relevant_instruments();
        let (market_store, instruments, instruments_values) =
            engine.market_store_and_instruments_mut();
        let model = BootstrappingModel::new(market_store);
        let fixing_visitor = FixingVisitor::new(&model);
        let npv_visitor = NPVConstVisitor::new(&model, true);
        let residuals = relevant_instruments
            .iter()
            .map(|&relevant_instrument| -> Result<f64> {
                let mut instrument = &mut instruments[relevant_instrument];
                fixing_visitor.visit(&mut instrument)?;
                let npv = npv_visitor.visit(&instrument)?;
                match instruments_values[relevant_instrument] {
                    Some(value) => Ok(npv - value),
                    None => Ok(npv),
                }
            })
            .collect::<Result<Vec<f64>>>()?;
        Ok(residuals)
    }

    pub fn compute_residuals_non_zero(
        &self,
        discount_factors: &Vec<f64>,
        non_zero: &Vec<usize>,
    ) -> Result<Vec<Option<f64>>> {
        let mut engine = self.engine.borrow_mut();
        engine.update_discount_factors(discount_factors)?;
        let relevant_instruments = engine.relevant_instruments();
        let (market_store, instruments, instruments_values) =
            engine.market_store_and_instruments_mut();
        let model = BootstrappingModel::new(market_store);
        let fixing_visitor = FixingVisitor::new(&model);
        let npv_visitor = NPVConstVisitor::new(&model, true);
        let residuals = relevant_instruments
            .iter()
            .enumerate()
            .map(|(id, &relevant_instrument)| -> Result<Option<f64>> {
                if !non_zero.contains(&id) {
                    return Ok(None);
                } else {
                    let mut instrument = &mut instruments[relevant_instrument];
                    fixing_visitor.visit(&mut instrument)?;
                    let npv = npv_visitor.visit(&instrument)?;
                    match instruments_values[relevant_instrument] {
                        Some(value) => Ok(Some(npv - value)),
                        None => Ok(Some(npv)),
                    }
                }
            })
            .collect::<Result<Vec<Option<f64>>>>()?;
        Ok(residuals)
    }

    pub fn compute_jacobian(&self, discount_factors: &Vec<f64>) -> Result<Vec<Vec<f64>>> {
        let epsilon = self.epsilon;
        let n = discount_factors.len();
        let r_base = self.compute_residuals(discount_factors)?;
        let mut jacobian = Vec::new();
        let mut non_zero = Vec::new();

        match self.jacobian_non_zero_cache.borrow().as_ref() {
            None => {
                for i in 0..n {
                    let mut plus = discount_factors.clone();
                    plus[i] += epsilon;
                    let r_plus = self.compute_residuals(&plus)?;
                    let mut jacobian_row = Vec::new();
                    let mut non_zero_row = Vec::new();
                    for j in 0..n {
                        let delta_ij = r_plus[j] - r_base[j];
                        jacobian_row.push(delta_ij * self.inv_epsilon);
                        if delta_ij != 0.0 {
                            non_zero_row.push(j);
                        }
                    }
                    jacobian.push(jacobian_row);
                    non_zero.push(non_zero_row);
                }
            }
            Some(non_zero) => {
                for i in 0..n {
                    let non_zero_row = &non_zero[i];
                    let mut plus = discount_factors.clone();
                    plus[i] += epsilon;
                    let r_plus = self.compute_residuals_non_zero(&plus, non_zero_row)?;
                    let mut jacobian_row = Vec::new();
                    for j in 0..n {
                        if let Some(r_j) = r_plus[j] {
                            jacobian_row.push((r_j - r_base[j]) * self.inv_epsilon);
                        } else {
                            jacobian_row.push(0.0);
                        }
                    }
                    jacobian.push(jacobian_row);
                }
            }
        }

        if non_zero.is_empty() {
            return Ok(jacobian);
        } else {
            self.jacobian_non_zero_cache.replace(Some(non_zero));
            Ok(jacobian)
        }
    }
}

/// Implementing the Operator trait for BootstrappingSolver
impl<'a> Residual for &BootstrappingSolver<'a> {
    fn residual(&self, x: &nalgebra::DVector<f64>) -> Result<DVector<f64>> {
        let discount_factors: Vec<f64> = x.iter().map(|&v| v).collect();
        let residuals = self.compute_residuals(&discount_factors)?;
        Ok(DVector::from_vec(residuals))
    }
}

impl<'a> Jacobian for &BootstrappingSolver<'a> {
    fn jacobian(&self, x: &nalgebra::DVector<f64>) -> Result<DMatrix<f64>> {
        let discount_factors: Vec<f64> = x.iter().map(|&v| v).collect();
        let n = discount_factors.len();
        let jacobian = self
            .compute_jacobian(&discount_factors)?
            .into_iter()
            .flatten()
            .collect();
        let jacobian = DMatrix::from_vec(n, n, jacobian);
        Ok(jacobian)
    }
}

impl<'a> Hessian for &BootstrappingSolver<'a> {
    fn hessian(&self, param: &nalgebra::DVector<f64>) -> Result<DMatrix<f64>> {
        let epsilon = self.epsilon;
        let n = param.len();
        let mut hessian = DMatrix::zeros(n, n);
        for i in 0..n {
            for j in 0..n {
                let mut plus_plus = param.clone();
                let mut plus_minus = param.clone();
                let mut minus_plus = param.clone();
                let mut minus_minus = param.clone();
                plus_plus[i] += epsilon;
                plus_plus[j] += epsilon;
                plus_minus[i] += epsilon;
                minus_plus[j] -= epsilon;
                minus_minus[i] -= epsilon;
                minus_minus[j] -= epsilon;

                let r_pp = self.residual(&plus_plus)?;
                let r_pm = self.residual(&plus_minus)?;
                let r_mp = self.residual(&minus_plus)?;
                let r_mm = self.residual(&minus_minus)?;

                hessian[(i, j)] =
                    (r_pp[i] - r_pm[i] - r_mp[i] + r_mm[i]) / (4.0 * epsilon * epsilon);
            }
        }
        Ok(hessian)
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        cashflows::{side::Side, traits::InterestAccrual},
        core::marketstore::MarketStore,
        currencies::enums::Currency,
        instruments::{
            constructors::{
                makefixedrateinstrument::MakeFixedRateInstrument,
                makefixedrateleg::MakeFixedRateLeg, makefloatingrateleg::MakeFloatingRateLeg,
            },
            loandepos::fixedrateinstrument::FixedRateInstrument,
            swaps::vanillairsswap::VanillaIRSSwap,
            traits::Structure,
        },
        rates::{
            enums::Compounding,
            interestrate::{InterestRate, RateDefinition},
        },
        time::{
            calendar::Calendar,
            calendars::unitedstates::UnitedStates,
            date::Date,
            daycounter::DayCounter,
            enums::{BusinessDayConvention, Frequency, TimeUnit},
            period::Period,
        },
    };
    use std::time::Instant;

    use super::*;

    fn make_fixed_instruments(
        ref_date: Date,
        end_date: Date,
        rate: f64,
        structure: Structure,
        curve_id: usize,
    ) -> Result<FixedRateInstrument> {
        let rate_definition = RateDefinition::default();
        let rate = InterestRate::from_rate_definition(rate, rate_definition);
        let inst = MakeFixedRateInstrument::new()
            .with_currency(Currency::USD)
            .with_side(Side::Receive)
            .with_start_date(ref_date)
            .with_end_date(end_date)
            .with_rate(rate)
            .with_notional(1_000_000.0)
            .with_discount_curve_id(Some(curve_id))
            .with_payment_frequency(Frequency::Annual)
            .with_structure(structure)
            .build()?;
        Ok(inst)
    }

    fn make_vanillairs_swap_type1(
        ref_date: Date,
        tenor: Period,
        fixed_rate: f64,
        curve_id: usize,
    ) -> Result<VanillaIRSSwap> {
        let start_date = ref_date;
        let rate_definition = RateDefinition::new(
            DayCounter::Actual360,
            Compounding::Simple,
            Frequency::Annual,
        );
        let rate = InterestRate::from_rate_definition(fixed_rate, rate_definition);
        let notional = 1_000_000.0;

        let calendar = Calendar::UnitedStates(UnitedStates::default());
        let fix_leg = MakeFixedRateLeg::new()
            .with_calendar(Some(calendar))
            .with_settlement_period(Period::new(2, TimeUnit::Days))
            .with_payment_lag(Period::new(0, TimeUnit::Days))
            .with_negotiation_date(start_date)
            .with_tenor(tenor)
            .with_notional(notional)
            .with_rate(rate)
            .with_side(Side::Receive)
            .with_currency(Currency::USD)
            .with_pay_currency(Currency::USD)
            .with_discount_curve_id(Some(curve_id))
            .with_payment_frequency(Frequency::Annual)
            .bullet()
            .build()
            .unwrap();

        let calendar = Calendar::UnitedStates(UnitedStates::default());
        let float_leg = MakeFloatingRateLeg::new()
            .with_calendar(Some(calendar))
            .with_settlement_period(Period::new(2, TimeUnit::Days))
            .with_payment_lag(Period::new(0, TimeUnit::Days))
            .with_negotiation_date(start_date)
            .with_tenor(tenor)
            .with_payment_frequency(Frequency::Annual)
            .with_spread(0.0)
            .with_rate_definition(rate_definition)
            .with_side(Side::Pay)
            .with_currency(Currency::USD)
            .with_pay_currency(Currency::USD)
            .with_notional(notional)
            .with_discount_curve_id(Some(curve_id))
            .with_forecast_curve_id(Some(curve_id))
            .bullet()
            .build()
            .unwrap();

        let vanillairsswap = VanillaIRSSwap::new(fix_leg, float_leg)?;
        Ok(vanillairsswap)
    }

    fn make_vanillairs_swap_type2(
        ref_date: Date,
        tenor: Period,
        fixed_rate: f64,
        curve_id: usize,
    ) -> Result<VanillaIRSSwap> {
        let start_date = ref_date;
        let rate_definition = RateDefinition::new(
            DayCounter::Actual360,
            Compounding::Simple,
            Frequency::Annual,
        );
        let rate = InterestRate::from_rate_definition(fixed_rate, rate_definition);
        let notional = 1_000_000.0;

        let calendar = Calendar::UnitedStates(UnitedStates::default());
        let fix_leg = MakeFixedRateLeg::new()
            .with_calendar(Some(calendar))
            .with_settlement_period(Period::new(2, TimeUnit::Days))
            .with_payment_lag(Period::new(0, TimeUnit::Days))
            .with_business_day_convention(Some(BusinessDayConvention::ModifiedFollowing))
            .with_negotiation_date(start_date)
            .with_tenor(tenor)
            .with_notional(notional)
            .with_rate(rate)
            .with_side(Side::Receive)
            .with_currency(Currency::USD)
            .with_pay_currency(Currency::USD)
            .with_discount_curve_id(Some(curve_id))
            .with_payment_frequency(Frequency::Annual)
            .bullet()
            .build()
            .unwrap();

        let calendar = Calendar::UnitedStates(UnitedStates::default());
        let float_leg = MakeFloatingRateLeg::new()
            .with_calendar(Some(calendar))
            .with_settlement_period(Period::new(2, TimeUnit::Days))
            .with_payment_lag(Period::new(0, TimeUnit::Days))
            .with_business_day_convention(Some(BusinessDayConvention::ModifiedFollowing))
            .with_negotiation_date(start_date)
            .with_tenor(tenor)
            .with_payment_frequency(Frequency::Annual)
            .with_spread(0.0)
            .with_rate_definition(rate_definition)
            .with_side(Side::Pay)
            .with_currency(Currency::USD)
            .with_pay_currency(Currency::USD)
            .with_notional(notional)
            .with_discount_curve_id(Some(curve_id))
            .with_forecast_curve_id(Some(curve_id))
            .bullet()
            .build()
            .unwrap();

        let vanillairsswap = VanillaIRSSwap::new(fix_leg, float_leg)?;
        Ok(vanillairsswap)
    }

    #[test]
    fn test_bootstrapping_engine_run_optimization() -> Result<()> {
        let start_time = Instant::now();
        let ref_date = Date::new(2025, 7, 18);
        let mut engine = BootstrappingEngine::new(ref_date, Currency::USD);
        let bootstrappingmarketstore = engine.market_store_mut();
        bootstrappingmarketstore.add_curve(5, Currency::USD)?;

        let end_date = ref_date + Period::new(3, TimeUnit::Days);
        let inst1 = make_fixed_instruments(ref_date, end_date, 0.0434, Structure::Zero, 5)?;
        engine.add_instrument(5, end_date, Box::new(inst1))?;

        let end_date = ref_date + Period::new(4, TimeUnit::Days);
        let inst2 =
            make_fixed_instruments(ref_date, end_date, 0.0434039240833228, Structure::Zero, 5)?;
        engine.add_instrument(5, end_date, Box::new(inst2))?;

        let tenor = Period::new(1, TimeUnit::Weeks);
        let swap1 = make_vanillairs_swap_type1(ref_date, tenor, 0.0432544, 5)?;
        engine.add_instrument(5, swap1.accrual_end_date()?, Box::new(swap1))?;

        let tenor = Period::new(2, TimeUnit::Weeks);
        let swap2 = make_vanillairs_swap_type1(ref_date, tenor, 0.04335, 5)?;
        engine.add_instrument(5, swap2.accrual_end_date()?, Box::new(swap2))?;

        let tenor = Period::new(1, TimeUnit::Months);
        let swap3 = make_vanillairs_swap_type1(ref_date, tenor, 0.0434345, 5)?;
        engine.add_instrument(5, swap3.accrual_end_date()?, Box::new(swap3))?;

        let tenor = Period::new(2, TimeUnit::Months);
        let swap4 = make_vanillairs_swap_type1(ref_date, tenor, 0.043481, 5)?;
        engine.add_instrument(5, swap4.accrual_end_date()?, Box::new(swap4))?;

        let tenor = Period::new(3, TimeUnit::Months);
        let swap5 = make_vanillairs_swap_type1(ref_date, tenor, 0.043192, 5)?;
        engine.add_instrument(5, swap5.accrual_end_date()?, Box::new(swap5))?;

        let tenor = Period::new(1, TimeUnit::Years);
        let swap6 = make_vanillairs_swap_type1(ref_date, tenor, 0.039811, 5)?;
        engine.add_instrument(5, swap6.accrual_end_date()?, Box::new(swap6))?;

        let tenor = Period::new(2, TimeUnit::Years);
        let swap7 = make_vanillairs_swap_type1(ref_date, tenor, 0.0362295, 5)?;
        engine.add_instrument(5, swap7.accrual_end_date()?, Box::new(swap7))?;

        let tenor = Period::new(3, TimeUnit::Years);
        let swap8 = make_vanillairs_swap_type1(ref_date, tenor, 0.03531375, 5)?;
        engine.add_instrument(5, swap8.accrual_end_date()?, Box::new(swap8))?;

        let tenor = Period::new(4, TimeUnit::Years);
        let swap9 = make_vanillairs_swap_type1(ref_date, tenor, 0.0353595, 5)?;
        engine.add_instrument(5, swap9.accrual_end_date()?, Box::new(swap9))?;

        let optimization_orders = vec![vec![
            (5, 1),
            (5, 2),
            (5, 3),
            (5, 4),
            (5, 5),
            (5, 6),
            (5, 7),
            (5, 8),
            (5, 9),
            (5, 10),
            (5, 11),
        ]];

        let engine_cell = RefCell::new(engine);
        let bootstrapping_optimization =
            BootstrappingSolver::new(&engine_cell)?.with_optimization_order(optimization_orders);
        bootstrapping_optimization.run()?;

        println!("Bootstrapping optimization completed successfully.");
        println!("Engine state: {}", engine_cell.borrow());

        let duration = start_time.elapsed();
        println!("Optimization took {:?}", duration);

        let binding = engine_cell.borrow();
        let curve = binding
            .market_store()
            .curves_map()
            .get(&5)
            .unwrap()
            .discount_factors()
            .get(9)
            .unwrap();
        assert!((curve - 0.93006371).abs() < 1e-8);

        Ok(())
    }

    #[test]
    fn test_bootstrapping_engine_run_optimization_by_order() -> Result<()> {
        let start_time = Instant::now();
        let ref_date = Date::new(2025, 7, 18);
        let mut engine = BootstrappingEngine::new(ref_date, Currency::USD);
        let bootstrappingmarketstore = engine.market_store_mut();
        bootstrappingmarketstore.add_curve(5, Currency::USD)?;

        let end_date = ref_date + Period::new(3, TimeUnit::Days);
        let inst1 = make_fixed_instruments(ref_date, end_date, 0.0434, Structure::Zero, 5)?;
        engine.add_instrument(5, end_date, Box::new(inst1))?;

        let end_date = ref_date + Period::new(4, TimeUnit::Days);
        let inst2 =
            make_fixed_instruments(ref_date, end_date, 0.0434039240833228, Structure::Zero, 5)?;
        engine.add_instrument(5, end_date, Box::new(inst2))?;

        let tenor = Period::new(1, TimeUnit::Weeks);
        let swap1 = make_vanillairs_swap_type1(ref_date, tenor, 0.0432544, 5)?;
        engine.add_instrument(5, swap1.accrual_end_date()?, Box::new(swap1))?;

        let tenor = Period::new(2, TimeUnit::Weeks);
        let swap2 = make_vanillairs_swap_type1(ref_date, tenor, 0.04335, 5)?;
        engine.add_instrument(5, swap2.accrual_end_date()?, Box::new(swap2))?;

        let tenor = Period::new(1, TimeUnit::Months);
        let swap3 = make_vanillairs_swap_type1(ref_date, tenor, 0.0434345, 5)?;
        engine.add_instrument(5, swap3.accrual_end_date()?, Box::new(swap3))?;

        let tenor = Period::new(2, TimeUnit::Months);
        let swap4 = make_vanillairs_swap_type1(ref_date, tenor, 0.043481, 5)?;
        engine.add_instrument(5, swap4.accrual_end_date()?, Box::new(swap4))?;

        let tenor = Period::new(3, TimeUnit::Months);
        let swap5 = make_vanillairs_swap_type1(ref_date, tenor, 0.043192, 5)?;
        engine.add_instrument(5, swap5.accrual_end_date()?, Box::new(swap5))?;

        let tenor = Period::new(1, TimeUnit::Years);
        let swap6 = make_vanillairs_swap_type1(ref_date, tenor, 0.039811, 5)?;
        engine.add_instrument(5, swap6.accrual_end_date()?, Box::new(swap6))?;

        let tenor = Period::new(2, TimeUnit::Years);
        let swap7 = make_vanillairs_swap_type1(ref_date, tenor, 0.0362295, 5)?;
        engine.add_instrument(5, swap7.accrual_end_date()?, Box::new(swap7))?;

        let tenor = Period::new(3, TimeUnit::Years);
        let swap8 = make_vanillairs_swap_type1(ref_date, tenor, 0.03531375, 5)?;
        engine.add_instrument(5, swap8.accrual_end_date()?, Box::new(swap8))?;

        let tenor = Period::new(4, TimeUnit::Years);
        let swap9 = make_vanillairs_swap_type1(ref_date, tenor, 0.0353595, 5)?;
        engine.add_instrument(5, swap9.accrual_end_date()?, Box::new(swap9))?;

        let optimization_orders = vec![
            vec![(5, 1)],
            vec![(5, 2)],
            vec![(5, 3)],
            vec![(5, 4)],
            vec![(5, 5)],
            vec![(5, 6)],
            vec![(5, 7)],
            vec![(5, 8)],
            vec![(5, 9)],
            vec![(5, 10)],
            vec![(5, 11)],
        ];

        let engine_cell = RefCell::new(engine);
        let bootstrapping_optimization =
            BootstrappingSolver::new(&engine_cell)?.with_optimization_order(optimization_orders);
        bootstrapping_optimization.run()?;

        println!("Bootstrapping optimization completed successfully.");
        println!("Engine state: {}", engine_cell.borrow());

        let duration = start_time.elapsed();
        println!("Optimization took {:?}", duration);

        let binding = engine_cell.borrow();
        let curve = binding
            .market_store()
            .curves_map()
            .get(&5)
            .unwrap()
            .discount_factors()
            .get(9)
            .unwrap();
        assert!((curve - 0.93006371).abs() < 1e-8);

        Ok(())
    }

    #[test]
    fn test_bootstrapping_solver_run_optimization_updates_discount_factors() -> Result<()> {
        let ref_date = Date::new(2025, 7, 18);
        let mut engine = BootstrappingEngine::new(ref_date, Currency::USD);
        engine.market_store_mut().add_curve(5, Currency::USD)?;

        let end_date = ref_date + Period::new(3, TimeUnit::Days);
        let inst1 = make_fixed_instruments(ref_date, end_date, 0.0434, Structure::Zero, 5)?;
        engine.add_instrument(5, end_date, Box::new(inst1))?;

        let optimization_order = vec![vec![(5, 1)]];
        let engine_cell = RefCell::new(engine);
        let solver =
            BootstrappingSolver::new(&engine_cell)?.with_optimization_order(optimization_order);
        solver.run()?;

        let binding = engine_cell.borrow();
        let curve = binding
            .market_store()
            .curves_map()
            .get(&5)
            .unwrap()
            .discount_factors()
            .get(0)
            .unwrap();
        assert!(*curve > 0.0 && *curve <= 1.0);
        Ok(())
    }

    #[test]
    fn test_bootstrapping_solver_run_with_empty_orders_does_nothing() -> Result<()> {
        let ref_date = Date::new(2025, 7, 18);
        let mut engine = BootstrappingEngine::new(ref_date, Currency::USD);
        engine.market_store_mut().add_curve(5, Currency::USD)?;

        let engine_cell = RefCell::new(engine);
        let optimization_orders: Vec<Vec<(usize, usize)>> = vec![];
        let solver =
            BootstrappingSolver::new(&engine_cell)?.with_optimization_order(optimization_orders);
        let result = solver.run();
        assert!(result.is_ok());
        Ok(())
    }

    #[test]
    fn test_bootstrapping_engine_run_optimization_by_order_with_id() -> Result<()> {
        let start_time = Instant::now();
        let ref_date = Date::new(2025, 7, 18);
        let mut engine = BootstrappingEngine::new(ref_date, Currency::USD);
        let bootstrappingmarketstore = engine.market_store_mut();
        bootstrappingmarketstore.add_curve(5, Currency::USD)?;

        let end_date = ref_date + Period::new(3, TimeUnit::Days);
        let inst1 = make_fixed_instruments(ref_date, end_date, 0.0434, Structure::Zero, 5)?;
        engine.add_instrument(5, end_date, Box::new(inst1))?;

        let end_date = ref_date + Period::new(4, TimeUnit::Days);
        let inst2 =
            make_fixed_instruments(ref_date, end_date, 0.0434039240833228, Structure::Zero, 5)?;
        engine.add_instrument(5, end_date, Box::new(inst2))?;

        let tenor = Period::new(1, TimeUnit::Weeks);
        let swap1 = make_vanillairs_swap_type1(ref_date, tenor, 0.0432544, 5)?;
        engine.add_instrument(5, swap1.accrual_end_date()?, Box::new(swap1))?;

        let tenor = Period::new(2, TimeUnit::Weeks);
        let swap2 = make_vanillairs_swap_type1(ref_date, tenor, 0.04335, 5)?;
        engine.add_instrument(5, swap2.accrual_end_date()?, Box::new(swap2))?;

        let tenor = Period::new(1, TimeUnit::Months);
        let swap3 = make_vanillairs_swap_type1(ref_date, tenor, 0.0434345, 5)?;
        engine.add_instrument(5, swap3.accrual_end_date()?, Box::new(swap3))?;

        let tenor = Period::new(2, TimeUnit::Months);
        let swap4 = make_vanillairs_swap_type1(ref_date, tenor, 0.043481, 5)?;
        engine.add_instrument(5, swap4.accrual_end_date()?, Box::new(swap4))?;

        let tenor = Period::new(3, TimeUnit::Months);
        let swap5 = make_vanillairs_swap_type1(ref_date, tenor, 0.043192, 5)?;
        engine.add_instrument(5, swap5.accrual_end_date()?, Box::new(swap5))?;

        let tenor = Period::new(1, TimeUnit::Years);
        let swap6 = make_vanillairs_swap_type1(ref_date, tenor, 0.039811, 5)?;
        engine.add_instrument(5, swap6.accrual_end_date()?, Box::new(swap6))?;

        let tenor = Period::new(2, TimeUnit::Years);
        let swap7 = make_vanillairs_swap_type1(ref_date, tenor, 0.0362295, 5)?;
        engine.add_instrument(5, swap7.accrual_end_date()?, Box::new(swap7))?;

        let tenor = Period::new(3, TimeUnit::Years);
        let swap8 = make_vanillairs_swap_type1(ref_date, tenor, 0.03531375, 5)?;
        engine.add_instrument(5, swap8.accrual_end_date()?, Box::new(swap8))?;

        let tenor = Period::new(4, TimeUnit::Years);
        let swap9 = make_vanillairs_swap_type1(ref_date, tenor, 0.0353595, 5)?;
        engine.add_instrument(5, swap9.accrual_end_date()?, Box::new(swap9))?;

        let optimization_orders = vec![vec![5]];

        let engine_cell = RefCell::new(engine);
        let bootstrapping_optimization = BootstrappingSolver::new(&engine_cell)?
            .with_optimization_order_by_curve_id(optimization_orders);
        bootstrapping_optimization.run()?;

        println!("Bootstrapping optimization completed successfully.");
        println!("Engine state: {}", engine_cell.borrow());

        let duration = start_time.elapsed();
        println!("Optimization took {:?}", duration);

        let binding = engine_cell.borrow();
        let curve = binding
            .market_store()
            .curves_map()
            .get(&5)
            .unwrap()
            .discount_factors()
            .get(9)
            .unwrap();
        assert!((curve - 0.93006371).abs() < 1e-8);

        Ok(())
    }

    #[test]
    fn test_bootstrapping_engine_run_optimization_by_order_with_two_ids() -> Result<()> {
        let ref_date = Date::new(2025, 7, 18);
        let mut engine = BootstrappingEngine::new(ref_date, Currency::USD);
        let bootstrappingmarketstore = engine.market_store_mut();
        bootstrappingmarketstore.add_curve(5, Currency::USD)?;
        bootstrappingmarketstore.add_curve(6, Currency::USD)?;

        let end_date = ref_date + Period::new(3, TimeUnit::Days);
        let inst1 = make_fixed_instruments(ref_date, end_date, 0.0434, Structure::Zero, 5)?;
        engine.add_instrument(5, end_date, Box::new(inst1))?;

        let end_date = ref_date + Period::new(4, TimeUnit::Days);
        let inst2 =
            make_fixed_instruments(ref_date, end_date, 0.0434039240833228, Structure::Zero, 5)?;
        engine.add_instrument(5, end_date, Box::new(inst2))?;

        let tenor = Period::new(1, TimeUnit::Weeks);
        let swap1 = make_vanillairs_swap_type1(ref_date, tenor, 0.0432544, 5)?;
        engine.add_instrument(5, swap1.accrual_end_date()?, Box::new(swap1))?;

        let tenor = Period::new(2, TimeUnit::Weeks);
        let swap2 = make_vanillairs_swap_type1(ref_date, tenor, 0.04335, 5)?;
        engine.add_instrument(5, swap2.accrual_end_date()?, Box::new(swap2))?;

        let tenor = Period::new(1, TimeUnit::Months);
        let swap3 = make_vanillairs_swap_type1(ref_date, tenor, 0.0434345, 5)?;
        engine.add_instrument(5, swap3.accrual_end_date()?, Box::new(swap3))?;

        let tenor = Period::new(2, TimeUnit::Months);
        let swap4 = make_vanillairs_swap_type1(ref_date, tenor, 0.043481, 5)?;
        engine.add_instrument(5, swap4.accrual_end_date()?, Box::new(swap4))?;

        let tenor = Period::new(3, TimeUnit::Months);
        let swap5 = make_vanillairs_swap_type1(ref_date, tenor, 0.043192, 5)?;
        engine.add_instrument(5, swap5.accrual_end_date()?, Box::new(swap5))?;

        let tenor = Period::new(1, TimeUnit::Years);
        let swap6 = make_vanillairs_swap_type1(ref_date, tenor, 0.039811, 5)?;
        engine.add_instrument(5, swap6.accrual_end_date()?, Box::new(swap6))?;

        let tenor = Period::new(2, TimeUnit::Years);
        let swap7 = make_vanillairs_swap_type1(ref_date, tenor, 0.0362295, 5)?;
        engine.add_instrument(5, swap7.accrual_end_date()?, Box::new(swap7))?;

        let tenor = Period::new(3, TimeUnit::Years);
        let swap8 = make_vanillairs_swap_type1(ref_date, tenor, 0.03531375, 6)?;
        engine.add_instrument(6, swap8.accrual_end_date()?, Box::new(swap8))?;

        let tenor = Period::new(4, TimeUnit::Years);
        let swap9 = make_vanillairs_swap_type1(ref_date, tenor, 0.0353595, 6)?;
        engine.add_instrument(6, swap9.accrual_end_date()?, Box::new(swap9))?;

        let optimization_orders = vec![vec![5, 6]];

        let engine_cell = RefCell::new(engine);
        let bootstrapping_optimization = BootstrappingSolver::new(&engine_cell)?
            .with_optimization_order_by_curve_id(optimization_orders);

        let result = bootstrapping_optimization
            .optimization_order
            .clone()
            .unwrap();
        let expected: Vec<Vec<(usize, usize)>> = vec![vec![
            (5, 1),
            (5, 2),
            (5, 3),
            (5, 4),
            (5, 5),
            (5, 6),
            (5, 7),
            (5, 8),
            (5, 9),
            (6, 1),
            (6, 2),
        ]];
        assert_eq!(result, expected);
        Ok(())
    }

    #[test]
    fn test_bootstrapping_engine_run_optimization_by_order_with_two_ids_separate() -> Result<()> {
        let ref_date = Date::new(2025, 7, 18);
        let mut engine = BootstrappingEngine::new(ref_date, Currency::USD);
        let bootstrappingmarketstore = engine.market_store_mut();
        bootstrappingmarketstore.add_curve(5, Currency::USD)?;
        bootstrappingmarketstore.add_curve(6, Currency::USD)?;

        let end_date = ref_date + Period::new(3, TimeUnit::Days);
        let inst1 = make_fixed_instruments(ref_date, end_date, 0.0434, Structure::Zero, 5)?;
        engine.add_instrument(5, end_date, Box::new(inst1))?;

        let end_date = ref_date + Period::new(4, TimeUnit::Days);
        let inst2 =
            make_fixed_instruments(ref_date, end_date, 0.0434039240833228, Structure::Zero, 5)?;
        engine.add_instrument(5, end_date, Box::new(inst2))?;

        let tenor = Period::new(1, TimeUnit::Weeks);
        let swap1 = make_vanillairs_swap_type1(ref_date, tenor, 0.0432544, 5)?;
        engine.add_instrument(5, swap1.accrual_end_date()?, Box::new(swap1))?;

        let tenor = Period::new(2, TimeUnit::Weeks);
        let swap2 = make_vanillairs_swap_type1(ref_date, tenor, 0.04335, 5)?;
        engine.add_instrument(5, swap2.accrual_end_date()?, Box::new(swap2))?;

        let tenor = Period::new(1, TimeUnit::Months);
        let swap3 = make_vanillairs_swap_type1(ref_date, tenor, 0.0434345, 5)?;
        engine.add_instrument(5, swap3.accrual_end_date()?, Box::new(swap3))?;

        let tenor = Period::new(2, TimeUnit::Months);
        let swap4 = make_vanillairs_swap_type1(ref_date, tenor, 0.043481, 5)?;
        engine.add_instrument(5, swap4.accrual_end_date()?, Box::new(swap4))?;

        let tenor = Period::new(3, TimeUnit::Months);
        let swap5 = make_vanillairs_swap_type1(ref_date, tenor, 0.043192, 5)?;
        engine.add_instrument(5, swap5.accrual_end_date()?, Box::new(swap5))?;

        let tenor = Period::new(1, TimeUnit::Years);
        let swap6 = make_vanillairs_swap_type1(ref_date, tenor, 0.039811, 5)?;
        engine.add_instrument(5, swap6.accrual_end_date()?, Box::new(swap6))?;

        let tenor = Period::new(2, TimeUnit::Years);
        let swap7 = make_vanillairs_swap_type1(ref_date, tenor, 0.0362295, 5)?;
        engine.add_instrument(5, swap7.accrual_end_date()?, Box::new(swap7))?;

        let tenor = Period::new(3, TimeUnit::Years);
        let swap8 = make_vanillairs_swap_type1(ref_date, tenor, 0.03531375, 6)?;
        engine.add_instrument(6, swap8.accrual_end_date()?, Box::new(swap8))?;

        let tenor = Period::new(4, TimeUnit::Years);
        let swap9 = make_vanillairs_swap_type1(ref_date, tenor, 0.0353595, 6)?;
        engine.add_instrument(6, swap9.accrual_end_date()?, Box::new(swap9))?;

        let optimization_orders = vec![vec![5], vec![6]];

        let engine_cell = RefCell::new(engine);
        let bootstrapping_optimization = BootstrappingSolver::new(&engine_cell)?
            .with_optimization_order_by_curve_id(optimization_orders);

        let result = bootstrapping_optimization
            .optimization_order
            .clone()
            .unwrap();

        let expected: Vec<Vec<(usize, usize)>> = vec![
            vec![
                (5, 1),
                (5, 2),
                (5, 3),
                (5, 4),
                (5, 5),
                (5, 6),
                (5, 7),
                (5, 8),
                (5, 9),
            ],
            vec![(6, 1), (6, 2)],
        ];

        assert_eq!(result, expected);
        Ok(())
    }

    #[test]
    fn test_bootstrapping_engine_run_to_market_store() -> Result<()> {
        let start_time = Instant::now();
        let ref_date = Date::new(2025, 7, 18);
        let mut engine = BootstrappingEngine::new(ref_date, Currency::USD);
        let bootstrappingmarketstore = engine.market_store_mut();
        bootstrappingmarketstore.add_curve(5, Currency::USD)?;

        let end_date = ref_date + Period::new(3, TimeUnit::Days);
        let inst1 = make_fixed_instruments(ref_date, end_date, 0.0434, Structure::Zero, 5)?;
        engine.add_instrument(5, end_date, Box::new(inst1))?;

        let end_date = ref_date + Period::new(4, TimeUnit::Days);
        let inst2 =
            make_fixed_instruments(ref_date, end_date, 0.0434039240833228, Structure::Zero, 5)?;
        engine.add_instrument(5, end_date, Box::new(inst2))?;

        let tenor = Period::new(1, TimeUnit::Weeks);
        let swap1 = make_vanillairs_swap_type1(ref_date, tenor, 0.0432544, 5)?;
        engine.add_instrument(5, swap1.accrual_end_date()?, Box::new(swap1))?;

        let tenor = Period::new(2, TimeUnit::Weeks);
        let swap2 = make_vanillairs_swap_type1(ref_date, tenor, 0.04335, 5)?;
        engine.add_instrument(5, swap2.accrual_end_date()?, Box::new(swap2))?;

        let tenor = Period::new(1, TimeUnit::Months);
        let swap3 = make_vanillairs_swap_type1(ref_date, tenor, 0.0434345, 5)?;
        engine.add_instrument(5, swap3.accrual_end_date()?, Box::new(swap3))?;

        let tenor = Period::new(2, TimeUnit::Months);
        let swap4 = make_vanillairs_swap_type1(ref_date, tenor, 0.043481, 5)?;
        engine.add_instrument(5, swap4.accrual_end_date()?, Box::new(swap4))?;

        let tenor = Period::new(3, TimeUnit::Months);
        let swap5 = make_vanillairs_swap_type1(ref_date, tenor, 0.043192, 5)?;
        engine.add_instrument(5, swap5.accrual_end_date()?, Box::new(swap5))?;

        let tenor = Period::new(1, TimeUnit::Years);
        let swap6 = make_vanillairs_swap_type1(ref_date, tenor, 0.039811, 5)?;
        engine.add_instrument(5, swap6.accrual_end_date()?, Box::new(swap6))?;

        let tenor = Period::new(2, TimeUnit::Years);
        let swap7 = make_vanillairs_swap_type1(ref_date, tenor, 0.0362295, 5)?;
        engine.add_instrument(5, swap7.accrual_end_date()?, Box::new(swap7))?;

        let tenor = Period::new(3, TimeUnit::Years);
        let swap8 = make_vanillairs_swap_type1(ref_date, tenor, 0.03531375, 5)?;
        engine.add_instrument(5, swap8.accrual_end_date()?, Box::new(swap8))?;

        let tenor = Period::new(4, TimeUnit::Years);
        let swap9 = make_vanillairs_swap_type1(ref_date, tenor, 0.0353595, 5)?;
        engine.add_instrument(5, swap9.accrual_end_date()?, Box::new(swap9))?;

        let optimization_orders = vec![vec![5]];

        let engine_cell = RefCell::new(engine);
        let bootstrapping_optimization = BootstrappingSolver::new(&engine_cell)?
            .with_optimization_order_by_curve_id(optimization_orders);
        bootstrapping_optimization.run()?;

        println!("Bootstrapping optimization completed successfully.");
        println!("Engine state: {}", engine_cell.borrow());

        let duration = start_time.elapsed();
        println!("Optimization took {:?}", duration);

        let binding = engine_cell.borrow();
        let marketstore = MarketStore::try_from(binding.market_store())?;

        print!("MarketStore state: {}", marketstore);

        assert!(marketstore.get_index(5).is_ok());

        Ok(())
    }

    #[test]
    fn test_bootstrapping_engine_run_optimization_special_case() -> Result<()> {
        // real case for the bootstrapping engine at 11/08/2025
        let start_time = Instant::now();
        let ref_date = Date::new(2025, 8, 11);
        let mut engine = BootstrappingEngine::new(ref_date, Currency::USD);
        let bootstrappingmarketstore = engine.market_store_mut();
        bootstrappingmarketstore.add_curve(5, Currency::USD)?;

        // ON rate
        let end_date = ref_date + Period::new(1, TimeUnit::Days);
        let inst1 = make_fixed_instruments(ref_date, end_date, 0.0435, Structure::Zero, 5)?;
        engine.add_instrument(5, end_date, Box::new(inst1))?;

        // TN rate
        let end_date = ref_date + Period::new(2, TimeUnit::Days);
        let inst2 =
            make_fixed_instruments(ref_date, end_date, 0.043502628124962900, Structure::Zero, 5)?;
        engine.add_instrument(5, end_date, Box::new(inst2))?;

        // swaps zero rates
        let swaps_rates = vec![
            ("1W".to_string(), 4.3507),
            ("2W".to_string(), 4.34924),
            ("1M".to_string(), 4.3638),
            ("2M".to_string(), 4.29165),
            ("3M".to_string(), 4.23707),
            ("4M".to_string(), 4.1836),
            ("5M".to_string(), 4.12685),
            ("6M".to_string(), 4.07435),
            ("7M".to_string(), 4.0334),
            ("8M".to_string(), 3.98825),
            ("9M".to_string(), 3.94915),
            ("10M".to_string(), 3.91115),
            ("11M".to_string(), 3.87595),
            ("12M".to_string(), 3.83895),
        ];

        for (tenor, rate) in swaps_rates {
            let tenor = Period::from_str(&tenor)?;
            let swap = make_vanillairs_swap_type1(ref_date, tenor, rate * 0.01, 5)?;
            engine.add_instrument(5, swap.last_payment_date(), Box::new(swap))?;
        }

        // swaps bullet rates
        let swaps_rates = vec![
            ("2Y".to_string(), 3.5109),
            ("3Y".to_string(), 3.42375),
            ("4Y".to_string(), 3.4203),
            ("5Y".to_string(), 3.4515),
            ("6Y".to_string(), 3.5031),
            ("7Y".to_string(), 3.561125),
            ("8Y".to_string(), 3.62075),
            ("9Y".to_string(), 3.67823),
            ("10Y".to_string(), 3.733925),
            ("12Y".to_string(), 3.8363),
            ("15Y".to_string(), 3.9521),
            ("20Y".to_string(), 4.0438),
            ("25Y".to_string(), 4.04545),
            ("30Y".to_string(), 4.007005),
        ];

        for (tenor, rate) in swaps_rates {
            let tenor = Period::from_str(&tenor)?;
            let swap = make_vanillairs_swap_type2(ref_date, tenor, rate * 0.01, 5)?;
            engine.add_instrument(5, swap.last_payment_date(), Box::new(swap))?;
        }

        let optimization_orders = vec![vec![5]];

        let engine_cell = RefCell::new(engine);
        let bootstrapping_optimization = BootstrappingSolver::new(&engine_cell)?
            .with_optimization_order_by_curve_id(optimization_orders);
        bootstrapping_optimization.run()?;

        println!("Bootstrapping optimization completed successfully.");
        println!("Engine state: {}", engine_cell.borrow());

        let duration = start_time.elapsed();
        println!("Optimization took {:?}", duration);

        let binding = engine_cell.borrow();
        let curve = binding
            .market_store()
            .curves_map()
            .get(&5)
            .unwrap()
            .discount_factors();

        assert!((*curve.get(0).unwrap() - 1.0).abs() < 1e-8);
        assert!((*curve.get(1).unwrap() - 0.9998791812655972).abs() < 1e-8);
        assert!((*curve.get(10).unwrap() - 0.979363662074759).abs() < 1e-8);
        assert!((*curve.get(15).unwrap() - 0.9650548104528078).abs() < 1e-8);
        assert!((*curve.get(30).unwrap() - 0.2994635491003804).abs() < 1e-8);

        Ok(())
    }

    #[test]
    fn test_estimate_optimization_order() -> Result<()> {
        let ref_date = Date::new(2025, 7, 18);
        let mut engine = BootstrappingEngine::new(ref_date, Currency::USD);
        let bootstrappingmarketstore = engine.market_store_mut();
        bootstrappingmarketstore.add_curve(5, Currency::USD)?;
        bootstrappingmarketstore.add_curve(6, Currency::USD)?;

        let end_date = ref_date + Period::new(3, TimeUnit::Days);
        let inst1 = make_fixed_instruments(ref_date, end_date, 0.0434, Structure::Zero, 5)?;
        engine.add_instrument(5, end_date, Box::new(inst1))?;

        let end_date = ref_date + Period::new(4, TimeUnit::Days);
        let inst2 =
            make_fixed_instruments(ref_date, end_date, 0.0434039240833228, Structure::Zero, 5)?;
        engine.add_instrument(5, end_date, Box::new(inst2))?;

        let tenor = Period::new(1, TimeUnit::Weeks);
        let swap1 = make_vanillairs_swap_type1(ref_date, tenor, 0.0432544, 5)?;
        engine.add_instrument(5, swap1.accrual_end_date()?, Box::new(swap1))?;

        let tenor = Period::new(2, TimeUnit::Weeks);
        let swap2 = make_vanillairs_swap_type1(ref_date, tenor, 0.04335, 5)?;
        engine.add_instrument(5, swap2.accrual_end_date()?, Box::new(swap2))?;

        let tenor = Period::new(1, TimeUnit::Months);
        let swap3 = make_vanillairs_swap_type1(ref_date, tenor, 0.0434345, 5)?;
        engine.add_instrument(5, swap3.accrual_end_date()?, Box::new(swap3))?;

        let tenor = Period::new(2, TimeUnit::Months);
        let swap4 = make_vanillairs_swap_type1(ref_date, tenor, 0.043481, 5)?;
        engine.add_instrument(5, swap4.accrual_end_date()?, Box::new(swap4))?;

        let tenor = Period::new(3, TimeUnit::Months);
        let swap5 = make_vanillairs_swap_type1(ref_date, tenor, 0.043192, 5)?;
        engine.add_instrument(5, swap5.accrual_end_date()?, Box::new(swap5))?;

        let tenor = Period::new(1, TimeUnit::Years);
        let swap6 = make_vanillairs_swap_type1(ref_date, tenor, 0.039811, 5)?;
        engine.add_instrument(5, swap6.accrual_end_date()?, Box::new(swap6))?;

        let tenor = Period::new(2, TimeUnit::Years);
        let swap7 = make_vanillairs_swap_type1(ref_date, tenor, 0.0362295, 5)?;
        engine.add_instrument(5, swap7.accrual_end_date()?, Box::new(swap7))?;

        let tenor = Period::new(3, TimeUnit::Years);
        let swap8 = make_vanillairs_swap_type1(ref_date, tenor, 0.03531375, 6)?;
        engine.add_instrument(6, swap8.accrual_end_date()?, Box::new(swap8))?;

        let tenor = Period::new(4, TimeUnit::Years);
        let swap9 = make_vanillairs_swap_type1(ref_date, tenor, 0.0353595, 6)?;
        engine.add_instrument(6, swap9.accrual_end_date()?, Box::new(swap9))?;

        let engine_cell = RefCell::new(engine);
        let bootstrapping_optimization = BootstrappingSolver::new(&engine_cell)?.with_print(true);

        let estimate_order = bootstrapping_optimization.estimate_optimization_order()?;

        assert!(estimate_order.len() == 4);
        assert!(estimate_order[0] == vec![(5, 1), (5, 2)]);
        assert!(estimate_order[1] == vec![(5, 3), (5, 4), (5, 5), (5, 6), (5, 7), (5, 8)]);
        assert!(estimate_order[2] == vec![(5, 9)]);
        assert!(estimate_order[3] == vec![(6, 1), (6, 2)]);

        Ok(())
    }

    #[test]
    fn test_bootstrapping_engine_run_optimization_special_case_and_estimate_optimization_order(
    ) -> Result<()> {
        // real case for the bootstrapping engine at 11/08/2025
        let start_time = Instant::now();
        let ref_date = Date::new(2025, 8, 11);
        let mut engine = BootstrappingEngine::new(ref_date, Currency::USD);
        let bootstrappingmarketstore = engine.market_store_mut();
        bootstrappingmarketstore.add_curve(5, Currency::USD)?;

        // ON rate
        let end_date = ref_date + Period::new(1, TimeUnit::Days);
        let inst1 = make_fixed_instruments(ref_date, end_date, 0.0435, Structure::Zero, 5)?;
        engine.add_instrument(5, end_date, Box::new(inst1))?;

        // TN rate
        let end_date = ref_date + Period::new(2, TimeUnit::Days);
        let inst2 =
            make_fixed_instruments(ref_date, end_date, 0.043502628124962900, Structure::Zero, 5)?;
        engine.add_instrument(5, end_date, Box::new(inst2))?;

        // swaps zero rates
        let swaps_rates = vec![
            ("1W".to_string(), 4.3507),
            ("2W".to_string(), 4.34924),
            ("1M".to_string(), 4.3638),
            ("2M".to_string(), 4.29165),
            ("3M".to_string(), 4.23707),
            ("4M".to_string(), 4.1836),
            ("5M".to_string(), 4.12685),
            ("6M".to_string(), 4.07435),
            ("7M".to_string(), 4.0334),
            ("8M".to_string(), 3.98825),
            ("9M".to_string(), 3.94915),
            ("10M".to_string(), 3.91115),
            ("11M".to_string(), 3.87595),
            ("12M".to_string(), 3.83895),
        ];

        for (tenor, rate) in swaps_rates {
            let tenor = Period::from_str(&tenor)?;
            let swap = make_vanillairs_swap_type1(ref_date, tenor, rate * 0.01, 5)?;
            engine.add_instrument(5, swap.last_payment_date(), Box::new(swap))?;
        }

        // swaps bullet rates
        let swaps_rates = vec![
            ("2Y".to_string(), 3.5109),
            ("3Y".to_string(), 3.42375),
            ("4Y".to_string(), 3.4203),
            ("5Y".to_string(), 3.4515),
            ("6Y".to_string(), 3.5031),
            ("7Y".to_string(), 3.561125),
            ("8Y".to_string(), 3.62075),
            ("9Y".to_string(), 3.67823),
            ("10Y".to_string(), 3.733925),
            ("12Y".to_string(), 3.8363),
            ("15Y".to_string(), 3.9521),
            ("20Y".to_string(), 4.0438),
            ("25Y".to_string(), 4.04545),
            ("30Y".to_string(), 4.007005),
        ];

        for (tenor, rate) in swaps_rates {
            let tenor = Period::from_str(&tenor)?;
            let swap = make_vanillairs_swap_type2(ref_date, tenor, rate * 0.01, 5)?;
            engine.add_instrument(5, swap.last_payment_date(), Box::new(swap))?;
        }

        let engine_cell = RefCell::new(engine);
        let bootstrapping_optimization = BootstrappingSolver::new(&engine_cell)?.with_print(true);
        bootstrapping_optimization.run()?;

        println!("Bootstrapping optimization completed successfully.");
        println!("Engine state: {}", engine_cell.borrow());

        let duration = start_time.elapsed();
        println!("Optimization took {:?}", duration);

        let binding = engine_cell.borrow();
        let curve = binding
            .market_store()
            .curves_map()
            .get(&5)
            .unwrap()
            .discount_factors();

        assert!((*curve.get(0).unwrap() - 1.0).abs() < 1e-8);
        assert!((*curve.get(1).unwrap() - 0.9998791812655972).abs() < 1e-8);
        assert!((*curve.get(10).unwrap() - 0.979363662074759).abs() < 1e-8);
        assert!((*curve.get(15).unwrap() - 0.9650548104528078).abs() < 1e-8);
        assert!((*curve.get(30).unwrap() - 0.2994635491003804).abs() < 1e-8);

        Ok(())
    }
}

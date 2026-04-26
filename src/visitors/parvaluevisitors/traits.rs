use crate::{models::traits::Model, visitors::{fixingvisitor::fixingvisitor::FixingVisitor, npvvisitors::npvconstvisitor::NPVConstVisitor}};


/// Helper that bundles an instrument reference with its NPV and fixing visitors.
/// Used internally by `ParValueConstVisitor` implementations as the cost-function context.
pub struct ParValue<'a, T> {
   pub eval: &'a T,
   pub npv_visitor: Box<NPVConstVisitor<'a>>,
   pub fixing_visitor: Box<FixingVisitor<'a>>,
   pub target_cost: Option<f64>,
}

impl<'a, T> ParValue<'a, T> {
    pub fn new(eval: &'a T, model: &'a dyn Model) -> Self {
        let npv_visitor = NPVConstVisitor::new(model, true);
        let fixing_visitor = FixingVisitor::new(model);
        ParValue {
            eval,
            npv_visitor: Box::new(npv_visitor),
            fixing_visitor: Box::new(fixing_visitor),
            target_cost: None,
        }
    }

    // create a new ParValue with NVPConstVisitor in local currency
    pub fn new_with_local_currency_npv(eval: &'a T, model: &'a dyn Model) -> Self {
        let mut npv_visitor = NPVConstVisitor::new(model, true);
        npv_visitor.set_in_local_currency(true);
        let fixing_visitor = FixingVisitor::new(model);
        ParValue {
            eval,
            npv_visitor: Box::new(npv_visitor),
            fixing_visitor: Box::new(fixing_visitor),
            target_cost: None,
        }
    }

    pub fn set_target_cost(&mut self, target_cost: f64) -> &mut Self {
        self.target_cost = Some(target_cost);
        self
    } 

}


/// Calculates the par rate or par spread of an instrument.
///
/// Finds the rate (or spread) that sets the NPV to zero (or to `target_cost` when provided).
/// For swaps, `target_cost` should be the NPV of the fixed leg so the par rate is solved
/// for the floating leg.
pub struct ParValueConstVisitor<'a> {
    pub model: &'a dyn Model,
    pub target_cost: Option<f64>,
}

impl<'a> ParValueConstVisitor<'a> {
    pub fn new(model: &'a dyn Model) -> Self {
        ParValueConstVisitor { 
            model: model,
            target_cost: None,
        }
    }

    pub fn new_with_target_cost(model: &'a dyn Model, target_cost: f64) -> Self {
        ParValueConstVisitor { 
            model: model,
            target_cost: Some(target_cost),
        }
    }

    pub fn set_target_cost(&mut self, target_cost: f64) -> &mut Self {
        self.target_cost = Some(target_cost);
        self
    }   
}
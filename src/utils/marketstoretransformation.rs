use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};

use crate::{
    core::marketstore::MarketStore,
    math::interpolation::enums::Interpolator,
    rates::{
        indexstore::{IndexStore, ReadIndex},
        interestrate::RateDefinition,
        interestrateindex::traits::InterestRateIndexTrait,
        traits::HasReferenceDate,
        yieldtermstructure::{
            compositetermstructure::CompositeTermStructure,
            flatforwardtermstructure::FlatForwardTermStructure,
            tenorspreadratetermstructure::TenorSpreadRateTermStructure,
            tenorspreadratiotermstructure::TenorSpreadRatioTermStructure,
            zeroratetermstructure::ZeroRateTermStructure,
        },
    },
    time::{date::Date, period::Period},
    utils::errors::{AtlasError, Result},
};
use std::collections::HashMap;

/// Supported curve transformation types.
///
/// Each variant describes how the term structure of one or more indices
/// is modified in-place on the `MarketStore`.
#[derive(Debug, Serialize, Deserialize, Clone)]
pub enum TransformationType {
    /// Parallel shift in discount-factor space.
    /// The shift curve is a flat forward at `shift_value`; the result is
    /// `P_composite(t,T) = P_base(t,T) · P_flat_shift(t,T)`.
    ParallelShift,
    /// Tenor-based shift using a `ZeroRateTermStructure`.
    /// The shift values are defined per tenor via `shift_term_structure`;
    /// the result is `P_composite(t,T) = P_base(t,T) · P_shift(t,T)`.
    TenorBasedShift,
    /// Replaces the curve with `base_curve + spread_curve` (in DF space).
    /// `apply_to` cannot be `"All"`.
    BaseAndSpread,
    /// Replaces the curve with `base_curve · (apply_to_curve / base_curve)`
    /// — i.e. the spread is extracted implicitly from the ratio of the two curves.
    /// `apply_to` cannot be `"All"`.
    ImplicitBaseAndSpread,
    /// Duplicates `base_term_structure` under the name `apply_to`, then
    /// applies a tenor-based spread on top. Creates a new index in the store.
    /// `apply_to` cannot be `"All"`.
    NewCurveAndSpread,
}

/// A (tenor, value) pair used to define a term structure by tenor offset.
///
/// The `tenor` is added to the index's reference date to produce an absolute date.
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct TenorBasedValues {
    pub tenor: Period,
    pub value: f64,
}

/// Describes a single curve transformation to apply to a `MarketStore`.
///
/// ## Fields
/// * `apply_to` — name of the index to transform, or `"All"` to apply to every index
///   (only valid for `ParallelShift` and `TenorBasedShift`).
/// * `transformation_type` — which transformation to apply.
/// * `shift_value` — flat shift magnitude; required for `ParallelShift`.
/// * `rate_definition` — compounding convention for the shift curve; required for all
///   types except `ImplicitBaseAndSpread`.
/// * `shift_term_structure` — per-tenor shift values; required for `TenorBasedShift`.
/// * `base_term_structure` — name of the base index; required for `BaseAndSpread`,
///   `ImplicitBaseAndSpread`, and `NewCurveAndSpread`.
/// * `spread_term_structure` — per-tenor spread values; required for `BaseAndSpread`
///   and `NewCurveAndSpread`.
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct CurveTransformations {
    pub apply_to: String,
    pub transformation_type: TransformationType,
    pub shift_value: Option<f64>,
    pub rate_definition: Option<RateDefinition>,
    pub shift_term_structure: Option<Vec<TenorBasedValues>>,
    pub base_term_structure: Option<String>,
    pub spread_term_structure: Option<Vec<TenorBasedValues>>,
}

/// Resolves the list of indices to transform based on `apply_to`.
/// Returns all indices if `apply_to == "All"`, or a single-element vec otherwise.
fn resolve_curves(
    apply_to: &str,
    curve_map: &HashMap<String, usize>,
    index_store: &IndexStore,
) -> Result<Vec<Arc<RwLock<dyn InterestRateIndexTrait>>>> {
    if apply_to == "All" {
        curve_map
            .values()
            .map(|&id| index_store.get_index(id))
            .collect()
    } else {
        let id = curve_map.get(apply_to).ok_or_else(|| {
            AtlasError::InvalidValueErr(format!("Curve {} does not exist", apply_to))
        })?;
        Ok(vec![index_store.get_index(*id)?])
    }
}

/// Applies a list of curve transformations **in-place** on `market_store`.
///
/// Each transformation modifies the term structure of one or more indices
/// by calling `link_term_structure` on the underlying `IndexStore`.
/// Transformations are applied sequentially in the order given, so later
/// entries see the already-modified curves from earlier entries.
///
/// ## Parameters
/// * `market_store` — store to mutate.
/// * `transformations` — ordered list of transformations to apply.
///
/// ## Errors
/// Returns `Err` if a referenced curve does not exist, or if a required
/// field (`shift_value`, `rate_definition`, `base_term_structure`, etc.) is missing.
///
/// ## Disclaimer
/// All indices must have names set; unnamed indices will cause a panic.
pub fn apply_curve_transformations(
    market_store: &mut MarketStore,
    transformations: Vec<CurveTransformations>,
) -> Result<()> {
    transformations
        .iter()
        .try_for_each(|transform| -> Result<()> {
            let curve_map = market_store.index_store().get_index_map()?;
            match transform.transformation_type {
                TransformationType::ParallelShift => {
                    let mut curves = resolve_curves(
                        &transform.apply_to,
                        &curve_map,
                        market_store.index_store(),
                    )?;
                    curves.iter_mut().try_for_each(|index| -> Result<()> {
                        let index_name = index.read_index()?.name().unwrap();
                        let shift = match transform.shift_value {
                            Some(v) => v,
                            None => {
                                return Err(AtlasError::MissingRequiredField(
                                    "shift_value".to_string(),
                                )
                                .into())
                            }
                        };
                        let rate_definition =
                            transform
                                .rate_definition
                                .ok_or(AtlasError::MissingRequiredField(
                                    "rate_definition for ParallelShift".to_string(),
                                ))?;

                        let flat = Arc::new(FlatForwardTermStructure::new(
                            market_store.reference_date(),
                            shift,
                            rate_definition,
                        ));
                        let composite = Arc::new(CompositeTermStructure::new(
                            flat,
                            index.read_index()?.term_structure()?.clone(),
                        ));

                        let id = curve_map.get(&index_name).unwrap().clone();
                        market_store
                            .mut_index_store()
                            .link_term_structure(id, composite)?;
                        Ok(())
                    })?;
                }
                TransformationType::TenorBasedShift => {
                    let mut curves = resolve_curves(
                        &transform.apply_to,
                        &curve_map,
                        market_store.index_store(),
                    )?;
                    curves.iter_mut().try_for_each(|index| -> Result<()> {
                        let index_name = index.read_index()?.name().unwrap();
                        let term_structure = match &transform.shift_term_structure {
                            Some(v) => v,
                            None => {
                                return Err(AtlasError::MissingRequiredField(
                                    "term_structure".to_string(),
                                )
                                .into())
                            }
                        };
                        let reference_date = index
                            .read_index()?
                            .term_structure()?
                            .reference_date()
                            .clone();
                        let (tenors, values): (Vec<Date>, Vec<f64>) = term_structure
                            .iter()
                            .map(|v| (reference_date.clone() + v.tenor.clone(), v.value))
                            .unzip();
                        let rate_definition =
                            transform
                                .rate_definition
                                .ok_or(AtlasError::MissingRequiredField(
                                    "rate_definition for TenorBasedShift".to_string(),
                                ))?;
                        let shift = Arc::new(ZeroRateTermStructure::new(
                            market_store.reference_date(),
                            tenors,
                            values,
                            rate_definition,
                            Interpolator::Linear,
                            true,
                        )?);
                        let composite = Arc::new(CompositeTermStructure::new(
                            shift,
                            index.read_index()?.term_structure()?.clone(),
                        ));
                        let id = curve_map.get(&index_name).unwrap().clone();
                        market_store
                            .mut_index_store()
                            .link_term_structure(id, composite)?;
                        Ok(())
                    })?;
                }
                TransformationType::BaseAndSpread => {
                    if transform.apply_to == "All" {
                        return Err(AtlasError::InvalidValueErr(
                            "apply_to cannot be All for BaseAndSpread transformation".to_string(),
                        ));
                    }
                    let id = curve_map.get(&transform.apply_to).ok_or_else(|| {
                        AtlasError::InvalidValueErr(format!(
                            "Curve {} does not exist",
                            transform.apply_to
                        ))
                    })?;
                    let base = transform.base_term_structure.as_ref().ok_or_else(|| {
                        AtlasError::MissingRequiredField("base_term_structure".to_string())
                    })?;
                    let id_base = curve_map.get(base).ok_or_else(|| {
                        AtlasError::InvalidValueErr(format!("Base curve {} does not exist", base))
                    })?;
                    let base_term_structure = market_store
                        .index_store()
                        .get_index(*id_base)?
                        .read_index()?
                        .term_structure()?;
                    let spread = transform.spread_term_structure.as_ref().ok_or_else(|| {
                        AtlasError::MissingRequiredField("spread_term_structure".to_string())
                    })?;
                    let (tenors, spread_values) =
                        spread.iter().map(|v| (v.tenor.clone(), v.value)).unzip();
                    let rate_definition =
                        transform
                            .rate_definition
                            .ok_or(AtlasError::MissingRequiredField(
                                "rate_definition for BaseAndSpread".to_string(),
                            ))?;
                    let spread_term_structure = Arc::new(TenorSpreadRateTermStructure::new(
                        market_store.reference_date(),
                        tenors,
                        spread_values,
                        rate_definition,
                        Interpolator::Linear,
                        true,
                    )?);
                    let composite = Arc::new(CompositeTermStructure::new(
                        base_term_structure,
                        spread_term_structure,
                    ));
                    market_store
                        .mut_index_store()
                        .link_term_structure(*id, composite)?;
                }
                TransformationType::ImplicitBaseAndSpread => {
                    if transform.apply_to == "All" {
                        return Err(AtlasError::InvalidValueErr(
                            "apply_to cannot be All for ImplicitBaseAndSpread transformation"
                                .to_string(),
                        ));
                    }
                    let id = curve_map.get(&transform.apply_to).ok_or_else(|| {
                        AtlasError::InvalidValueErr(format!(
                            "Curve {} does not exist",
                            transform.apply_to
                        ))
                    })?;
                    let index = market_store.index_store().get_index(*id)?.clone();
                    let spread_base_structure = index.read_index()?.term_structure()?;
                    let base = transform.base_term_structure.as_ref().ok_or_else(|| {
                        AtlasError::MissingRequiredField("base_term_structure".to_string())
                    })?;
                    let id_base = curve_map.get(base).ok_or_else(|| {
                        AtlasError::InvalidValueErr(format!("Base curve {} does not exist", base))
                    })?;
                    let base_term_structure = market_store
                        .index_store()
                        .get_index(*id_base)?
                        .read_index()?
                        .term_structure()?;
                    let spread_term_structure = Arc::new(TenorSpreadRatioTermStructure::new(
                        spread_base_structure,
                        base_term_structure.clone(),
                    ));
                    let composite = Arc::new(CompositeTermStructure::new(
                        base_term_structure,
                        spread_term_structure,
                    ));
                    market_store
                        .mut_index_store()
                        .link_term_structure(*id, composite)?;
                }
                TransformationType::NewCurveAndSpread => {
                    if transform.apply_to == "All" {
                        return Err(AtlasError::InvalidValueErr(
                            "apply_to cannot be All for NewCurveAndSpread transformation"
                                .to_string(),
                        ));
                    }

                    let base = match &transform.base_term_structure {
                        Some(v) => v,
                        None => {
                            return Err(AtlasError::MissingRequiredField(
                                "base_term_structure".to_string(),
                            )
                            .into())
                        }
                    };

                    let spread = match &transform.spread_term_structure {
                        Some(v) => v,
                        None => {
                            return Err(AtlasError::MissingRequiredField(
                                "spread_term_structure".to_string(),
                            )
                            .into())
                        }
                    };

                    // check if the base curve exists
                    let id_base = match curve_map.get(base) {
                        Some(v) => v,
                        None => {
                            return Err(AtlasError::InvalidValueErr(format!(
                                "Base curve {} does not exist",
                                base
                            ))
                            .into())
                        }
                    };

                    let new_id = market_store
                        .mut_index_store()
                        .duplicate_index(*id_base, transform.apply_to.clone())?;
                    let base_term_structure = market_store
                        .index_store()
                        .get_index_by_name(transform.apply_to.clone())?
                        .read_index()?
                        .term_structure()?;
                    let (tenors, spread_values) =
                        spread.iter().map(|v| (v.tenor.clone(), v.value)).unzip();
                    let rate_definition =
                        transform
                            .rate_definition
                            .ok_or(AtlasError::MissingRequiredField(
                                "rate_definition for NewCurveAndSpread".to_string(),
                            ))?;
                    let spread_term_structure = Arc::new(TenorSpreadRateTermStructure::new(
                        market_store.reference_date(),
                        tenors,
                        spread_values,
                        rate_definition,
                        Interpolator::Linear,
                        true,
                    )?);
                    let composite = Arc::new(CompositeTermStructure::new(
                        spread_term_structure,
                        base_term_structure,
                    ));
                    market_store
                        .mut_index_store()
                        .link_term_structure(new_id, composite)?;
                }
            }
            Ok(())
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::{
        collections::HashMap,
        sync::{Arc, RwLock},
    };

    use crate::{
        core::marketstore::MarketStore,
        currencies::enums::Currency,
        math::interpolation::enums::Interpolator,
        rates::{
            enums::Compounding,
            indexstore::ReadIndex,
            interestrate::RateDefinition,
            interestrateindex::{iborindex::IborIndex, overnightindex::OvernightIndex},
            traits::{HasReferenceDate, YieldProvider},
            yieldtermstructure::{
                flatforwardtermstructure::FlatForwardTermStructure,
                tenorspreadratetermstructure::TenorSpreadRateTermStructure,
                zeroratetermstructure::ZeroRateTermStructure,
            },
        },
        time::{
            date::Date,
            daycounter::DayCounter,
            enums::{Frequency, TimeUnit},
            period::Period,
        },
        utils::{errors::Result, marketstoretransformation::TenorBasedValues},
    };

    use super::{apply_curve_transformations, CurveTransformations, TransformationType};

    pub fn create_store(ref_date: Date) -> Result<MarketStore> {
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

        let zero_rate = Arc::new(ZeroRateTermStructure::new(
            ref_date,
            vec![
                ref_date,
                ref_date + Period::new(1, TimeUnit::Years),
                ref_date + Period::new(2, TimeUnit::Years),
                ref_date + Period::new(3, TimeUnit::Years),
            ],
            vec![0.1, 0.03, 0.04, 0.05],
            RateDefinition::default(),
            Interpolator::Linear,
            true,
        )?);

        let zero_rate_base = Arc::new(ZeroRateTermStructure::new(
            ref_date,
            vec![
                ref_date,
                ref_date + Period::new(1, TimeUnit::Years),
                ref_date + Period::new(2, TimeUnit::Years),
                ref_date + Period::new(3, TimeUnit::Years),
            ],
            vec![0.0, 0.02, 0.03, 0.04],
            RateDefinition::default(),
            Interpolator::Linear,
            true,
        )?);

        let mut ibor_fixings = HashMap::new();
        ibor_fixings.insert(Date::new(2021, 9, 1), 0.02); // today
        ibor_fixings.insert(Date::new(2021, 8, 31), 0.02); // yesterday

        let ibor_index = IborIndex::new(forecast_curve_1.reference_date())
            .with_fixings(ibor_fixings)
            .with_term_structure(forecast_curve_1)
            .with_frequency(Frequency::Annual)?
            .with_name(Some("ICP".to_string()));

        market_store
            .mut_index_store()
            .add_index(0, Arc::new(RwLock::new(ibor_index)))?;

        let mut overnight_fixings = HashMap::new();
        overnight_fixings.insert(Date::new(2020, 9, 1), 0.06); // today
        overnight_fixings.insert(Date::new(2020, 8, 31), 0.06); // yesterday

        let overnigth_index = OvernightIndex::new(forecast_curve_2.reference_date())
            .with_term_structure(forecast_curve_2)
            .with_fixings(overnight_fixings)
            .with_name(Some("overnight_index".to_string()));

        market_store
            .mut_index_store()
            .add_index(1, Arc::new(RwLock::new(overnigth_index)))?;

        let discount_index = IborIndex::new(discount_curve.reference_date())
            .with_term_structure(discount_curve)
            .with_frequency(Frequency::Annual)?
            .with_name(Some("discount_index".to_string()));

        market_store
            .mut_index_store()
            .add_index(2, Arc::new(RwLock::new(discount_index)))?;

        let zero_index = IborIndex::new(zero_rate.reference_date())
            .with_term_structure(zero_rate)
            .with_frequency(Frequency::Annual)?
            .with_name(Some("zero_index".to_string()));

        market_store
            .mut_index_store()
            .add_index(3, Arc::new(RwLock::new(zero_index)))?;

        let zero_index_spread = IborIndex::new(zero_rate_base.reference_date())
            .with_term_structure(zero_rate_base)
            .with_frequency(Frequency::Annual)?
            .with_name(Some("zero_index_base".to_string()));

        market_store
            .mut_index_store()
            .add_index(4, Arc::new(RwLock::new(zero_index_spread)))?;

        return Ok(market_store);
    }

    #[test]
    fn test_marketstoretransformation() -> Result<()> {
        let date = Date::new(2024, 3, 21);
        let mut market_store = create_store(date)?;

        let index = market_store
            .index_store()
            .get_index_by_name("ICP".to_string())
            .unwrap();

        let term_structure = index.read_index().unwrap().term_structure().unwrap();

        let fwd_start = market_store.reference_date();
        let fwd_end = market_store.reference_date() + Period::new(1, TimeUnit::Years);

        let rate = term_structure
            .forward_rate(
                fwd_start,
                fwd_end,
                Compounding::Simple,
                Frequency::Annual,
                DayCounter::Actual360,
            )
            .unwrap();

        let transformations = vec![CurveTransformations {
            apply_to: "All".to_string(),
            transformation_type: TransformationType::ParallelShift,
            shift_value: Some(0.01),
            rate_definition: Some(RateDefinition::default()),
            shift_term_structure: None,
            base_term_structure: None,
            spread_term_structure: None,
        }];

        let _ = apply_curve_transformations(&mut market_store, transformations).unwrap();

        let index = market_store
            .index_store()
            .get_index_by_name("ICP".to_string())
            .unwrap();

        let term_structure = index.read_index().unwrap().term_structure().unwrap();
        let second_rate = term_structure
            .forward_rate(
                fwd_start,
                fwd_end,
                Compounding::Simple,
                Frequency::Annual,
                DayCounter::Actual360,
            )
            .unwrap();

        println!("Rate: {:?}", rate);
        println!("Second Rate: {:?}", second_rate);
        assert!(
            (second_rate
                - (((1.0 + 0.02 * 365.0 / 360.0) * (1.0 + 0.01 * 365.0 / 360.0)) - 1.0) * 360.0
                    / 365.0)
                .abs()
                < 0.00001
        );

        let first_curve_map = market_store.index_store().get_index_map().unwrap();
        let second_curve_map = market_store.index_store().get_index_map().unwrap();

        for (k, v) in first_curve_map.iter() {
            let second_v = second_curve_map.get(k).unwrap();
            assert_eq!(v, second_v);
        }
        assert_eq!(first_curve_map.len(), second_curve_map.len());

        Ok(())
    }

    #[test]
    fn test_apply_curve_transformations_to_one() -> Result<()> {
        let date = Date::new(2024, 3, 21);
        let mut market_store = create_store(date).unwrap();

        let transformations = vec![CurveTransformations {
            apply_to: "ICP".to_string(),
            transformation_type: TransformationType::ParallelShift,
            shift_value: Some(0.01),
            rate_definition: Some(RateDefinition::default()),
            shift_term_structure: None,
            base_term_structure: None,
            spread_term_structure: None,
        }];

        let index = market_store
            .index_store()
            .get_index_by_name("ICP".to_string())
            .unwrap();
        let term_structure = index.read_index().unwrap().term_structure().unwrap();

        let fwd_start = market_store.reference_date();
        let fwd_end = market_store.reference_date() + Period::new(1, TimeUnit::Years);
        let rate = term_structure
            .forward_rate(
                fwd_start,
                fwd_end,
                Compounding::Simple,
                Frequency::Annual,
                DayCounter::Actual360,
            )
            .unwrap();

        let _ = apply_curve_transformations(&mut market_store, transformations).unwrap();

        let index = market_store
            .index_store()
            .get_index_by_name("ICP".to_string())
            .unwrap();
        let term_structure = index.read_index().unwrap().term_structure().unwrap();
        let second_rate = term_structure
            .forward_rate(
                fwd_start,
                fwd_end,
                Compounding::Simple,
                Frequency::Annual,
                DayCounter::Actual360,
            )
            .unwrap();

        println!("Rate: {:?}", rate);
        println!("Second Rate: {:?}", second_rate);

        let first_curve_map = market_store.index_store().get_index_map().unwrap();
        let second_curve_map = market_store.index_store().get_index_map().unwrap();

        for (k, v) in first_curve_map.iter() {
            let second_v = second_curve_map.get(k).unwrap();
            assert_eq!(v, second_v);
        }

        assert_eq!(first_curve_map.len(), second_curve_map.len());
        assert_ne!(rate, second_rate);

        Ok(())
    }

    #[test]
    fn test_apply_new_curve_and_spread() -> Result<()> {
        let date = Date::new(2024, 3, 21);
        let mut market_store = create_store(date)?;

        let index = market_store
            .index_store()
            .get_index_by_name("ICP".to_string())
            .unwrap();

        let term_structure = index.read_index().unwrap().term_structure().unwrap();
        let fwd_start = market_store.reference_date() + Period::new(1, TimeUnit::Years);
        let fwd_end = market_store.reference_date() + Period::new(2, TimeUnit::Years);

        let rate_1 = term_structure
            .forward_rate(
                fwd_start,
                fwd_end,
                Compounding::Simple,
                Frequency::Annual,
                DayCounter::Actual360,
            )
            .unwrap();
        assert!(
            (rate_1
                - (((1.0 + 0.02 * 730.0 / 360.0) / (1.0 + 0.02 * 365.0 / 360.0) - 1.0) * 360.0
                    / 365.0))
                .abs()
                < 0.000001
        );
        println!("Rate 1: {:?}", rate_1);

        let mut spread_term = Vec::new();
        spread_term.push(TenorBasedValues {
            tenor: Period::new(0, TimeUnit::Years),
            value: 0.001 as f64,
        });
        spread_term.push(TenorBasedValues {
            tenor: Period::new(1, TimeUnit::Years),
            value: 0.01 as f64,
        });
        spread_term.push(TenorBasedValues {
            tenor: Period::new(2, TimeUnit::Years),
            value: 0.02 as f64,
        });
        spread_term.push(TenorBasedValues {
            tenor: Period::new(3, TimeUnit::Years),
            value: 0.03 as f64,
        });
        spread_term.push(TenorBasedValues {
            tenor: Period::new(4, TimeUnit::Years),
            value: 0.04 as f64,
        });
        spread_term.push(TenorBasedValues {
            tenor: Period::new(5, TimeUnit::Years),
            value: 0.05 as f64,
        });

        let (tenors, spread_values) = spread_term
            .iter()
            .map(|v| (v.tenor.clone(), v.value))
            .unzip();

        let spread_term_structure = TenorSpreadRateTermStructure::new(
            market_store.reference_date(),
            tenors,
            spread_values,
            RateDefinition::default(),
            Interpolator::Linear,
            true,
        )?;

        let rate_2 = spread_term_structure
            .forward_rate(
                fwd_start,
                fwd_end,
                Compounding::Simple,
                Frequency::Annual,
                DayCounter::Actual360,
            )
            .unwrap();

        assert!((rate_2 - 0.01).abs() < 0.000001);
        println!("Rate 2: {:?}", rate_2);

        let transformations = vec![CurveTransformations {
            apply_to: "ICP_new".to_string(),
            transformation_type: TransformationType::NewCurveAndSpread,
            shift_value: None,
            rate_definition: Some(RateDefinition::default()),
            shift_term_structure: None,
            base_term_structure: Some("ICP".to_string()),
            spread_term_structure: Some(spread_term),
        }];

        let _ = apply_curve_transformations(&mut market_store, transformations).unwrap();
        let index = market_store
            .index_store()
            .get_index_by_name("ICP_new".to_string())
            .unwrap();

        let term_structure = index.read_index().unwrap().term_structure().unwrap();
        let fwd_start = market_store.reference_date() + Period::new(1, TimeUnit::Years);
        let fwd_end = market_store.reference_date() + Period::new(2, TimeUnit::Years);
        let rate_3 = term_structure
            .forward_rate(
                fwd_start,
                fwd_end,
                Compounding::Simple,
                Frequency::Annual,
                DayCounter::Actual360,
            )
            .unwrap();

        println!("Rate 3: {:?}", rate_3);
        assert!(
            (rate_3
                - ((1.0 + rate_1 * 365.0 / 360.0) * (1.0 + rate_2 * 365.0 / 360.0) - 1.0) * 360.0
                    / 365.0)
                < 0.000001
        );

        Ok(())
    }

    #[test]
    fn test_apply_implict_base_and_spread() -> Result<()> {
        let date = Date::new(2025, 3, 21);
        let mut market_store = create_store(date)?;

        let index = market_store
            .index_store()
            .get_index_by_name("zero_index".to_string())
            .unwrap();

        let term_structure = index.read_index().unwrap().term_structure().unwrap();
        let fwd_start = market_store.reference_date();
        let fwd_end = market_store.reference_date() + Period::new(1, TimeUnit::Years);
        let rate_1 = term_structure
            .forward_rate(
                fwd_start,
                fwd_end,
                Compounding::Simple,
                Frequency::Annual,
                DayCounter::Actual360,
            )
            .unwrap();

        assert!((rate_1 - 0.03).abs() < 0.0000001);

        let fwd_start = market_store.reference_date() + Period::new(1, TimeUnit::Years);
        let fwd_end = market_store.reference_date() + Period::new(2, TimeUnit::Years);
        let rate_2 = term_structure
            .forward_rate(
                fwd_start,
                fwd_end,
                Compounding::Simple,
                Frequency::Annual,
                DayCounter::Actual360,
            )
            .unwrap();

        assert!((rate_2 - 0.04852405984634041).abs() < 0.0000001);

        let transformations = vec![CurveTransformations {
            apply_to: "zero_index".to_string(),
            transformation_type: TransformationType::ImplicitBaseAndSpread,
            shift_value: None,
            rate_definition: Some(RateDefinition::default()),
            shift_term_structure: None,
            base_term_structure: Some("zero_index_base".to_string()),
            spread_term_structure: None,
        }];

        let _ = apply_curve_transformations(&mut market_store, transformations).unwrap();

        let index = market_store
            .index_store()
            .get_index_by_name("zero_index".to_string())
            .unwrap();

        let term_structure = index.read_index().unwrap().term_structure().unwrap();
        let fwd_start = market_store.reference_date();
        let fwd_end = market_store.reference_date() + Period::new(1, TimeUnit::Years);
        let rate_1 = term_structure
            .forward_rate(
                fwd_start,
                fwd_end,
                Compounding::Simple,
                Frequency::Annual,
                DayCounter::Actual360,
            )
            .unwrap();

        assert!((rate_1 - 0.03).abs() < 0.0000001);

        let fwd_start = market_store.reference_date() + Period::new(1, TimeUnit::Years);
        let fwd_end = market_store.reference_date() + Period::new(2, TimeUnit::Years);
        let rate_2 = term_structure
            .forward_rate(
                fwd_start,
                fwd_end,
                Compounding::Simple,
                Frequency::Annual,
                DayCounter::Actual360,
            )
            .unwrap();

        println!("Rate 2: {:?}", rate_2);
        assert!((rate_2 - 0.04939585702363403).abs() < 0.0000001);

        Ok(())
    }

    #[test]
    fn test_apply_parallel_shift() -> Result<()> {
        let date = Date::new(2024, 3, 21);
        let mut market_store = create_store(date)?;

        let fwd_start = market_store.reference_date() + Period::new(1, TimeUnit::Years);
        let fwd_end = market_store.reference_date() + Period::new(2, TimeUnit::Years);

        let index = market_store
            .index_store()
            .get_index_by_name("ICP".to_string())
            .unwrap();
        let term_structure = index.read_index().unwrap().term_structure().unwrap();
        let fwd_rate_1: f64 = term_structure
            .forward_rate(
                fwd_start,
                fwd_end,
                Compounding::Simple,
                Frequency::Annual,
                DayCounter::Actual360,
            )
            .unwrap();

        println!("fwd Rate 1: {:?}", fwd_rate_1);

        let flat_rate_index = FlatForwardTermStructure::new(date, 0.01, RateDefinition::default());

        let fwd_rate_2 = flat_rate_index
            .forward_rate(
                fwd_start,
                fwd_end,
                Compounding::Simple,
                Frequency::Annual,
                DayCounter::Actual360,
            )
            .unwrap();
        println!("fwd Rate 2: {:?}", fwd_rate_2);

        let transformations = vec![CurveTransformations {
            apply_to: "ICP".to_string(),
            transformation_type: TransformationType::ParallelShift,
            shift_value: Some(0.01),
            rate_definition: Some(RateDefinition::default()),
            shift_term_structure: None,
            base_term_structure: None,
            spread_term_structure: None,
        }];

        let _ = apply_curve_transformations(&mut market_store, transformations).unwrap();
        let index = market_store
            .index_store()
            .get_index_by_name("ICP".to_string())
            .unwrap();

        let term_structure = index.read_index().unwrap().term_structure().unwrap();
        let fwd_rate_3 = term_structure
            .forward_rate(
                fwd_start,
                fwd_end,
                Compounding::Simple,
                Frequency::Annual,
                DayCounter::Actual360,
            )
            .unwrap();
        println!("fwd Rate 3: {:?}", fwd_rate_3);
        let yf = (fwd_end - fwd_start) as f64 / 360.0;
        let rate_tmp = ((1.0 + fwd_rate_1 * yf) * (1.0 + fwd_rate_2 * yf) - 1.0) / yf;
        assert!((fwd_rate_3 - rate_tmp).abs() < 0.0000001);
        Ok(())
    }

    #[test]
    fn test_apply_two_transformations() -> Result<()> {
        let date = Date::new(2024, 3, 21);
        let mut market_store = create_store(date)?;

        let fwd_start = market_store.reference_date() + Period::new(1, TimeUnit::Years);
        let fwd_end = market_store.reference_date() + Period::new(2, TimeUnit::Years);

        let index = market_store
            .index_store()
            .get_index_by_name("ICP".to_string())
            .unwrap();
        let term_structure = index.read_index().unwrap().term_structure().unwrap();
        let fwd_rate_1: f64 = term_structure
            .forward_rate(
                fwd_start,
                fwd_end,
                Compounding::Simple,
                Frequency::Annual,
                DayCounter::Actual360,
            )
            .unwrap();

        print!("fwd Rate 1: {:?}", fwd_rate_1);

        let flat_rate_index = FlatForwardTermStructure::new(date, 0.01, RateDefinition::default());

        let fwd_rate_2 = flat_rate_index
            .forward_rate(
                fwd_start,
                fwd_end,
                Compounding::Simple,
                Frequency::Annual,
                DayCounter::Actual360,
            )
            .unwrap();
        println!("fwd Rate 2: {:?}", fwd_rate_2);

        let transformations = vec![
            CurveTransformations {
                apply_to: "ICP".to_string(),
                transformation_type: TransformationType::ParallelShift,
                shift_value: Some(0.01),
                rate_definition: Some(RateDefinition::default()),
                shift_term_structure: None,
                base_term_structure: None,
                spread_term_structure: None,
            },
            CurveTransformations {
                apply_to: "All".to_string(),
                transformation_type: TransformationType::ParallelShift,
                shift_value: Some(0.01),
                rate_definition: Some(RateDefinition::default()),
                shift_term_structure: None,
                base_term_structure: None,
                spread_term_structure: None,
            },
        ];

        let _ = apply_curve_transformations(&mut market_store, transformations).unwrap();
        let index = market_store
            .index_store()
            .get_index_by_name("ICP".to_string())
            .unwrap();

        let term_structure = index.read_index().unwrap().term_structure().unwrap();
        let fwd_rate_3 = term_structure
            .forward_rate(
                fwd_start,
                fwd_end,
                Compounding::Simple,
                Frequency::Annual,
                DayCounter::Actual360,
            )
            .unwrap();

        println!("fwd Rate 3: {:?}", fwd_rate_3);

        let yf = (fwd_end - fwd_start) as f64 / 360.0;
        let rate_tmp =
            ((1.0 + fwd_rate_1 * yf) * (1.0 + fwd_rate_2 * yf) * (1.0 + fwd_rate_2 * yf) - 1.0)
                / yf;
        assert!((fwd_rate_3 - rate_tmp).abs() < 0.0000001);

        Ok(())
    }

    #[test]
    fn test_apply_new_curve_and_spred_and_then_parallel_shift() -> Result<()> {
        let date = Date::new(2021, 3, 21);
        let mut market_store = create_store(date)?;

        let index = market_store
            .index_store()
            .get_index_by_name("ICP".to_string())
            .unwrap();

        let term_structure = index.read_index().unwrap().term_structure().unwrap();
        let fwd_start = market_store.reference_date() + Period::new(1, TimeUnit::Years);
        let fwd_end = market_store.reference_date() + Period::new(2, TimeUnit::Years);
        let rate_1 = term_structure
            .forward_rate(
                fwd_start,
                fwd_end,
                Compounding::Simple,
                Frequency::Annual,
                DayCounter::Actual360,
            )
            .unwrap();

        assert!(
            (rate_1
                - (((1.0 + 0.02 * 730.0 / 360.0) / (1.0 + 0.02 * 365.0 / 360.0) - 1.0) * 360.0
                    / 365.0))
                .abs()
                < 0.000001
        );
        println!("Rate 1: {:?}", rate_1);

        let mut spread_term = Vec::new();
        spread_term.push(TenorBasedValues {
            tenor: Period::new(0, TimeUnit::Years),
            value: 0.001 as f64,
        });
        spread_term.push(TenorBasedValues {
            tenor: Period::new(1, TimeUnit::Years),
            value: 0.01 as f64,
        });
        spread_term.push(TenorBasedValues {
            tenor: Period::new(2, TimeUnit::Years),
            value: 0.02 as f64,
        });
        spread_term.push(TenorBasedValues {
            tenor: Period::new(3, TimeUnit::Years),
            value: 0.03 as f64,
        });
        spread_term.push(TenorBasedValues {
            tenor: Period::new(4, TimeUnit::Years),
            value: 0.04 as f64,
        });
        spread_term.push(TenorBasedValues {
            tenor: Period::new(5, TimeUnit::Years),
            value: 0.05 as f64,
        });

        let transformations = vec![
            CurveTransformations {
                apply_to: "ICP_new".to_string(),
                transformation_type: TransformationType::NewCurveAndSpread,
                shift_value: None,
                rate_definition: Some(RateDefinition::default()),
                shift_term_structure: None,
                base_term_structure: Some("ICP".to_string()),
                spread_term_structure: Some(spread_term),
            },
            CurveTransformations {
                apply_to: "All".to_string(),
                transformation_type: TransformationType::ParallelShift,
                shift_value: Some(0.02),
                rate_definition: Some(RateDefinition::default()),
                shift_term_structure: None,
                base_term_structure: None,
                spread_term_structure: None,
            },
        ];

        let _ = apply_curve_transformations(&mut market_store, transformations).unwrap();
        let index = market_store
            .index_store()
            .get_index_by_name("ICP_new".to_string())
            .unwrap();

        let term_structure = index.read_index().unwrap().term_structure().unwrap();
        let fwd_start = market_store.reference_date() + Period::new(1, TimeUnit::Years);
        let fwd_end = market_store.reference_date() + Period::new(2, TimeUnit::Years);
        let rate_2 = term_structure
            .forward_rate(
                fwd_start,
                fwd_end,
                Compounding::Simple,
                Frequency::Annual,
                DayCounter::Actual360,
            )
            .unwrap();

        println!("Rate 2: {:?}", rate_2);
        let yf_aux = (fwd_end - fwd_start) as f64 / 360.0;
        let flat_rate =
            ((1.0 + 0.02 * 730.0 / 360.0) / (1.0 + 0.02 * 365.0 / 360.0) - 1.0) * 360.0 / 365.0;
        let rate_tmp = ((1.0_f64 + 0.01_f64 * yf_aux)
            * (1.0_f64 + rate_1 * yf_aux)
            * (1.0_f64 + flat_rate * yf_aux)
            - 1.0)
            / yf_aux;
        println!("Rate tmp: {:?}", rate_tmp);

        assert!((rate_tmp - rate_2).abs() < 0.000001);

        Ok(())
    }

    #[test]
    fn test_tenor_based_shift() -> Result<()> {
        let date = Date::new(2024, 3, 21);
        let mut market_store = create_store(date)?;

        let fwd_start = market_store.reference_date();
        let fwd_end = market_store.reference_date() + Period::new(1, TimeUnit::Years);

        let original_rate = market_store
            .index_store()
            .get_index_by_name("ICP".to_string())?
            .read_index()?
            .term_structure()?
            .forward_rate(
                fwd_start,
                fwd_end,
                Compounding::Simple,
                Frequency::Annual,
                DayCounter::Actual360,
            )?;

        let shift = 0.005_f64;
        let transformations = vec![CurveTransformations {
            apply_to: "ICP".to_string(),
            transformation_type: TransformationType::TenorBasedShift,
            shift_value: None,
            rate_definition: Some(RateDefinition::default()),
            shift_term_structure: Some(vec![
                TenorBasedValues {
                    tenor: Period::new(0, TimeUnit::Years),
                    value: shift,
                },
                TenorBasedValues {
                    tenor: Period::new(5, TimeUnit::Years),
                    value: shift,
                },
            ]),
            base_term_structure: None,
            spread_term_structure: None,
        }];

        let _ = apply_curve_transformations(&mut market_store, transformations)?;
        let shifted_rate = market_store
            .index_store()
            .get_index_by_name("ICP".to_string())?
            .read_index()?
            .term_structure()?
            .forward_rate(
                fwd_start,
                fwd_end,
                Compounding::Simple,
                Frequency::Annual,
                DayCounter::Actual360,
            )?;

        // shifted rate must be strictly greater than original
        assert!(
            shifted_rate > original_rate,
            "shifted={shifted_rate} original={original_rate}"
        );
        // overnight_index was NOT in apply_to, so its rate must equal the original 3% flat
        let overnight_rate = market_store
            .index_store()
            .get_index_by_name("overnight_index".to_string())?
            .read_index()?
            .term_structure()?
            .forward_rate(
                fwd_start,
                fwd_end,
                Compounding::Simple,
                Frequency::Annual,
                DayCounter::Actual360,
            )?;
        // overnight_index has a flat 3% curve — unchanged by the ICP-only shift
        assert!(
            (overnight_rate - 0.03).abs() < 1e-9,
            "overnight_rate={overnight_rate}"
        );
        Ok(())
    }

    #[test]
    fn test_base_and_spread() -> Result<()> {
        let date = Date::new(2024, 3, 21);
        let mut market_store = create_store(date)?;

        let fwd_start = market_store.reference_date();
        let fwd_end = market_store.reference_date() + Period::new(1, TimeUnit::Years);

        // ICP (flat 2%) will be replaced by: base=discount_index (flat 5%) + spread of 1%
        let spread = 0.01_f64;
        let transformations = vec![CurveTransformations {
            apply_to: "ICP".to_string(),
            transformation_type: TransformationType::BaseAndSpread,
            shift_value: None,
            rate_definition: Some(RateDefinition::default()),
            shift_term_structure: None,
            base_term_structure: Some("discount_index".to_string()),
            spread_term_structure: Some(vec![
                TenorBasedValues {
                    tenor: Period::new(0, TimeUnit::Years),
                    value: spread,
                },
                TenorBasedValues {
                    tenor: Period::new(5, TimeUnit::Years),
                    value: spread,
                },
            ]),
        }];

        let _ = apply_curve_transformations(&mut market_store, transformations)?;
        let new_rate = market_store
            .index_store()
            .get_index_by_name("ICP".to_string())?
            .read_index()?
            .term_structure()?
            .forward_rate(
                fwd_start,
                fwd_end,
                Compounding::Simple,
                Frequency::Annual,
                DayCounter::Actual360,
            )?;

        // result must be strictly greater than the original 2% flat
        assert!(new_rate > 0.02, "new_rate={new_rate}");
        Ok(())
    }

    /// NOTE: apply_curve_transformations uses market_store.clone() which shallow-clones
    /// the Arc<RwLock<...>> indices. link_term_structure mutates through the shared Arc,
    /// so the original store IS affected. This test documents the current behavior.
    /// If isolation is required, IndexStore::clone must perform a deep clone of indices.
    #[test]
    fn test_original_store_is_mutated_known_limitation() -> Result<()> {
        let date = Date::new(2024, 3, 21);
        let mut market_store = create_store(date)?;

        let fwd_start = market_store.reference_date();
        let fwd_end = market_store.reference_date() + Period::new(1, TimeUnit::Years);
        let rate_before = market_store
            .index_store()
            .get_index_by_name("ICP".to_string())?
            .read_index()?
            .term_structure()?
            .forward_rate(
                fwd_start,
                fwd_end,
                Compounding::Simple,
                Frequency::Annual,
                DayCounter::Actual360,
            )?;

        let transformations = vec![CurveTransformations {
            apply_to: "All".to_string(),
            transformation_type: TransformationType::ParallelShift,
            shift_value: Some(0.05),
            rate_definition: Some(RateDefinition::default()),
            shift_term_structure: None,
            base_term_structure: None,
            spread_term_structure: None,
        }];
        let _ = apply_curve_transformations(&mut market_store, transformations)?;

        let rate_after = market_store
            .index_store()
            .get_index_by_name("ICP".to_string())?
            .read_index()?
            .term_structure()?
            .forward_rate(
                fwd_start,
                fwd_end,
                Compounding::Simple,
                Frequency::Annual,
                DayCounter::Actual360,
            )?;

        // Documents the known limitation: original store IS mutated due to shallow Arc clone.
        assert_ne!(
            rate_before, rate_after,
            "known limitation: original store is mutated"
        );
        Ok(())
    }

    // --- error path tests ---

    #[test]
    fn test_error_unknown_curve() {
        let date = Date::new(2024, 3, 21);
        let mut market_store = create_store(date).unwrap();
        let result = apply_curve_transformations(
            &mut market_store,
            vec![CurveTransformations {
                apply_to: "NONEXISTENT".to_string(),
                transformation_type: TransformationType::ParallelShift,
                shift_value: Some(0.01),
                rate_definition: Some(RateDefinition::default()),
                shift_term_structure: None,
                base_term_structure: None,
                spread_term_structure: None,
            }],
        );
        assert!(result.is_err());
    }

    #[test]
    fn test_error_parallel_shift_missing_shift_value() {
        let date = Date::new(2024, 3, 21);
        let mut market_store = create_store(date).unwrap();
        let result = apply_curve_transformations(
            &mut market_store,
            vec![CurveTransformations {
                apply_to: "ICP".to_string(),
                transformation_type: TransformationType::ParallelShift,
                shift_value: None,
                rate_definition: Some(RateDefinition::default()),
                shift_term_structure: None,
                base_term_structure: None,
                spread_term_structure: None,
            }],
        );
        assert!(result.is_err());
    }

    #[test]
    fn test_error_tenor_based_shift_missing_term_structure() {
        let date = Date::new(2024, 3, 21);
        let mut market_store = create_store(date).unwrap();
        let result = apply_curve_transformations(
            &mut market_store,
            vec![CurveTransformations {
                apply_to: "ICP".to_string(),
                transformation_type: TransformationType::TenorBasedShift,
                shift_value: None,
                rate_definition: Some(RateDefinition::default()),
                shift_term_structure: None,
                base_term_structure: None,
                spread_term_structure: None,
            }],
        );
        assert!(result.is_err());
    }

    #[test]
    fn test_error_base_and_spread_apply_to_all() {
        let date = Date::new(2024, 3, 21);
        let mut market_store = create_store(date).unwrap();
        let result = apply_curve_transformations(
            &mut market_store,
            vec![CurveTransformations {
                apply_to: "All".to_string(),
                transformation_type: TransformationType::BaseAndSpread,
                shift_value: None,
                rate_definition: Some(RateDefinition::default()),
                shift_term_structure: None,
                base_term_structure: Some("discount_index".to_string()),
                spread_term_structure: Some(vec![TenorBasedValues {
                    tenor: Period::new(1, TimeUnit::Years),
                    value: 0.01,
                }]),
            }],
        );
        assert!(result.is_err());
    }

    #[test]
    fn test_error_implicit_base_and_spread_apply_to_all() {
        let date = Date::new(2024, 3, 21);
        let mut market_store = create_store(date).unwrap();
        let result = apply_curve_transformations(
            &mut market_store,
            vec![CurveTransformations {
                apply_to: "All".to_string(),
                transformation_type: TransformationType::ImplicitBaseAndSpread,
                shift_value: None,
                rate_definition: Some(RateDefinition::default()),
                shift_term_structure: None,
                base_term_structure: Some("zero_index_base".to_string()),
                spread_term_structure: None,
            }],
        );
        assert!(result.is_err());
    }

    #[test]
    fn test_error_new_curve_and_spread_apply_to_all() {
        let date = Date::new(2024, 3, 21);
        let mut market_store = create_store(date).unwrap();
        let result = apply_curve_transformations(
            &mut market_store,
            vec![CurveTransformations {
                apply_to: "All".to_string(),
                transformation_type: TransformationType::NewCurveAndSpread,
                shift_value: None,
                rate_definition: Some(RateDefinition::default()),
                shift_term_structure: None,
                base_term_structure: Some("ICP".to_string()),
                spread_term_structure: Some(vec![TenorBasedValues {
                    tenor: Period::new(1, TimeUnit::Years),
                    value: 0.01,
                }]),
            }],
        );
        assert!(result.is_err());
    }

    #[test]
    fn test_error_missing_base_term_structure() {
        let date = Date::new(2024, 3, 21);
        let mut market_store = create_store(date).unwrap();
        let result = apply_curve_transformations(
            &mut market_store,
            vec![CurveTransformations {
                apply_to: "ICP".to_string(),
                transformation_type: TransformationType::BaseAndSpread,
                shift_value: None,
                rate_definition: Some(RateDefinition::default()),
                shift_term_structure: None,
                base_term_structure: None,
                spread_term_structure: Some(vec![TenorBasedValues {
                    tenor: Period::new(1, TimeUnit::Years),
                    value: 0.01,
                }]),
            }],
        );
        assert!(result.is_err());
    }

    #[test]
    fn test_error_unknown_base_curve() {
        let date = Date::new(2024, 3, 21);
        let mut market_store = create_store(date).unwrap();
        let result = apply_curve_transformations(
            &mut market_store,
            vec![CurveTransformations {
                apply_to: "ICP".to_string(),
                transformation_type: TransformationType::BaseAndSpread,
                shift_value: None,
                rate_definition: Some(RateDefinition::default()),
                shift_term_structure: None,
                base_term_structure: Some("NONEXISTENT_BASE".to_string()),
                spread_term_structure: Some(vec![TenorBasedValues {
                    tenor: Period::new(1, TimeUnit::Years),
                    value: 0.01,
                }]),
            }],
        );
        assert!(result.is_err());
    }

    #[test]
    fn test_serialize() -> Result<()> {
        let string = r#"{
            "transformation_type": "NewCurveAndSpread",
            "apply_to": "CF_CLF_PASIVO_tesoreria",
            "base_term_structure": "CLF_COLLUSD",
            "rate_definition": {
              "day_counter": "Actual360",
              "compounding": "Compounded",
              "frequency": "Semiannual"
            },
            "spread_term_structure": [
              { "tenor": "1D" , "value": 0.001 },
              { "tenor": "7D" , "value": 0.0019},
              { "tenor": "15D", "value": 0.002 },
              { "tenor": "30D", "value": 0.002 }
            ]
        }"#;

        let transformations: std::result::Result<CurveTransformations, serde_json::Error> =
            serde_json::from_str(string);
        assert!(transformations.is_ok());
        Ok(())
    }

    #[test]
    fn test_serialize_2() -> Result<()> {
        let string = r#"{
            "transformation_type": "NewCurveAndSpread",
            "apply_to": "CF_CLF_PASIVO_tesoreria",
            "base_term_structure": "CLF_COLLUSD",
            "rate_definition": {
              "day_counter": "Actual360",
              "compounding": "Compounded",
              "frequency": "Semiannual"
            },
            "spread_term_structure": [
                ["1D", 0.001],
                ["7D", 0.002]
            ]
        }"#;

        let transformations: std::result::Result<CurveTransformations, serde_json::Error> =
            serde_json::from_str(string);
        assert!(transformations.is_ok());
        transformations
            .unwrap()
            .spread_term_structure
            .unwrap()
            .iter()
            .for_each(|v| println!("{:?}", v));

        Ok(())
    }

    #[test]
    fn test_serialize_3() -> Result<()> {
        let string = r#"[
            {
              "transformation_type": "TenorBasedShift",
              "apply_to": "ICP",
              "rate_definition": {
                "day_counter": "Actual360",
                "compounding": "Simple",
                "frequency": "Annual"
              },
              "shift_term_structure": [
                ["1D", 0.001],
                ["7D", 0.002]
              ]
            },
            {
              "transformation_type": "TenorBasedShift",
              "apply_to": "SOFR",
              "rate_definition": {
                "day_counter": "Actual360",
                "compounding": "Simple",
                "frequency": "Annual"
              },
              "shift_term_structure": [
                ["1D", 0.001],
                ["7D", 0.002]
              ]
            },
            {
              "transformation_type": "TenorBasedShift",
              "apply_to": "ICP_REAL",
              "rate_definition": {
                "day_counter": "Actual360",
                "compounding": "Simple",
                "frequency": "Annual"
              },
              "shift_term_structure": [
                ["1D", 0.001],
                ["7D", 0.002]
              ]
            },
            {
              "transformation_type": "TenorBasedShift",
              "apply_to": "USD_COLLCLP",
              "rate_definition": {
                "day_counter": "Actual360",
                "compounding": "Simple",
                "frequency": "Annual"
              },
              "shift_term_structure": [
                ["1D", 0.001],
                ["7D", 0.002]
              ]
            },
            {
              "transformation_type": "TenorBasedShift",
              "apply_to": "CLP_COLLUSD",
              "rate_definition": {
                "day_counter": "Actual360",
                "compounding": "Simple",
                "frequency": "Annual"
              },
              "shift_term_structure": [
                ["1D", 0.001],
                ["7D", 0.002]
              ]
            },
            {
              "transformation_type": "TenorBasedShift",
              "apply_to": "CLF_COLLUSD",
              "rate_definition": {
                "day_counter": "Actual360",
                "compounding": "Simple",
                "frequency": "Annual"
              },
              "shift_term_structure": [
                ["1D", 0.001],
                ["7D", 0.002]
              ]
            },
            {
              "transformation_type": "TenorBasedShift",
              "apply_to": "CF_CLP_ACTIVO",
              "rate_definition": {
                "day_counter": "Actual360",
                "compounding": "Simple",
                "frequency": "Annual"
              },
              "shift_term_structure": [
                ["1D", 0.001],
                ["7D", 0.002]
              ]
            },
            {
              "transformation_type": "ImplicitBaseAndSpread",
              "apply_to": "CF_CLP_ACTIVO",
              "base_term_structure": "ICP",
              "rate_definition": {
                "day_counter": "Actual360",
                "compounding": "Compounded",
                "frequency": "Semiannual"
              }
            }
        ]"#;

        let transformations: std::result::Result<Vec<CurveTransformations>, serde_json::Error> =
            serde_json::from_str(string);
        assert!(transformations.is_ok());
        Ok(())
    }
}

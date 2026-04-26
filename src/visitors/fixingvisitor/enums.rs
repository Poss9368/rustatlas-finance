/// Controls how a resolved fixing rate or FX rate is rounded before being applied to a cashflow.
///
/// Used by [`FixingVisitor`](super::fixingvisitor::FixingVisitor) and
/// [`FixingFxVisitor`](super::fixingfxvisitor::FixingFxVisitor).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RoundingMethod {
    /// No rounding — the raw value from the model is used as-is.
    None,
    /// Round half away from zero to the configured number of decimal places.
    Round,
    /// Truncate toward zero to the configured number of decimal places.
    Truncate,
}
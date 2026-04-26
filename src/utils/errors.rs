use chrono::ParseError;
use thiserror::Error;

/// Unified error type for all fallible operations in RustAtlas.
///
/// All public functions return `Result<T>` (see below) so that errors
/// propagate via `?` without any panics in library code.
#[derive(Debug, Error)]
pub enum AtlasError {
    /// A requested resource (index, curve, cashflow, etc.) was not found.
    #[error("Not found error: {0}")]
    NotFoundErr(String),
    /// Failed to parse a date string.
    #[error("Date parsing error: {0}")]
    DateParsingErr(#[from] ParseError),
    /// Failed to parse a period / tenor string.
    #[error("Period parsing error: {0}")]
    PeriodParsingErr(String),
    /// Invalid arithmetic operation on periods (e.g. adding Days to Years).
    #[error("Period operation error: {0}")]
    PeriodOperationErr(String),
    /// Error produced by `MakeSchedule::build`.
    #[error("MakeSchedule error: {0}")]
    MakeScheduleErr(String),
    /// Error during pricing or analytics evaluation.
    #[error("Evaluation error: {0}")]
    EvaluationErr(String),
    /// Serialization failure.
    #[error("Serialization error: {0}")]
    SerializationErr(String),
    /// Deserialization failure.
    #[error("Deserialization error: {0}")]
    DeserializationErr(String),
    /// A required value has not been set on a builder or cashflow.
    #[error("Value not set error: {0}")]
    ValueNotSetErr(String),
    /// A required field is missing (e.g. missing `rate_definition` in a transformation).
    #[error("Missing required field: {0}")]
    MissingRequiredField(String),
    /// A value is outside its valid domain.
    #[error("Invalid value: {0}")]
    InvalidValueErr(String),
    /// Feature or code path not yet implemented.
    #[error("{0}")]
    NotImplementedErr(String),
    /// Invalid configuration supplied to a builder or engine.
    #[error("Invalid configuration error: {0}")]
    InvalidConfigurationErr(String),
    /// Out-of-bounds or invalid index access.
    #[error("Indexing error: {0}")]
    IndexingErr(String),
    /// Error during curve bootstrapping.
    #[error("Bootstrapping error: {0}")]
    BootstrappingErr(String),
    /// Error propagated from a numerical solver.
    #[error("Solver Error: {0}")]
    SolverError(#[from] crate::math::solver::traits::SolverError),
    /// Error during interpolation (e.g. out-of-range query).
    #[error("Interpolation error: {0}")]
    InterpolationErr(String),
    /// A `Mutex` or `RwLock` was poisoned.
    #[error("Poisoned Cache error: {0}")]
    PoisonedCacheErr(String),
    /// A generic AD tape error.
    #[error("Tape error: {0}")]
    TapeError(String),
    /// A generic AD real number error.
    #[error("AD Real error: {0}")]
    ADRealError(String),
    /// Attempted to access a node that is not recorded on the tape.
    #[error("Node not indexed in tape")]
    NodeNotIndexedInTapeErr,
}

/// Convenience alias: all fallible functions return `Result<T, AtlasError>`.
pub type Result<T> = std::result::Result<T, AtlasError>;

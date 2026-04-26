pub mod compositetermstructure;
pub mod flatspreadtermstructure;
pub mod discounttermstructure;
pub mod flatforwardtermstructure;
pub mod nelsonsiegeltermstructure;
pub mod svenssontermstructure;
pub mod synthetictermstructure;
pub mod tenorspreaddiscounttermstructure;
pub mod tenorspreadratetermstructure;
pub mod tenorspreadratiotermstructure;
pub mod traits;
pub mod vasicektermstructure;
pub mod zeroratetermstructure;
pub mod fitting;

// Deprecated module aliases — use the new names above.
#[deprecated(
    since = "1.1.0",
    note = "Module renamed to `tenorspreadratetermstructure`. Use `TenorSpreadRateTermStructure`."
)]
#[allow(deprecated)]
pub use tenorspreadratetermstructure as tenorbasedzeroratetermstructure;

#[deprecated(
    since = "1.1.0",
    note = "Module renamed to `tenorspreadratiotermstructure`. Use `TenorSpreadRatioTermStructure`."
)]
#[allow(deprecated)]
pub use tenorspreadratiotermstructure as tenorbasedspreadtermstructure;

#[deprecated(
    since = "1.1.0",
    note = "Module renamed to `tenorspreaddiscounttermstructure`. Use `TenorSpreadDiscountTermStructure`."
)]
#[allow(deprecated)]
pub use tenorspreaddiscounttermstructure as tenorbaseddiscounttermstructure;

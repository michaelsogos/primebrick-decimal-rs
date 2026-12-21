//! Errors raised by `primebrick-decimal`.
//!
//! Mirror of the TS `DecimalError` — the same machine-readable codes, the
//! same message contract. Rust has no exceptions: parsing surfaces failure
//! as `Result<Decimal, DecimalError>` (`try_parse`, `try_from_number`), while
//! the coercion/operator API mirrors the TS throw with a documented panic
//! carrying this exact code (ecosystem precedent: bigdecimal panics on
//! division by zero too).

use std::fmt;

/// The machine-readable error codes of the reference implementation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecimalCode {
    InvalidInput,
    NonFinite,
    DivisionByZero,
    InvalidScale,
    InvalidRounding,
}

impl DecimalCode {
    /// The exact wire-stable spelling of the TS code.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InvalidInput => "INVALID_INPUT",
            Self::NonFinite => "NON_FINITE",
            Self::DivisionByZero => "DIVISION_BY_ZERO",
            Self::InvalidScale => "INVALID_SCALE",
            Self::InvalidRounding => "INVALID_ROUNDING",
        }
    }
}

/// Typed decimal error — `code` is stable across all language lanes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecimalError {
    pub code: DecimalCode,
    pub message: String,
}

impl DecimalError {
    pub fn new(code: DecimalCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for DecimalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code.as_str(), self.message)
    }
}

impl std::error::Error for DecimalError {}

/// Mirror of the TS throw inside the infallible coercion/operator surface:
/// a documented panic whose message carries the exact error code, so
/// `#[should_panic(expected = "DIVISION_BY_ZERO")]` style assertions read
/// exactly like the reference tests.
pub(crate) fn throw(err: DecimalError) -> ! {
    panic!("{err}")
}

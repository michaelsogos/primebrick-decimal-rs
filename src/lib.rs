//! exact base-10 decimal arithmetic for the Primebrick fabric — PG numeric parity
//!
//! Mirror of the TypeScript reference `@primebrick/decimal`
//! (`primebrick-decimal`), surface per surface:
//!
//! - representation `value = v × 10^-scale` — unscaled bigint + scale, the
//!   only form that round-trips PostgreSQL `numeric` exactly;
//! - functional API: [`add`], [`sub`], [`mul`], [`div`], [`mod_dec`], [`cmp`]…
//!   every function accepts any [`DecimalInput`] and returns a fresh [`Decimal`];
//! - division follows the PostgreSQL `select_div_scale` rule — 16 significant
//!   digits minimum — so Decimal↔DB computations compare digit-for-digit
//!   (verified live against PostgreSQL 18 by the `pg_parity` harness);
//! - wire form `"12.34d"` for ext-json, plain canonical string for PG params;
//! - `periodic` provenance flag on truncated non-terminating divisions.
//!
//! Error contract: invalid input in the coercion/arithmetic surface panics
//! with the exact machine-readable code (`INVALID_INPUT`, `NON_FINITE`,
//! `DIVISION_BY_ZERO`) — the documented mirror of the reference `throw`.
//! Fallible entry points ([`try_parse`], [`try_from_number`]) return
//! [`DecimalError`] for input-is-data paths.
//!
//! # The TS usage, mirrored (spec D6 — executable doc-test)
//!
//! ```
//! use primebrick_decimal::{add, div, div_semantics, is_periodic, mul, DivisionSemantics};
//!
//! // the exact reference example — math over mixed inputs, one type out
//! let total = mul(add("10.00", "0.50"), 3);
//! assert_eq!(total.to_string(), "31.50");
//!
//! // PostgreSQL parity division — scale 20, periodic provenance flagged
//! let third = div_semantics(1, 3, DivisionSemantics::PostgreSql);
//! assert_eq!(third.to_string(), "0.33333333333333333333");
//! assert!(is_periodic(&third));
//!
//! // the exact default — same NUMBER, trailing zeros may differ from PG
//! assert_eq!(div(10, 4).to_string(), "2.5000000000000000");
//! ```

mod decimal;
mod error;
mod ops;

pub use decimal::{
    Decimal, DecimalInput, dec, from_big_int, from_number, from_pg, from_string, from_wire,
    is_decimal, is_periodic, parse_decimal, pow10, to_pg, to_wire, try_from_number, try_parse,
};
pub use error::{DecimalCode, DecimalError};
pub use ops::{
    DivisionSemantics, NUMERIC_MIN_SIG_DIGITS, ONE, RoundingMode, TEN, ZERO, abs, add, ceil, cmp,
    div, div_opts, div_semantics, eq, floor, max, min, mod_dec, mul, neg, normalize, pg_div_scale,
    rescale, round, signum, strict_eq, sub, trunc,
};

/// The unscaled-magnitude type is part of the public surface — re-exported so
/// consumers never need their own pin of the admission crate.
pub use num_bigint::BigInt;

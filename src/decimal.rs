//! `Decimal` — immutable arbitrary-precision base-10 number.
//!
//! Mirror of the TS reference `primebrick-decimal/src/decimal.ts`:
//! representation `value = v × 10^-scale` (Java `BigDecimal` semantics:
//! unscaled bigint + integer scale). This is the only in-memory form that
//! round-trips PostgreSQL `numeric` exactly and keeps `+`, `-`, `*`, `cmp`
//! as pure ALU bigint operations.
//!
//! `Decimal` is a value object: every operation returns a NEW value (Rust
//! ownership makes immutability structural — there is no freeze to forget).
//! Two Decimals may differ in `scale` while being numerically equal (`1.0`
//! vs `1.00`) — use [`eq`] for value equality and [`strict_eq`] when scale
//! must match.
//!
//! `periodic` is a provenance flag: it is `true` when a producing operation
//! (today: [`div`]) truncated a non-terminating base-10 expansion at the
//! chosen scale. It propagates through arithmetic — a value derived from an
//! approximated input stays flagged.

use std::cell::RefCell;
use std::fmt;

use num_bigint::BigInt;
use num_bigint::Sign;

use crate::error::{DecimalCode, DecimalError, throw};

/// Immutable arbitrary-precision base-10 number — see module docs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decimal {
    /// Unscaled integer: `value = v × 10^-scale`.
    v: BigInt,
    /// Number of base-10 digits after the decimal point — always `>= 0` by construction.
    scale: u32,
    /// Provenance flag: the producing operation truncated a non-terminating expansion.
    periodic: bool,
}

impl Decimal {
    /// Validated constructor — prefer [`dec`], [`from_pg`], [`from_number`], [`from_big_int`].
    pub fn new(v: BigInt, scale: u32) -> Self {
        Self {
            v,
            scale,
            periodic: false,
        }
    }

    /// Constructor carrying the provenance flag — the arithmetic operators' path.
    pub(crate) fn raw(v: BigInt, scale: u32, periodic: bool) -> Self {
        Self { v, scale, periodic }
    }

    /// Unscaled integer: `value = v × 10^-scale`.
    pub fn v(&self) -> &BigInt {
        &self.v
    }

    /// Number of base-10 digits after the decimal point.
    pub fn scale(&self) -> u32 {
        self.scale
    }

    /// `true` when the value was produced by a truncated non-terminating division.
    pub fn periodic(&self) -> bool {
        self.periodic
    }

    /// Canonical plain decimal string, e.g. `-12.3400` (scale preserved) —
    /// the exact mirror of the reference `toString`.
    pub fn to_canonical_string(&self) -> String {
        let neg = self.v.sign() == Sign::Minus;
        let mag = if neg { -&self.v } else { self.v.clone() };
        let raw = mag.to_string();
        let need = self.scale as usize + 1;
        let s = if raw.len() < need {
            format!("{}{}", "0".repeat(need - raw.len()), raw)
        } else {
            raw
        };
        let body = if self.scale == 0 {
            s
        } else {
            let cut = s.len() - self.scale as usize;
            format!("{}.{}", &s[..cut], &s[cut..])
        };
        if neg { format!("-{body}") } else { body }
    }

    /// Wire form for ext-json: `"12.34d"` — a self-describing string so the
    /// value survives naive parsing visibly typed and can be revived by
    /// schema-aware hydration ([`from_wire`]).
    pub fn to_wire_string(&self) -> String {
        format!("{}d", self.to_canonical_string())
    }

    /// Lossy coercion — may round. Use only for display hints, never for math.
    pub fn to_number(&self) -> f64 {
        self.to_canonical_string()
            .parse::<f64>()
            .unwrap_or(f64::NAN)
    }
}

impl fmt::Display for Decimal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_canonical_string())
    }
}

// ─── powers of ten (lazy cache — ALU-fast rescales) ──────────────────────────

thread_local! {
    static POW10: RefCell<Vec<BigInt>> = RefCell::new(vec![BigInt::from(1)]);
}

/// `10^n` exactly — mirror of the reference `pow10` (lazy-growing cache).
pub fn pow10(n: u32) -> BigInt {
    POW10.with(|cache| {
        let mut cache = cache.borrow_mut();
        while cache.len() <= n as usize {
            let next = cache.last().expect("cache is never empty") * 10u32;
            cache.push(next);
        }
        cache[n as usize].clone()
    })
}

// ─── parsing ─────────────────────────────────────────────────────────────────

/// Parse a decimal string into unscaled form — fallible mirror of the
/// reference `parseDecimal` (which throws; here the caller chooses).
///
/// Accepts: `"12"`, `"-0.5"`, `".5"`, `"5."`, `"1.5e3"`, `"1E-3"`, `"+4"`.
/// Rejects: `NaN`, `Infinity`, empty strings, hex, non-numeric garbage.
/// Scale is preserved as written (`"1.230"` → scale 3).
pub fn try_parse(input: &str) -> Result<Decimal, DecimalError> {
    let s = input.trim();
    let lower = s.to_lowercase();
    if lower.contains("nan") || lower.contains("inf") {
        return Err(DecimalError::new(
            DecimalCode::NonFinite,
            format!("Decimal cannot represent non-finite value: {input:?}"),
        ));
    }
    let invalid = || {
        DecimalError::new(
            DecimalCode::InvalidInput,
            format!("Not a decimal string: {input:?}"),
        )
    };

    let bytes = s.as_bytes();
    let mut pos = 0usize;
    let mut negative = false;
    if pos < bytes.len() && (bytes[pos] == b'+' || bytes[pos] == b'-') {
        negative = bytes[pos] == b'-';
        pos += 1;
    }
    let int_start = pos;
    while pos < bytes.len() && bytes[pos].is_ascii_digit() {
        pos += 1;
    }
    let int_part = &s[int_start..pos];
    let mut frac_part = "";
    if pos < bytes.len() && bytes[pos] == b'.' {
        pos += 1;
        let frac_start = pos;
        while pos < bytes.len() && bytes[pos].is_ascii_digit() {
            pos += 1;
        }
        frac_part = &s[frac_start..pos];
    }
    let mut exp: i64 = 0;
    if pos < bytes.len() && (bytes[pos] == b'e' || bytes[pos] == b'E') {
        pos += 1;
        let exp_sign_start = pos;
        if pos < bytes.len() && (bytes[pos] == b'+' || bytes[pos] == b'-') {
            pos += 1;
        }
        let exp_digits_start = pos;
        while pos < bytes.len() && bytes[pos].is_ascii_digit() {
            pos += 1;
        }
        if exp_digits_start == pos {
            return Err(invalid()); // "1e" — exponent marker without digits
        }
        exp = s[exp_sign_start..pos]
            .parse::<i64>()
            .map_err(|_| invalid())?;
    }
    if pos != bytes.len() {
        return Err(invalid()); // trailing garbage — regex-anchored exactness
    }
    if int_part.is_empty() && frac_part.is_empty() {
        return Err(invalid());
    }

    let mut digits = format!("{int_part}{frac_part}");
    let mut scale = frac_part.len() as i64 - exp;
    if scale < 0 {
        digits.push_str(&"0".repeat((-scale) as usize));
        scale = 0;
    }
    if scale > u32::MAX as i64 {
        return Err(invalid());
    }
    let magnitude = BigInt::parse_bytes(digits.as_bytes(), 10).ok_or_else(invalid)?;
    let v = if negative { -magnitude } else { magnitude };
    Ok(Decimal::raw(v, scale as u32, false))
}

/// Panicking mirror of the reference `parseDecimal` — the TS throw becomes a
/// documented panic carrying the exact error code (see crate docs).
pub fn parse_decimal(input: &str) -> Decimal {
    match try_parse(input) {
        Ok(d) => d,
        Err(e) => throw(e),
    }
}

// ─── coercion — the DecimalInput mirror ──────────────────────────────────────

/// Anything coercion functions accept — mirror of the TS `DecimalInput`
/// union (`Decimal | number | bigint | string`). Invalid input panics with
/// the exact error code, mirroring the reference throw; use [`try_parse`]
/// / [`try_from_number`] when failure is expected input, not a bug.
pub trait DecimalInput {
    fn into_decimal(self) -> Decimal;
}

impl DecimalInput for Decimal {
    fn into_decimal(self) -> Decimal {
        self
    }
}
impl DecimalInput for &Decimal {
    fn into_decimal(self) -> Decimal {
        self.clone()
    }
}
impl DecimalInput for &str {
    fn into_decimal(self) -> Decimal {
        let s = self.trim();
        let stripped = if s.ends_with('d') || s.ends_with('D') {
            &s[..s.len() - 1]
        } else {
            s
        };
        parse_decimal(stripped)
    }
}
impl DecimalInput for String {
    fn into_decimal(self) -> Decimal {
        self.as_str().into_decimal()
    }
}
impl DecimalInput for &String {
    fn into_decimal(self) -> Decimal {
        self.as_str().into_decimal()
    }
}
impl DecimalInput for BigInt {
    fn into_decimal(self) -> Decimal {
        Decimal::new(self, 0)
    }
}
impl DecimalInput for &BigInt {
    fn into_decimal(self) -> Decimal {
        Decimal::new(self.clone(), 0)
    }
}

macro_rules! impl_decimal_input_int {
    ($($t:ty),*) => {
        $(
            impl DecimalInput for $t {
                fn into_decimal(self) -> Decimal {
                    Decimal::new(BigInt::from(self), 0)
                }
            }
        )*
    };
}
impl_decimal_input_int!(i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, usize);

impl DecimalInput for f64 {
    fn into_decimal(self) -> Decimal {
        if !self.is_finite() {
            throw(DecimalError::new(
                DecimalCode::NonFinite,
                format!("Decimal cannot represent non-finite number: {self}"),
            ));
        }
        // Rust Display for f64 is shortest-round-trip — the same contract as
        // JS Number::toString, so `0.1` stays "0.1" and `0.1+0.2` stays honest.
        parse_decimal(&self.to_string())
    }
}
impl DecimalInput for f32 {
    fn into_decimal(self) -> Decimal {
        (self as f64).into_decimal()
    }
}

/// `Decimal` — pass-through. `string` — parsed (PG text form or `"…d"` wire
/// form). `f64` — via shortest round-trip so `0.1` stays `"0.1"`.
/// integers/`BigInt` — scale 0. Mirror of the reference `dec()`.
pub fn dec(input: impl DecimalInput) -> Decimal {
    input.into_decimal()
}

/// Alias of [`dec`] — parse a PostgreSQL `numeric`/`decimal` text value.
pub fn from_pg(input: impl DecimalInput) -> Decimal {
    input.into_decimal()
}
/// Alias of [`dec`] — tolerates the `"…d"` wire suffix.
pub fn from_wire(input: impl DecimalInput) -> Decimal {
    input.into_decimal()
}
/// Alias of [`dec`].
pub fn from_string(input: impl DecimalInput) -> Decimal {
    input.into_decimal()
}
/// f64 coercion — shortest round-trip, non-finite rejected.
pub fn from_number(n: f64) -> Decimal {
    n.into_decimal()
}
/// Fallible mirror of [`from_number`] — invalid input is data here, not a bug.
pub fn try_from_number(n: f64) -> Result<Decimal, DecimalError> {
    if !n.is_finite() {
        return Err(DecimalError::new(
            DecimalCode::NonFinite,
            format!("Decimal cannot represent non-finite number: {n}"),
        ));
    }
    try_parse(&n.to_string())
}
/// Unscaled + scale direct construction.
pub fn from_big_int(v: BigInt, scale: u32) -> Decimal {
    Decimal::new(v, scale)
}

/// Type test helper mirroring the reference `isDecimal` — in Rust the type
/// system already knows; this exists for the matrix mirror and dynamic
/// seams. Anything that is a `Decimal` answers true, everything else false.
pub fn is_decimal<T: 'static + ?Sized>(_v: &T) -> bool {
    std::any::TypeId::of::<T>() == std::any::TypeId::of::<Decimal>()
}

/// `true` when the value was produced by a truncated non-terminating division.
pub fn is_periodic(d: impl DecimalInput) -> bool {
    d.into_decimal().periodic
}

/// PostgreSQL parameter form — plain canonical decimal string, no `d` suffix.
pub fn to_pg(d: impl DecimalInput) -> String {
    d.into_decimal().to_canonical_string()
}

/// Wire form — `"…d"` suffixed string.
pub fn to_wire(d: impl DecimalInput) -> String {
    d.into_decimal().to_wire_string()
}

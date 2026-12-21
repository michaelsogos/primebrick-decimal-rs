//! Functional arithmetic API for `Decimal` — pure ALU bigint ops under the hood.
//!
//! Mirror of the TS reference `primebrick-decimal/src/ops.ts`. Every function
//! accepts [`DecimalInput`] and always returns a `Decimal`:
//!
//!   let total = mul(add(price, fee), qty);
//!   let third = div(1, 3);            // 0.33333333333333333333 (PG parity)
//!   let tax   = div_opts(total, 8, Some(2), None);  // explicit scale — HALF_UP
//!
//! Rounding modes follow `java.math.BigDecimal` / SQL conventions.

use std::sync::LazyLock;

use num_bigint::BigInt;
use num_bigint::Sign;

use crate::decimal::{Decimal, DecimalInput, dec, pow10};
use crate::error::{DecimalCode, DecimalError, throw};

/// Rounding modes — mirror of the reference union. `HalfUp` is PostgreSQL
/// `round()` behaviour and the default everywhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoundingMode {
    /// Away from zero.
    Up,
    /// Toward zero (truncation).
    Down,
    /// Toward +Infinity.
    Ceiling,
    /// Toward -Infinity.
    Floor,
    /// Ties away from zero — PostgreSQL `round()` behaviour.
    HalfUp,
    /// Ties toward zero.
    HalfDown,
    /// Ties to even last digit (banker's rounding).
    HalfEven,
}

/// Minimum significant digits preserved by automatic `div` scale — mirrors
/// PostgreSQL `NUMERIC_MIN_SIG_DIGITS` (16). See [`pg_div_scale`].
pub const NUMERIC_MIN_SIG_DIGITS: i64 = 16;

pub static ZERO: LazyLock<Decimal> = LazyLock::new(|| Decimal::new(BigInt::from(0), 0));
pub static ONE: LazyLock<Decimal> = LazyLock::new(|| Decimal::new(BigInt::from(1), 0));
pub static TEN: LazyLock<Decimal> = LazyLock::new(|| Decimal::new(BigInt::from(10), 0));

fn bigint_abs(v: &BigInt) -> BigInt {
    if v.sign() == Sign::Minus {
        -v
    } else {
        v.clone()
    }
}

fn division_by_zero(what: &str) -> DecimalError {
    DecimalError::new(
        DecimalCode::DivisionByZero,
        format!("Decimal {what} by zero"),
    )
}

/// Divide |n| by |d| applying `mode` to the discarded remainder. Returns the
/// signed quotient and whether a remainder existed — exact mirror of the
/// reference `divRound`.
fn div_round(n: &BigInt, d: &BigInt, mode: RoundingMode) -> (BigInt, bool) {
    let neg = (n.sign() == Sign::Minus) != (d.sign() == Sign::Minus);
    let na = bigint_abs(n);
    let da = bigint_abs(d);
    let q = &na / &da;
    let r = &na % &da;
    if r.sign() == Sign::NoSign {
        return (if neg { -q } else { q }, false);
    }
    let half = &r * 2u32 - &da; // sign of (r/d − 0.5)
    let half_pos = half.sign() == Sign::Plus;
    let half_zero = half.sign() == Sign::NoSign;
    let round_up = match mode {
        RoundingMode::Up => true,
        RoundingMode::Down => false,
        RoundingMode::Ceiling => !neg,
        RoundingMode::Floor => neg,
        RoundingMode::HalfUp => half_pos || half_zero,
        RoundingMode::HalfDown => half_pos,
        RoundingMode::HalfEven => half_pos || (half_zero && q.bit(0)),
    };
    let mag = if round_up { q + 1u32 } else { q };
    (if neg { -mag } else { mag }, true)
}

/// Multiply `v` by 10^k — exact, no rounding.
fn scale_up(v: &BigInt, k: u32) -> BigInt {
    if k == 0 { v.clone() } else { v * pow10(k) }
}

// ─── scale ops ───────────────────────────────────────────────────────────────

/// Re-express `d` at `new_scale`. Growing is exact; shrinking applies `mode`
/// (default `HalfUp`, matching PostgreSQL `round()`).
pub fn rescale(d: impl DecimalInput, new_scale: u32, mode: Option<RoundingMode>) -> Decimal {
    let x = dec(d);
    let mode = mode.unwrap_or(RoundingMode::HalfUp);
    if new_scale == x.scale() {
        return x;
    }
    if new_scale > x.scale() {
        return Decimal::raw(
            scale_up(x.v(), new_scale - x.scale()),
            new_scale,
            x.periodic(),
        );
    }
    let (v, _) = div_round(x.v(), &pow10(x.scale() - new_scale), mode);
    Decimal::raw(v, new_scale, x.periodic())
}

/// Strip trailing fractional zeros — `1.230` → `1.23`, `12.000` → `12`.
pub fn normalize(d: impl DecimalInput) -> Decimal {
    let x = dec(d);
    let mut v = x.v().clone();
    let mut scale = x.scale();
    let ten = BigInt::from(10);
    while scale > 0 && (&v % &ten).sign() == Sign::NoSign {
        v /= &ten;
        scale -= 1;
    }
    if v == *x.v() && scale == x.scale() {
        x
    } else {
        Decimal::raw(v, scale, x.periodic())
    }
}

/// Round to `scale` fractional digits (default `HalfUp`).
pub fn round(d: impl DecimalInput, scale: u32, mode: Option<RoundingMode>) -> Decimal {
    rescale(d, scale, mode)
}
/// Integer part, toward zero.
pub fn trunc(d: impl DecimalInput) -> Decimal {
    rescale(d, 0, Some(RoundingMode::Down))
}
/// Largest integer `<= d`.
pub fn floor(d: impl DecimalInput) -> Decimal {
    rescale(d, 0, Some(RoundingMode::Floor))
}
/// Smallest integer `>= d`.
pub fn ceil(d: impl DecimalInput) -> Decimal {
    rescale(d, 0, Some(RoundingMode::Ceiling))
}

// ─── arithmetic ──────────────────────────────────────────────────────────────

pub fn add(a: impl DecimalInput, b: impl DecimalInput) -> Decimal {
    let x = dec(a);
    let y = dec(b);
    let s = x.scale().max(y.scale());
    Decimal::raw(
        scale_up(x.v(), s - x.scale()) + scale_up(y.v(), s - y.scale()),
        s,
        x.periodic() || y.periodic(),
    )
}

pub fn sub(a: impl DecimalInput, b: impl DecimalInput) -> Decimal {
    let x = dec(a);
    let y = dec(b);
    let s = x.scale().max(y.scale());
    Decimal::raw(
        scale_up(x.v(), s - x.scale()) - scale_up(y.v(), s - y.scale()),
        s,
        x.periodic() || y.periodic(),
    )
}

pub fn mul(a: impl DecimalInput, b: impl DecimalInput) -> Decimal {
    let x = dec(a);
    let y = dec(b);
    Decimal::raw(
        x.v() * y.v(),
        x.scale() + y.scale(),
        x.periodic() || y.periodic(),
    )
}

pub fn neg(d: impl DecimalInput) -> Decimal {
    let x = dec(d);
    Decimal::raw(-x.v(), x.scale(), x.periodic())
}

pub fn abs(d: impl DecimalInput) -> Decimal {
    let x = dec(d);
    if x.v().sign() == Sign::Minus {
        Decimal::raw(-x.v(), x.scale(), x.periodic())
    } else {
        x
    }
}

/// Automatic-scale selection semantics for division — the two-semantics world
/// ratified 2026-12-16 after the live PG18 harness exposed the divergence
/// (mirror of the decimal-cs `DivisionSemantics`).
///
/// [`Exact`](DivisionSemantics::Exact) (the library default, cross-language
/// with `@primebrick/decimal`): the scale derives from the EXACT base-10000
/// weight of the true quotient, computed by exact bigint comparisons.
/// Numerically identical results to PostgreSQL — the difference is trailing
/// zeros only.
///
/// [`PostgreSql`](DivisionSemantics::PostgreSql): the verbatim
/// `select_div_scale` estimation of PostgreSQL — weight/firstdigit of the
/// first nonzero base-10000 group, decrement when fd1 <= fd2, no exact
/// climbing, no zero-dividend shortcut. Byte-exact with what the database
/// itself would produce; use it when app-side computation must mirror
/// DB-side arithmetic exactly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DivisionSemantics {
    /// Exact quotient weight — the library default, consistent with the
    /// TypeScript reference implementation.
    Exact,
    /// PostgreSQL 18 verbatim `select_div_scale` estimation — byte-exact
    /// database parity.
    PostgreSql,
}

/// Number of base-10 digits of a bigint magnitude.
fn digit_count(v: &BigInt) -> i64 {
    bigint_abs(v).to_string().len() as i64
}

/// True floor division by 4 — Rust integer division truncates toward zero,
/// the weight computation needs mathematical floor for negative dividends.
fn floor_div4(n: i64) -> i64 {
    let q = n / 4;
    if n % 4 != 0 && n < 0 { q - 1 } else { q }
}

/// Weight and first digit of the first nonzero base-10000 group of a value
/// `v × 10^-scale` — the normalized-head extraction PostgreSQL performs in
/// `select_div_scale`. Zero yields the PG zero-fallback (0, 0).
/// weight = floor(msd_pos / 4) where msd_pos is the power of ten of the most
/// significant decimal digit; firstdigit = the 4 decimal digits of the group
/// [4w, 4w+3] as a number (leading zeros inside the group count).
fn base_10000_head(v: &BigInt, scale: u32) -> (i64, i64) {
    if v.sign() == Sign::NoSign {
        return (0, 0);
    }
    let digits = bigint_abs(v).to_string();
    let bytes = digits.as_bytes();
    let len = digits.len() as i64;
    let msd_pos = len - scale as i64 - 1;
    let weight = floor_div4(msd_pos);
    let mut fd: i64 = 0;
    for p in (4 * weight..=4 * weight + 3).rev() {
        let idx = msd_pos - p;
        let digit = if idx >= 0 && idx < len {
            (bytes[idx as usize] - b'0') as i64
        } else {
            0
        };
        fd = fd * 10 + digit;
    }
    (weight, fd)
}

/// compare `|a.v|/10^a.scale` vs `10^(4w)` exactly, via bigint
/// cross-multiplication — mirror of the reference `quotientAtLeast`:
/// `|a|/|b| >= 10^(4w)  ⟺  |a.v| * 10^(b.scale) >= |b.v| * 10^(a.scale + 4w)`.
fn quotient_at_least(ax: &BigInt, ascale: u32, bx: &BigInt, bscale: u32, w: i64) -> bool {
    let lhs = bigint_abs(ax) * pow10(bscale);
    let k = ascale as i64 + 4 * w;
    if k >= 0 {
        lhs >= bigint_abs(bx) * pow10(k as u32)
    } else {
        lhs * pow10((-k) as u32) >= bigint_abs(bx)
    }
}

/// Exact base-10000 weight of `|x / y|`'s first significant digit group —
/// the `qweight` PostgreSQL computes in `select_div_scale`. Starts from a
/// digit-count estimate then refines by exact bigint comparison.
fn quotient_weight(x: &Decimal, y: &Decimal) -> i64 {
    let x_int_digits = digit_count(x.v()) - x.scale() as i64;
    let y_int_digits = digit_count(y.v()) - y.scale() as i64;
    let mut w = (x_int_digits - y_int_digits - 1) / 4 - 1; // start low, climb
    while quotient_at_least(x.v(), x.scale(), y.v(), y.scale(), w + 1) {
        w += 1;
    }
    w
}

/// The verbatim PostgreSQL 18 `select_div_scale` estimation — NOT the exact
/// quotient weight. qweight = weight1 − weight2 over the first nonzero
/// base-10000 group of each operand, decremented when firstdigit1 <= firstdigit2
/// (PG's own words: "we can't be sure, but assume that var1 is less than
/// var2"); zero dividend needs no shortcut — the (0, 0) fallback covers it
/// naturally. `rscale = max(16 − 4·qweight, x.scale, y.scale)`.
/// Verified live against PG 18.x: `1/3`→20, `10/4`→16, `3/3`→20, `2/1`→16,
/// `0/3`→20, `1.00/8`→20, `100/3`→16.
pub fn pg_div_scale(a: impl DecimalInput, b: impl DecimalInput) -> u32 {
    let x = dec(a);
    let y = dec(b);
    if y.v().sign() == Sign::NoSign {
        throw(division_by_zero("division"));
    }
    let (w1, fd1) = base_10000_head(x.v(), x.scale());
    let (w2, fd2) = base_10000_head(y.v(), y.scale());
    let mut qweight = w1 - w2;
    if fd1 <= fd2 {
        qweight -= 1;
    }
    let rscale = (NUMERIC_MIN_SIG_DIGITS - 4 * qweight)
        .max(x.scale() as i64)
        .max(y.scale() as i64);
    rscale.max(0) as u32
}

/// Exact-mode automatic scale — the cross-language default, identical to the
/// TypeScript reference: exact quotient weight by bigint climbing comparison,
/// zero-dividend shortcut to the operand scales.
fn exact_div_scale(x: &Decimal, y: &Decimal) -> u32 {
    if y.v().sign() == Sign::NoSign {
        throw(division_by_zero("division"));
    }
    if x.v().sign() == Sign::NoSign {
        return x.scale().max(y.scale());
    }
    let auto = NUMERIC_MIN_SIG_DIGITS - 4 * quotient_weight(x, y);
    auto.max(x.scale() as i64).max(y.scale() as i64).max(0) as u32
}

/// `a / b` at the automatic scale of the [`DivisionSemantics::Exact`] default
/// — numerically identical to PostgreSQL, trailing zeros may differ. Rounded
/// `HalfUp`; non-terminating quotients are flagged `periodic`.
pub fn div(a: impl DecimalInput, b: impl DecimalInput) -> Decimal {
    let x = dec(a);
    let y = dec(b);
    if y.v().sign() == Sign::NoSign {
        throw(division_by_zero("division"));
    }
    let scale = exact_div_scale(&x, &y);
    divide_impl(&x, &y, scale, RoundingMode::HalfUp)
}

/// `a / b` with explicit automatic-scale semantics.
/// [`DivisionSemantics::PostgreSql`] applies the verbatim `select_div_scale`
/// estimation — byte-exact with what PostgreSQL itself produces;
/// [`DivisionSemantics::Exact`] is the cross-language library default.
pub fn div_semantics(
    a: impl DecimalInput,
    b: impl DecimalInput,
    semantics: DivisionSemantics,
) -> Decimal {
    let x = dec(a);
    let y = dec(b);
    if y.v().sign() == Sign::NoSign {
        throw(division_by_zero("division"));
    }
    let scale = match semantics {
        DivisionSemantics::Exact => exact_div_scale(&x, &y),
        DivisionSemantics::PostgreSql => pg_div_scale(&x, &y),
    };
    divide_impl(&x, &y, scale, RoundingMode::HalfUp)
}

/// `a / b` with explicit scale and/or rounding — the mirror of the reference
/// `div(a, b, scale | { scale, rounding })`. `scale: None` means the
/// PostgreSQL automatic rule, exactly like [`div`].
pub fn div_opts(
    a: impl DecimalInput,
    b: impl DecimalInput,
    scale: Option<u32>,
    rounding: Option<RoundingMode>,
) -> Decimal {
    let x = dec(a);
    let y = dec(b);
    if y.v().sign() == Sign::NoSign {
        throw(division_by_zero("division"));
    }
    let scale = scale.unwrap_or_else(|| exact_div_scale(&x, &y));
    divide_impl(&x, &y, scale, rounding.unwrap_or(RoundingMode::HalfUp))
}

/// result.v = round( x.v * 10^(y.scale + scale) / (y.v * 10^x.scale) )
fn divide_impl(x: &Decimal, y: &Decimal, scale: u32, rounding: RoundingMode) -> Decimal {
    let k = y.scale() as i64 + scale as i64 - x.scale() as i64;
    let (v, remainder) = if k >= 0 {
        div_round(&(x.v() * pow10(k as u32)), y.v(), rounding)
    } else {
        div_round(x.v(), &(y.v() * pow10((-k) as u32)), rounding)
    };
    Decimal::raw(v, scale, x.periodic() || y.periodic() || remainder)
}

/// `a mod b` — remainder of truncated division at the common scale.
/// (`mod` is a Rust keyword — the function is `mod_dec`, mirror of `mod`.)
pub fn mod_dec(a: impl DecimalInput, b: impl DecimalInput) -> Decimal {
    let x = dec(a);
    let y = dec(b);
    if y.v().sign() == Sign::NoSign {
        throw(division_by_zero("mod"));
    }
    let s = x.scale().max(y.scale());
    Decimal::raw(
        scale_up(x.v(), s - x.scale()) % scale_up(y.v(), s - y.scale()),
        s,
        x.periodic() || y.periodic(),
    )
}

// ─── comparison ──────────────────────────────────────────────────────────────

/// Numeric comparison ignoring scale: `cmp("1.0", "1.00") == 0`. Returns -1 | 0 | 1.
pub fn cmp(a: impl DecimalInput, b: impl DecimalInput) -> i8 {
    let x = dec(a);
    let y = dec(b);
    let s = x.scale().max(y.scale());
    let av = scale_up(x.v(), s - x.scale());
    let bv = scale_up(y.v(), s - y.scale());
    if av < bv {
        -1
    } else if av > bv {
        1
    } else {
        0
    }
}

/// Numeric equality ignoring scale — `eq("1.0", "1.00")` is `true`.
pub fn eq(a: impl DecimalInput, b: impl DecimalInput) -> bool {
    cmp(a, b) == 0
}

/// Exact structural equality — value AND scale must match.
pub fn strict_eq(a: impl DecimalInput, b: impl DecimalInput) -> bool {
    let x = dec(a);
    let y = dec(b);
    x.v() == y.v() && x.scale() == y.scale()
}

pub fn signum(d: impl DecimalInput) -> i8 {
    let x = dec(d);
    match x.v().sign() {
        Sign::Minus => -1,
        Sign::NoSign => 0,
        Sign::Plus => 1,
    }
}

pub fn min(a: impl DecimalInput, b: impl DecimalInput) -> Decimal {
    let x = dec(a);
    let y = dec(b);
    if cmp(&x, &y) <= 0 { x } else { y }
}
pub fn max(a: impl DecimalInput, b: impl DecimalInput) -> Decimal {
    let x = dec(a);
    let y = dec(b);
    if cmp(&x, &y) >= 0 { x } else { y }
}

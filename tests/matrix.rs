//! Battle-test matrix for `primebrick-decimal` — mirror of the TS reference
//! `primebrick-decimal/test/decimal.test.ts` row-for-row (spec D1).
//!
//! Every row runs through the same parse/serialize/ops contract; adding
//! coverage means appending rows to the tables, exactly like the reference.

use primebrick_decimal::{
    BigInt, Decimal, ONE, RoundingMode, ZERO, add, ceil, cmp, dec, div, div_opts, eq, floor,
    from_big_int, from_number, from_pg, from_wire, is_decimal, is_periodic, max, min, mod_dec, mul,
    neg, normalize, rescale, round, signum, strict_eq, sub, to_pg, to_wire, trunc,
};

// ─── parse / serialize matrix ────────────────────────────────────────────────

/// (input, expected_v, expected_scale, expected_str) — the exact TS rows.
const PARSE_CASES: &[(&str, i128, u32, &str)] = &[
    ("0", 0, 0, "0"),
    ("42", 42, 0, "42"),
    ("-42", -42, 0, "-42"),
    ("+42", 42, 0, "42"),
    ("0.5", 5, 1, "0.5"),
    (".5", 5, 1, "0.5"),
    ("5.", 5, 0, "5"),
    ("-0.5", -5, 1, "-0.5"),
    ("-.5", -5, 1, "-0.5"),
    ("12.3400", 123400, 4, "12.3400"),
    ("0.10", 10, 2, "0.10"),
    ("9007199254740993", 9007199254740993, 0, "9007199254740993"),
    (
        "1234567890.123456789",
        1234567890123456789,
        9,
        "1234567890.123456789",
    ),
    ("1.5e3", 1500, 0, "1500"),
    ("1.5E+3", 1500, 0, "1500"),
    ("1e-3", 1, 3, "0.001"),
    ("-2.5e-2", -25, 3, "-0.025"),
    ("000123.4500", 1234500, 4, "123.4500"),
];

#[test]
fn parse_matrix_byte_exact() {
    for &(input, v, scale, s) in PARSE_CASES {
        let d = from_pg(input);
        assert_eq!(d.v(), &BigInt::from(v), "v of {input}");
        assert_eq!(d.scale(), scale, "scale of {input}");
        assert_eq!(d.to_string(), s, "to_string of {input}");
        assert_eq!(to_pg(&d), s, "to_pg of {input}");
    }
}

#[test]
fn parse_rejects_matrix() {
    for input in [
        "NaN",
        "Infinity",
        "-Infinity",
        "abc",
        "",
        "  ",
        "0x10",
        "1.2.3",
        "--5",
        "e5",
        "1e",
        ".",
        "-",
    ] {
        let r = primebrick_decimal::try_parse(input);
        assert!(r.is_err(), "must reject {input:?}");
    }
}

#[test]
fn rejects_non_finite_numbers() {
    assert!(primebrick_decimal::try_from_number(f64::NAN).is_err());
    assert!(primebrick_decimal::try_from_number(f64::INFINITY).is_err());
}

// ─── coercion matrix ─────────────────────────────────────────────────────────

#[test]
fn dec_passes_decimal_through() {
    let d = dec("1.23");
    assert_eq!(dec(&d).to_string(), "1.23");
}

#[test]
fn number_coercion_shortest_roundtrip() {
    let cases: &[(f64, &str)] = &[
        (0.1, "0.1"),
        (0.3, "0.3"),
        (1.5, "1.5"),
        (-12.25, "-12.25"),
        (42.0, "42"),
        (1e21, "1000000000000000000000"),
    ];
    for &(n, s) in cases {
        assert_eq!(dec(n).to_string(), s, "dec({n})");
    }
}

#[test]
fn integer_coercion_scale_zero() {
    assert_eq!(dec(42i64).to_string(), "42");
    assert_eq!(from_big_int(BigInt::from(12345), 3).to_string(), "12.345");
}

#[test]
fn from_number_uses_shortest_roundtrip_no_float_garbage() {
    assert_eq!(from_number(0.1).to_string(), "0.1");
    // honest: the float itself is imprecise — the mirror preserves it exactly
    assert_eq!(from_number(0.1 + 0.2).to_string(), "0.30000000000000004");
}

// ─── wire format ─────────────────────────────────────────────────────────────

#[test]
fn wire_form_is_self_describing_d_suffix() {
    assert_eq!(dec("2.2").to_wire_string(), "2.2d");
    assert_eq!(to_wire("0.5"), "0.5d");
    assert_eq!(to_wire("12.34"), "12.34d");
}

#[test]
fn from_wire_accepts_suffixed_and_plain() {
    assert_eq!(from_wire("2.2d").to_string(), "2.2");
    assert_eq!(from_wire("2.2").to_string(), "2.2");
}

#[test]
fn is_decimal_narrows() {
    let d = dec(1);
    assert!(is_decimal(&d));
    assert!(!is_decimal(&"1"));
}

// ─── arithmetic matrix ───────────────────────────────────────────────────────

const ADD_CASES: &[(&str, &str, &str)] = &[
    ("0.3", "0.6", "0.9"),
    ("1", "2.05", "3.05"),
    ("-1.5", "1.5", "0.0"),
    ("99999999999999999999", "1", "100000000000000000000"),
    ("0.001", "0.0001", "0.0011"),
];
const SUB_CASES: &[(&str, &str, &str)] = &[
    ("1", "0.9", "0.1"),
    ("0", "0.001", "-0.001"),
    ("2.50", "0.5", "2.00"),
    ("-5", "-5", "0"),
];
const MUL_CASES: &[(&str, &str, &str)] = &[
    ("0.1", "0.1", "0.01"),
    ("1.5", "4", "6.0"),
    ("-2", "3.5", "-7.0"),
    (
        "99999999999999999999",
        "99999999999999999999",
        "9999999999999999999800000000000000000001",
    ),
    ("2.5", "0.4", "1.00"),
];

#[test]
fn add_sub_mul_exact_scale_preserving() {
    for &(a, b, r) in ADD_CASES {
        assert_eq!(add(a, b).to_string(), r, "{a} + {b}");
    }
    for &(a, b, r) in SUB_CASES {
        assert_eq!(sub(a, b).to_string(), r, "{a} - {b}");
    }
    for &(a, b, r) in MUL_CASES {
        assert_eq!(mul(a, b).to_string(), r, "{a} * {b}");
    }
}

// ─── division ────────────────────────────────────────────────────────────────

#[test]
fn one_over_three_pg_verified_periodic() {
    let r = div(1, 3);
    assert_eq!(r.to_string(), "0.33333333333333333333");
    assert!(is_periodic(&r));
}

#[test]
fn ten_over_four_terminates_at_scale_16_pg_verified() {
    assert_eq!(div(10, 4).to_string(), "2.5000000000000000");
    assert!(!is_periodic(div(10, 4)));
}

#[test]
fn scale_of_operands_participates_in_div_scale_pg_verified() {
    assert_eq!(div("1.00", 8).to_string(), "0.12500000000000000000");
}

#[test]
fn explicit_scale_rounds_half_up_by_default() {
    assert_eq!(div_opts(1, 3, Some(2), None).to_string(), "0.33");
    assert_eq!(div_opts(1, 3, Some(6), None).to_string(), "0.333333");
    assert_eq!(div_opts(7, 2, Some(0), None).to_string(), "4"); // 3.5 HALF_UP → 4
    assert_eq!(div_opts(-7, 2, Some(0), None).to_string(), "-4");
}

#[test]
fn rounding_modes_matrix() {
    assert_eq!(
        div_opts(5, 2, Some(0), Some(RoundingMode::HalfEven)).to_string(),
        "2"
    ); // 2.5 → 2
    assert_eq!(
        div_opts(3, 2, Some(0), Some(RoundingMode::HalfEven)).to_string(),
        "2"
    ); // 1.5 → 2
    assert_eq!(
        div_opts(5, 2, Some(0), Some(RoundingMode::HalfDown)).to_string(),
        "2"
    ); // 2.5 → 2
    assert_eq!(
        div_opts(7, 2, Some(0), Some(RoundingMode::Down)).to_string(),
        "3"
    );
    assert_eq!(
        div_opts(-7, 2, Some(0), Some(RoundingMode::Down)).to_string(),
        "-3"
    );
    assert_eq!(
        div_opts(-7, 2, Some(0), Some(RoundingMode::Up)).to_string(),
        "-4"
    );
    assert_eq!(
        div_opts(-7, 2, Some(0), Some(RoundingMode::Floor)).to_string(),
        "-4"
    );
    assert_eq!(
        div_opts(-7, 2, Some(0), Some(RoundingMode::Ceiling)).to_string(),
        "-3"
    );
}

#[test]
#[should_panic(expected = "DIVISION_BY_ZERO")]
fn division_by_zero_panics() {
    let _ = div(1, 0);
}

#[test]
#[should_panic(expected = "DIVISION_BY_ZERO")]
fn mod_by_zero_panics() {
    let _ = mod_dec(1, 0);
}

#[test]
fn periodic_propagates_through_ops() {
    let third = div(1, 3);
    assert!(is_periodic(add(&third, &*ONE)));
    assert!(is_periodic(mul(&third, &*ZERO)));
    assert!(!is_periodic(add(&*ONE, &*ONE)));
}

// ─── mod ─────────────────────────────────────────────────────────────────────

#[test]
fn mod_matrix() {
    let cases: &[(&str, &str, &str)] = &[
        ("10", "3", "1"),
        ("10.5", "3", "1.5"),
        ("-10", "3", "-1"),
        ("7.5", "2.5", "0.0"),
    ];
    for &(a, b, r) in cases {
        assert_eq!(mod_dec(a, b).to_string(), r, "{a} mod {b}");
    }
}

// ─── comparison / equality ───────────────────────────────────────────────────

#[test]
fn scale_blind_value_equality() {
    assert!(eq("1.0", "1.00"));
    assert_eq!(cmp("1.0", "1.00"), 0);
    assert!(!strict_eq("1.0", "1.00"));
}

#[test]
fn ordering_and_signum() {
    assert_eq!(cmp("-1", "0"), -1);
    assert_eq!(cmp("0.1", "0.09"), 1);
    assert_eq!(cmp("5", "5"), 0);
    assert_eq!(signum("-0.5"), -1);
    assert_eq!(signum("0"), 0);
    assert_eq!(signum("42"), 1);
}

#[test]
fn min_max() {
    assert_eq!(min("1.5", 2).to_string(), "1.5");
    assert_eq!(max("1.5", 2).to_string(), "2");
}

// ─── rescale / round / int parts ─────────────────────────────────────────────

#[test]
fn rescale_up_is_exact() {
    assert_eq!(rescale("1.5", 4, None).to_string(), "1.5000");
}

#[test]
fn rescale_down_rounds_per_mode() {
    assert_eq!(
        rescale("2.5", 0, Some(RoundingMode::HalfUp)).to_string(),
        "3"
    );
    assert_eq!(
        rescale("2.5", 0, Some(RoundingMode::HalfEven)).to_string(),
        "2"
    );
    assert_eq!(rescale("2.5", 0, Some(RoundingMode::Down)).to_string(), "2");
    assert_eq!(
        rescale("-2.5", 0, Some(RoundingMode::Floor)).to_string(),
        "-3"
    );
    assert_eq!(
        rescale("-2.5", 0, Some(RoundingMode::Ceiling)).to_string(),
        "-2"
    );
}

#[test]
fn normalize_strips_trailing_zeros() {
    assert_eq!(normalize("1.230").to_string(), "1.23");
    assert_eq!(normalize("12.000").to_string(), "12");
    assert_eq!(normalize("0.00").to_string(), "0");
}

#[test]
fn round_trunc_floor_ceil() {
    assert_eq!(round("2.567", 2, None).to_string(), "2.57");
    assert_eq!(round("2.564", 2, None).to_string(), "2.56");
    assert_eq!(trunc("2.9").to_string(), "2");
    assert_eq!(trunc("-2.9").to_string(), "-2");
    assert_eq!(floor("2.1").to_string(), "2");
    assert_eq!(floor("-2.1").to_string(), "-3");
    assert_eq!(ceil("2.1").to_string(), "3");
    assert_eq!(ceil("-2.1").to_string(), "-2");
}

#[test]
fn neg_abs() {
    assert_eq!(neg("1.5").to_string(), "-1.5");
    assert_eq!(neg("-1.5").to_string(), "1.5");
    assert_eq!(primebrick_decimal::abs("-1.5").to_string(), "1.5");
}

// ─── PG numeric parity — frozen goldens verified live by the oracle suite ────

#[test]
fn pg_div_goldens() {
    let cases: &[(&str, &str, &str)] = &[
        ("1", "3", "0.33333333333333333333"),
        ("10", "4", "2.5000000000000000"),
        ("1.00", "8", "0.12500000000000000000"),
        ("2", "1", "2.0000000000000000"),
        ("1", "7", "0.14285714285714285714"),
        ("100", "3", "33.3333333333333333"),
    ];
    for &(a, b, expected) in cases {
        assert_eq!(
            div(a, b).to_string(),
            expected,
            "div({a}, {b}) — identical to PG"
        );
    }
}

#[test]
fn to_pg_output_reparses_identically() {
    for s in [
        "1234567890.123456789",
        "-0.00000000000000001",
        "9007199254740993",
    ] {
        let d = from_pg(s);
        assert_eq!(from_pg(to_pg(&d)).to_string(), d.to_string());
    }
}

// keep Decimal visible in the public surface — construction path proof
#[test]
fn decimal_value_object_surface() {
    let d = Decimal::new(BigInt::from(12345), 2);
    assert_eq!(d.scale(), 2);
    assert!(!d.periodic());
    assert_eq!(d.to_string(), "123.45");
}

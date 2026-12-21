//! Live PostgreSQL parity harness (spec D2) — mirror of the decimal-cs D-W05
//! oracle. Every case asks PostgreSQL 18 itself to compute the operation and
//! casts the result to text in SQL (`SELECT (a::numeric OP b::numeric)::text`),
//! then compares byte-for-byte with the library's canonical output. No frozen
//! goldens, no derived assumptions: the database is the oracle directly.
//!
//! Division is the two-semantics world (user-ratified design 2026-12-16):
//! PG-mode must match the oracle BYTE-EXACT — that is its contract; the exact
//! default must be the same NUMBER (scale-blind) and never carry more scale
//! than PG — the divergence is trailing zeros only.
//!
//! Connection: env var `PBD_PG_CONNECTION` (fail-closed — missing means FAIL
//! with instructions, never a silent skip). Any PostgreSQL 18 instance is a
//! valid oracle; the documented shape is a throwaway postgres:18 container —
//! see AGENTS.md for the exact commands.

use primebrick_decimal::{
    DivisionSemantics, RoundingMode, add, cmp, dec, div, div_semantics, mod_dec, mul, round, sub,
};

const CONNECTION_ENV_VAR: &str = "PBD_PG_CONNECTION";

fn connection_string() -> String {
    std::env::var(CONNECTION_ENV_VAR).unwrap_or_else(|_| {
        panic!(
            "{CONNECTION_ENV_VAR} is not set — the live PG parity harness requires a PostgreSQL 18 oracle. \
             Throwaway shape: docker run -d --name primebrick-decimal-pg --network primebrick-decimal-test \
             -e POSTGRES_PASSWORD=postgres postgres:18, then run the suite inside the same network with \
             {CONNECTION_ENV_VAR}=\"host=primebrick-decimal-pg user=postgres password=postgres dbname=postgres\". \
             See AGENTS.md — canonical container commands."
        )
    })
}

/// Operand matrix — scales 0-23, magnitudes across base-10000 group
/// boundaries, mixed signs, zero dividend/divisor-adjacent shapes, the huge
/// 24-digit integer that exercises arbitrary precision beyond int64.
/// Mirrors the decimal-cs oracle matrix exactly.
const OPERANDS_A: &[&str] = &[
    "0.1",
    "3",
    "123.456",
    "0.001",
    "999999999999999999999999.5",
    "-7.25",
    "1000000",
    "0.000001",
    "0",
    "0.00",
    "2",
    "10",
    "1.00",
];
const OPERANDS_B: &[&str] = &[
    "3",
    "0.7",
    "11.11",
    "-2",
    "0.001",
    "12345678901234567890123",
    "8",
    "0.25",
    "1",
    "0.0001",
];

struct Oracle {
    client: tokio_postgres::Client,
}

impl Oracle {
    async fn connect() -> Self {
        let conn_str = connection_string();
        let (client, connection) = tokio_postgres::connect(&conn_str, tokio_postgres::NoTls)
            .await
            .unwrap_or_else(|e| {
                panic!("cannot connect to the PG oracle — is the throwaway container running? {e}")
            });
        tokio::spawn(async move {
            if let Err(e) = connection.await {
                panic!("oracle connection error: {e}");
            }
        });
        // oracle version proof — the contract is PostgreSQL 18.x
        let version_row = client
            .query_one("SHOW server_version", &[])
            .await
            .expect("version query");
        let version: &str = version_row.get(0);
        assert!(
            version.starts_with("18"),
            "the oracle must be PostgreSQL 18.x, got {version}"
        );
        Self { client }
    }

    async fn compute(&self, sql: &str) -> String {
        let row = self
            .client
            .query_one(sql, &[])
            .await
            .unwrap_or_else(|e| panic!("oracle query failed: {sql} — {e}"));
        row.get(0)
    }
}

/// 650-case cross-product: 13 × 10 operands × 5 operators, byte-exact against
/// the live oracle (division: both semantics per the ratified contract).
#[tokio::test]
async fn arithmetic_matches_pg_digit_for_digit() {
    let oracle = Oracle::connect().await;
    let mut cases = 0u32;
    let mut failures: Vec<String> = Vec::new();
    for &a in OPERANDS_A {
        for &b in OPERANDS_B {
            for op in ["+", "-", "*", "/", "%"] {
                cases += 1;
                let pg = oracle
                    .compute(&format!(
                        "SELECT ('{a}'::numeric {op} '{b}'::numeric)::text"
                    ))
                    .await;
                if op == "/" {
                    // PG-mode: byte-exact — that is its contract.
                    let pg_mode = div_semantics(a, b, DivisionSemantics::PostgreSql).to_string();
                    if pg_mode != pg {
                        failures.push(format!("PG-mode {a} / {b}: rs={pg_mode} pg={pg}"));
                    }
                    // Exact default: same NUMBER scale-blind, never more scale than PG.
                    let exact = div(a, b);
                    let pg_value = dec(pg.as_str());
                    if cmp(&exact, &pg_value) != 0 {
                        failures.push(format!(
                            "exact {a} / {b}: numeric value differs — rs={exact} pg={pg}"
                        ));
                    } else if exact.scale() > pg_value.scale() {
                        failures.push(format!(
                            "exact {a} / {b}: scale {} exceeds PG scale {} — exact mode must never invent precision beyond the oracle",
                            exact.scale(),
                            pg_value.scale()
                        ));
                    }
                    continue;
                }
                let ours = match op {
                    "+" => add(a, b).to_string(),
                    "-" => sub(a, b).to_string(),
                    "*" => mul(a, b).to_string(),
                    "%" => mod_dec(a, b).to_string(),
                    _ => unreachable!(),
                };
                if ours != pg {
                    failures.push(format!("{a} {op} {b}: rs={ours} pg={pg}"));
                }
            }
        }
    }
    assert_eq!(
        cases, 650,
        "the cross-product matrix is 13×10×5 by construction"
    );
    if !failures.is_empty() {
        panic!(
            "{} parity failure(s) of {cases}:\n{}",
            failures.len(),
            failures.join("\n")
        );
    }
}

/// `round(x, s)` parity — PG `round()` is HALF_UP by definition; 40 cases.
#[tokio::test]
async fn round_matches_pg_digit_for_digit() {
    let oracle = Oracle::connect().await;
    let values = [
        "2.5",
        "3.5",
        "-2.5",
        "-3.5",
        "2.45",
        "2.44",
        "-2.445",
        "0.125",
        "123.456789",
        "9999999.995",
    ];
    let scales = [0u32, 1, 2, 3];
    let mut failures: Vec<String> = Vec::new();
    for v in values {
        for s in scales {
            let ours = round(v, s, Some(RoundingMode::HalfUp)).to_string();
            let pg = oracle
                .compute(&format!("SELECT round('{v}'::numeric, {s})::text"))
                .await;
            if ours != pg {
                failures.push(format!("round({v}, {s}): rs={ours} pg={pg}"));
            }
        }
    }
    if !failures.is_empty() {
        panic!(
            "{} round parity failure(s):\n{}",
            failures.len(),
            failures.join("\n")
        );
    }
}

/// The TIC probe cases verbatim — the original golden set, against the live
/// oracle instead of frozen memory, in PG-mode (byte-exact contract).
#[tokio::test]
async fn tic_golden_cases_match_live_pg() {
    let oracle = Oracle::connect().await;
    let cases: &[(&str, &str, &str)] = &[
        ("1", "/", "3"),
        ("10", "/", "4"),
        ("1.00", "/", "8"),
        ("2", "/", "1"),
        ("1", "/", "7"),
        ("100", "/", "3"),
        ("10.5", "%", "3"),
        ("-10", "%", "3"),
        ("7.5", "%", "2.5"),
    ];
    let mut failures: Vec<String> = Vec::new();
    for &(a, op, b) in cases {
        let ours = if op == "/" {
            div_semantics(a, b, DivisionSemantics::PostgreSql).to_string()
        } else {
            mod_dec(a, b).to_string()
        };
        let pg = oracle
            .compute(&format!(
                "SELECT ('{a}'::numeric {op} '{b}'::numeric)::text"
            ))
            .await;
        if ours != pg {
            failures.push(format!("{a} {op} {b}: rs={ours} pg={pg}"));
        }
    }
    if !failures.is_empty() {
        panic!(
            "{} TIC parity failure(s):\n{}",
            failures.len(),
            failures.join("\n")
        );
    }
}

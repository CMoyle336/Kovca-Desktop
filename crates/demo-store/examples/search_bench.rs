//! Opt-in search latency benchmark over the alpha fixture plus 10,000
//! generated records. Run with:
//!
//! ```text
//! cargo run -p demo-store --release --example search_bench
//! cargo run -p demo-store --release --example search_bench -- 50000
//! ```

use std::time::{Duration, Instant};

use crm_core::CrmProvider;
use demo_store::{DemoOrg, DemoStore, RecordFixture};
use serde_json::json;

const QUERIES: &[&str] = &[
    "north",
    "nor",
    "maya",
    "maya chen",
    "robot",
    "expansion",
    "sum",
    "helix lab",
    "zz",
    "proposal",
    "a",
    "ch",
    "grid",
    "renewal",
    "kestrel",
    "quartz",
    "orbit",
    "vance",
    "pilot",
    "operations",
];
const ROUNDS: usize = 50;

fn main() {
    let extra: usize = std::env::args()
        .nth(1)
        .and_then(|n| n.parse().ok())
        .unwrap_or(10_000);
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("bench.sqlite3");

    let mut fixture = DemoOrg::Alpha.fixture().expect("fixture");
    fixture.records.extend(generate(extra));
    let total = fixture.records.len();

    let started = Instant::now();
    let store = DemoStore::open(&path).expect("open");
    let provider = store.install(&fixture).expect("seed");
    let seed_time = started.elapsed();

    let started = Instant::now();
    let reopened = DemoStore::open(&path).expect("reopen");
    let warm = reopened.install(&fixture).expect("warm install");
    let warm_open = started.elapsed();
    drop(warm);

    for query in QUERIES {
        provider.search(query, 20).expect("warm-up");
    }
    let mut samples = Vec::with_capacity(QUERIES.len() * ROUNDS);
    let mut hits = 0usize;
    for _ in 0..ROUNDS {
        for query in QUERIES {
            let started = Instant::now();
            hits += provider.search(query, 20).expect("search").len();
            samples.push(started.elapsed());
        }
    }
    samples.sort();
    let pct = |p: f64| samples[((samples.len() as f64 * p).ceil() as usize).saturating_sub(1)];

    println!("CRM Desktop search benchmark");
    println!(
        "  build:        {}",
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        }
    );
    println!(
        "  os/arch:      {} {}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!("  cpu:          {}", cpu_name());
    println!(
        "  logical cpus: {}",
        std::thread::available_parallelism().map_or(0, |n| n.get())
    );
    println!("  records:      {total} ({extra} generated)");
    println!("  seed:         {}", ms(seed_time));
    println!(
        "  warm open:    {} (open + migrate check + metadata check)",
        ms(warm_open)
    );
    println!(
        "  samples:      {} ({} queries x {ROUNDS} rounds, limit 20)",
        samples.len(),
        QUERIES.len()
    );
    println!("  avg hits:     {:.1}", hits as f64 / samples.len() as f64);
    println!("  p50:          {}", ms(pct(0.50)));
    println!("  p95:          {}", ms(pct(0.95)));
    println!("  p99:          {}", ms(pct(0.99)));
    println!("  max:          {}", ms(*samples.last().unwrap()));
    let target = Duration::from_millis(100);
    println!(
        "  target p95 < 100 ms: {}",
        if pct(0.95) < target { "met" } else { "NOT met" }
    );
}

fn ms(duration: Duration) -> String {
    format!("{:.2} ms", duration.as_secs_f64() * 1000.0)
}

fn cpu_name() -> String {
    std::env::var("PROCESSOR_IDENTIFIER")
        .unwrap_or_else(|_| "unknown (set PROCESSOR_IDENTIFIER)".into())
}

/// Deterministic synthetic accounts, contacts, and opportunities.
fn generate(count: usize) -> Vec<RecordFixture> {
    const FIRST: &[&str] = &[
        "Avery", "Blake", "Casey", "Devon", "Emery", "Finley", "Harper", "Jules", "Kai", "Logan",
        "Morgan", "Noel", "Parker", "Quinn", "Reese", "Rowan", "Sage", "Taylor",
    ];
    const LAST: &[&str] = &[
        "Abbott", "Barnes", "Choi", "Diaz", "Ellis", "Fischer", "Garcia", "Haddad", "Ito",
        "Jensen", "Kowalski", "Larsen", "Mendes", "Nakamura", "Okoye", "Petrov", "Quiroga",
        "Rossi", "Singh", "Vance",
    ];
    const ROOTS: &[&str] = &[
        "Kestrel", "Quartz", "Orbit", "Granite", "Juniper", "Meridian", "Harbor", "Ember", "Atlas",
        "Cobalt", "Willow", "Sierra", "Beacon", "Falcon", "Tidal", "Vertex",
    ];
    const KINDS: &[&str] = &[
        "Systems",
        "Labs",
        "Foods",
        "Health",
        "Logistics",
        "Energy",
        "Media",
        "Works",
    ];
    const STAGES: &[&str] = &["Discovery", "Proposal", "Closed Won", "Closed Lost"];

    let mut records = Vec::with_capacity(count);
    let accounts = count / 4;
    for i in 0..count {
        let account_ix = i % accounts.max(1);
        let account_id = format!("001X{account_ix:011}");
        let account_name = format!(
            "{} {} {}",
            ROOTS[account_ix % ROOTS.len()],
            KINDS[(account_ix / ROOTS.len()) % KINDS.len()],
            account_ix
        );
        let (object, id, fields) = if i < accounts {
            (
                "Account",
                account_id,
                json!({ "Name": account_name, "BillingCity": "Springfield" }),
            )
        } else if i % 2 == 0 {
            let name = format!(
                "{} {}",
                FIRST[i % FIRST.len()],
                LAST[(i / FIRST.len()) % LAST.len()]
            );
            (
                "Contact",
                format!("003X{i:011}"),
                json!({ "Name": name, "AccountId": account_id, "Title": "Operations Manager" }),
            )
        } else {
            (
                "Opportunity",
                format!("006X{i:011}"),
                json!({
                    "Name": format!("{account_name} — Pilot {i}"), "AccountId": account_id,
                    "StageName": STAGES[i % STAGES.len()], "Amount": 10_000 + (i as i64 % 500) * 1_000,
                    "CloseDate": format!("@+{}", i % 120), "NextStep": "Renewal call"
                }),
            )
        };
        records.push(RecordFixture {
            object: object.into(),
            id: id.into(),
            modified: Some(format!("-{}h", i % 2000)),
            fields: serde_json::from_value(fields).expect("fields"),
        });
    }
    records
}

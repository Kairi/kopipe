//! Run with `cargo run --release -p kopipe-store --example history_bench`.
//! Uses a temporary WAL database and the same queries as the popup and CLI.
use kopipe_core::{HistoryQuery, NewHistoryEntry};
use kopipe_store::{Store, search_active_history};
use std::time::Instant;

fn measure(rows: usize, label: &str, mut run: impl FnMut() -> anyhow::Result<usize>) -> anyhow::Result<()> {
    let count = run()?;
    let mut times = [0.; 5];
    for ms in &mut times {
        let start = Instant::now();
        assert_eq!(run()?, count);
        *ms = start.elapsed().as_secs_f64() * 1000.;
    }
    times.sort_by(f64::total_cmp);
    println!("{rows:>6} {label:<16} {count:>6} rows  {:>8.3} ms", times[2]);
    Ok(())
}

fn main() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open_in_dir(dir.path())?;
    let mut previous = 0;
    for rows in [1_000, 10_000, 50_000] {
        let start = Instant::now();
        for i in previous..rows {
            let text = match i % 10 {
                0 => format!("定例会議のメモを確認しました。プロジェクトの予定 {i}"),
                1 => format!("https://example.org/review/{i}"),
                _ => format!("Test run {i} finished on linux, macOS and Windows"),
            };
            store.record_history(NewHistoryEntry::text("Editor", "notes", text))?;
        }
        let per_record = start.elapsed().as_secs_f64() * 1_000_000. / (rows - previous) as f64;
        println!("{rows:>6} record {per_record:.2} µs/clip (mean)");
        previous = rows;
        measure(rows, "retention", || store.enforce_retention(rows, 30))?;
        measure(rows, "popup", || Ok(store.popup_history(500)?.len()))?;
        for query in ["no-such-result", "499", "メモ", "run"] {
            measure(rows, query, || Ok(search_active_history(dir.path(), query, true, || false)?.len()))?;
        }
        let query = HistoryQuery { query: "run".into(), limit: 50, ..Default::default() };
        measure(rows, "CLI top 50", || Ok(store.search_history(&query)?.len()))?;
    }
    Ok(())
}

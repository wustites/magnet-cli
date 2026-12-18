//! Micro-benchmark for `search::deduplicate` (run with `cargo bench`).
//!
//! Compares the previous merge-as-you-go algorithm, which sorted sources and
//! rebuilt the magnet URL on every merge, against the current deferred
//! version, which refreshes each merged row once at the end. It also asserts
//! the two produce identical output: same first-seen title priority, same
//! unioned and sorted sources/trackers, same max seeders/leechers.
use magnet_cli::model::Torrent;
use magnet_cli::search::deduplicate;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// The pre-optimization algorithm, kept here only for comparison.
fn legacy_deduplicate(rows: Vec<Torrent>) -> Vec<Torrent> {
    let mut results: Vec<Torrent> = Vec::new();
    let mut hashes = HashMap::<String, usize>::new();
    for row in rows {
        if let Some(index) = row.info_hash.as_ref().and_then(|hash| hashes.get(hash)) {
            let existing = &mut results[*index];
            existing.seeders = existing.seeders.max(row.seeders);
            existing.leechers = existing.leechers.max(row.leechers);
            existing.size = existing.size.or(row.size);
            existing.published_at = existing.published_at.or(row.published_at);
            existing.detail_url = existing.detail_url.take().or(row.detail_url);
            existing.sources.extend(row.sources);
            existing.sources.sort();
            existing.sources.dedup();
            existing.trackers.extend(row.trackers);
            existing.refresh_magnet();
        } else {
            if let Some(hash) = &row.info_hash {
                hashes.insert(hash.clone(), results.len());
            }
            results.push(row);
        }
    }
    results
}

fn generate(distinct: usize, repeats: usize) -> Vec<Torrent> {
    let mut rows = Vec::with_capacity(distinct * repeats);
    for repeat in 0..repeats {
        for index in 0..distinct {
            let hash = format!("{index:040x}");
            rows.push(Torrent {
                // Distinct per repeat so only the first copy's title survives.
                title: format!("Ubuntu {index} copy {repeat}"),
                info_hash: Some(hash.clone()),
                magnet: Some(format!("magnet:?xt=urn:btih:{hash}")),
                seeders: Some((index + repeat) as u32),
                leechers: Some(repeat as u32),
                sources: vec![format!("src{repeat}")],
                trackers: vec![format!("udp://tracker{repeat}.example/announce")],
                ..Default::default()
            });
        }
    }
    rows
}

fn assert_same(actual: &[Torrent], expected: &[Torrent]) {
    assert_eq!(actual.len(), expected.len());
    for (a, b) in actual.iter().zip(expected) {
        assert_eq!(a.title, b.title);
        assert_eq!(a.info_hash, b.info_hash);
        assert_eq!(a.magnet, b.magnet);
        assert_eq!(a.seeders, b.seeders);
        assert_eq!(a.leechers, b.leechers);
        assert_eq!(a.size, b.size);
        assert_eq!(a.published_at, b.published_at);
        assert_eq!(a.sources, b.sources);
        assert_eq!(a.detail_url, b.detail_url);
        assert_eq!(a.trackers, b.trackers);
    }
}

fn time_it<F>(rows: &[Torrent], f: F) -> Duration
where
    F: Fn(Vec<Torrent>) -> Vec<Torrent>,
{
    let mut samples = Vec::new();
    for _ in 0..7 {
        let input = rows.to_vec();
        let started = Instant::now();
        let output = f(input);
        samples.push(started.elapsed());
        std::hint::black_box(output);
    }
    samples.sort();
    samples[samples.len() / 2]
}

fn main() {
    let rows = generate(6_000, 10);
    assert_same(
        &deduplicate(rows.clone()),
        &legacy_deduplicate(rows.clone()),
    );
    let legacy = time_it(&rows, legacy_deduplicate);
    let current = time_it(&rows, deduplicate);
    println!(
        "dedup {} rows: legacy per-merge refresh = {:?}, deferred refresh = {:?}",
        rows.len(),
        legacy,
        current
    );
}

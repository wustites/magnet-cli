use crate::{
    model::{Torrent, matches_query},
    providers::{Provider, ProviderErrorKind, ProviderOutcome},
};
use futures::{StreamExt, stream};
use std::{collections::HashMap, time::Duration};

/// How long past a provider's effective deadline the scheduler waits for a
/// cooperative provider to return its (possibly partial) outcome before
/// cancelling it. Built-in providers race each page against the deadline and
/// return promptly; this grace only bounds providers that ignore it.
const BACKSTOP_GRACE: Duration = Duration::from_millis(250);

/// Aggregated output and provider diagnostics from a search.
pub struct SearchReport {
    /// Normalized and deduplicated search results.
    pub results: Vec<Torrent>,
    /// Safe-to-display provider warnings.
    pub warnings: Vec<String>,
    /// Number of providers that returned a valid response. A provider whose
    /// later pagination page failed still counts, because earlier pages were
    /// returned; the failure is reported in `warnings`.
    pub successes: usize,
    /// Whether every failure was caused by transport or timeout errors.
    pub network_only: bool,
    /// Per-provider counters, in provider configuration order.
    pub provider_stats: Vec<ProviderStat>,
}

/// Raw, invalid, and title-unmatched row counts for one provider.
#[derive(Clone, Debug)]
pub struct ProviderStat {
    /// Provider name, as in diagnostics.
    pub name: String,
    /// Time from when the provider started (after any queue wait) until its
    /// outcome was collected. Zero for a provider never started because the
    /// overall deadline had already passed.
    pub elapsed: Duration,
    /// Rows the provider returned before normalization and title filtering.
    pub raw: usize,
    /// Rows dropped because their hash/magnet failed normalization.
    pub invalid: usize,
    /// Rows dropped because their title did not mention every query term.
    pub unmatched: usize,
    /// Rows kept for aggregation (`raw - invalid - unmatched`).
    pub kept: usize,
    /// Whether earlier pagination pages were kept after a later page failed.
    pub partial: bool,
    /// Sanitized failure message when the provider returned no usable
    /// response (timeout, HTTP error, parse failure, or deadline).
    pub error: Option<String>,
}

/// Controls provider scheduling and pagination.
#[derive(Clone, Copy, Debug)]
pub struct SearchOptions {
    /// Timeout applied separately to each provider, covering all its pages.
    pub provider_timeout: Duration,
    /// Maximum number of provider searches polled concurrently.
    pub concurrency: usize,
    /// Optional deadline for the search phase: queued providers and in-flight
    /// provider requests, including pagination. It does not bound local
    /// aggregation, snapshot writing, or output after providers respond. A
    /// provider whose later page is still in flight at the deadline returns
    /// the pages already fetched.
    pub deadline: Option<Duration>,
    /// Pages requested from providers with pagination support.
    pub pages: u16,
    /// Drop results whose title does not contain every query term.
    pub title_filter: bool,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            provider_timeout: Duration::from_secs(15),
            concurrency: 8,
            deadline: None,
            pages: 1,
            title_filter: true,
        }
    }
}

/// Searches with the historical defaults except for the supplied provider timeout.
pub async fn search(
    providers: &[Box<dyn Provider>],
    query: &str,
    timeout: Duration,
) -> SearchReport {
    search_with_options(
        providers,
        query,
        SearchOptions {
            provider_timeout: timeout,
            ..SearchOptions::default()
        },
    )
    .await
}

enum Completion {
    Outcome(ProviderOutcome),
    /// The provider ignored its deadline until the scheduler backstop fired.
    TimedOut,
    /// The overall deadline passed while this provider was still queued.
    DeadlineExceeded,
}

struct Response {
    index: usize,
    name: String,
    elapsed: Duration,
    /// Whether the overall deadline, rather than the provider timeout, was
    /// the binding constraint for this provider.
    deadline_binding: bool,
    completion: Completion,
}

async fn run_provider(
    index: usize,
    provider: &dyn Provider,
    query: &str,
    options: SearchOptions,
    overall_deadline: Option<tokio::time::Instant>,
) -> Response {
    let name = provider.name().to_owned();
    if overall_deadline.is_some_and(|deadline| tokio::time::Instant::now() >= deadline) {
        return Response {
            index,
            name,
            elapsed: Duration::ZERO,
            deadline_binding: true,
            completion: Completion::DeadlineExceeded,
        };
    }
    let started = tokio::time::Instant::now();
    let provider_deadline = started + options.provider_timeout;
    let effective = overall_deadline.map_or(provider_deadline, |deadline| {
        deadline.min(provider_deadline)
    });
    let deadline_binding = overall_deadline.is_some_and(|deadline| deadline <= provider_deadline);
    let outcome = provider.search_pages_outcome(query, options.pages.max(1), Some(effective));
    match tokio::time::timeout_at(effective + BACKSTOP_GRACE, outcome).await {
        Ok(outcome) => Response {
            index,
            name,
            elapsed: started.elapsed(),
            deadline_binding,
            completion: Completion::Outcome(outcome),
        },
        Err(_) => Response {
            index,
            name,
            elapsed: started.elapsed(),
            deadline_binding,
            completion: Completion::TimedOut,
        },
    }
}

/// Searches providers concurrently with explicit scheduling options.
pub async fn search_with_options(
    providers: &[Box<dyn Provider>],
    query: &str,
    options: SearchOptions,
) -> SearchReport {
    let overall_deadline = options
        .deadline
        .map(|after| tokio::time::Instant::now() + after);
    let pending = stream::iter(providers.iter().enumerate().map(|(index, provider)| {
        let deadline = overall_deadline;
        async move { run_provider(index, &**provider, query, options, deadline).await }
    }))
    .buffer_unordered(options.concurrency.max(1));
    let mut responses: Vec<Response> = pending.collect().await;
    // Preserve provider order so completion timing never changes the chosen title.
    responses.sort_by_key(|response| response.index);
    let mut report = SearchReport {
        results: vec![],
        warnings: vec![],
        successes: 0,
        network_only: true,
        provider_stats: Vec::with_capacity(providers.len()),
    };
    for response in responses {
        let Response {
            name,
            elapsed,
            deadline_binding,
            completion,
            ..
        } = response;
        let mut stat = ProviderStat {
            name: name.clone(),
            elapsed,
            raw: 0,
            invalid: 0,
            unmatched: 0,
            kept: 0,
            partial: false,
            error: None,
        };
        match completion {
            Completion::Outcome(outcome) => {
                let ProviderOutcome {
                    results,
                    warnings,
                    error,
                } = outcome;
                // Partial pagination: earlier pages are usable results, and
                // the failed page is named in a warning rather than costing
                // the whole provider.
                for warning in &warnings {
                    report.warnings.push(format!("{name}: {warning}"));
                }
                match error {
                    Some(error) => {
                        report.network_only &= error.network;
                        let message =
                            if error.kind == ProviderErrorKind::Timeout && deadline_binding {
                                "total search deadline exceeded".to_string()
                            } else {
                                error.message.clone()
                            };
                        report.warnings.push(format!("{name}: {message}"));
                        stat.error = Some(message);
                    }
                    None => {
                        report.successes += 1;
                        stat.partial = !warnings.is_empty();
                        stat.raw = results.len();
                        for mut row in results {
                            if row.normalize().is_err() {
                                stat.invalid += 1;
                                continue;
                            }
                            // Upstream indexes pad a query they cannot match with their
                            // most popular rows, so keep only rows that mention every
                            // term. Counting them keeps the drop from being silent.
                            if options.title_filter && !matches_query(&row.title, query) {
                                stat.unmatched += 1;
                                continue;
                            }
                            stat.kept += 1;
                            report.results.push(row);
                        }
                        if stat.invalid > 0 {
                            report.warnings.push(format!(
                                "{name}: skipped {} invalid result(s)",
                                stat.invalid
                            ));
                        }
                        if stat.unmatched > 0 {
                            report.warnings.push(format!(
                                "{name}: dropped {} result(s) that do not match the query",
                                stat.unmatched
                            ));
                        }
                    }
                }
            }
            Completion::TimedOut => {
                let message = if deadline_binding {
                    "total search deadline exceeded"
                } else {
                    "request timed out"
                };
                report.warnings.push(format!("{name}: {message}"));
                stat.error = Some(message.into());
            }
            Completion::DeadlineExceeded => {
                report
                    .warnings
                    .push(format!("{name}: total search deadline exceeded"));
                stat.error = Some("total search deadline exceeded".into());
            }
        }
        report.provider_stats.push(stat);
    }
    report.results = deduplicate(report.results);
    report
}

/// Merges rows that share a normalized BTIH while preserving provider priority.
pub fn deduplicate(rows: Vec<Torrent>) -> Vec<Torrent> {
    let mut results: Vec<Torrent> = Vec::new();
    let mut hashes = HashMap::<String, usize>::new();
    // Rebuilding a magnet parses and re-encodes a URL, so defer it to one
    // refresh per merged row at the end instead of on every merge; the final
    // sources/trackers/magnet are identical because merging only unions them.
    let mut merged: Vec<bool> = Vec::new();
    for row in rows {
        if let Some(index) = row.info_hash.as_ref().and_then(|hash| hashes.get(hash)) {
            let existing = &mut results[*index];
            existing.seeders = existing.seeders.max(row.seeders);
            existing.leechers = existing.leechers.max(row.leechers);
            existing.size = existing.size.or(row.size);
            existing.published_at = existing.published_at.or(row.published_at);
            existing.detail_url = existing.detail_url.take().or(row.detail_url);
            existing.sources.extend(row.sources);
            existing.trackers.extend(row.trackers);
            merged[*index] = true;
        } else {
            if let Some(hash) = &row.info_hash {
                hashes.insert(hash.clone(), results.len());
            }
            merged.push(false);
            results.push(row);
        }
    }
    for (row, was_merged) in results.iter_mut().zip(merged) {
        if was_merged {
            row.sources.sort();
            row.sources.dedup();
            row.refresh_magnet();
        }
    }
    results
}

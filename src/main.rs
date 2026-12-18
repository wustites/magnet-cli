use anyhow::{Context, Result};
use clap::Parser;
use futures::StreamExt;
use magnet_cli::{
    cache,
    cli::{Cli, Command, Sort},
    model::{Torrent, normalize_hash},
    providers::{self, HttpProvider, Provider, ProviderError, ProviderErrorKind},
    search,
};
use std::{
    io::{self, Write},
    process::ExitCode,
    time::Duration,
};

#[tokio::main]
async fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => {
            let code = if error.use_stderr() { 3 } else { 0 };
            let _ = error.print();
            return ExitCode::from(code);
        }
    };
    match run(cli).await {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            if error
                .downcast_ref::<io::Error>()
                .is_some_and(|e| e.kind() == io::ErrorKind::BrokenPipe)
            {
                return ExitCode::SUCCESS;
            }
            eprintln!("magnet: {error:#}");
            ExitCode::from(2)
        }
    }
}
fn invalid(message: &str) -> Result<u8> {
    eprintln!("magnet: {message}");
    Ok(3)
}
fn doctor_status(error: &ProviderError) -> &'static str {
    match error.kind {
        ProviderErrorKind::Timeout => "timeout",
        ProviderErrorKind::Http => {
            let detail = error.message.strip_prefix("HTTP ").unwrap_or_default();
            if detail.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                "http_error"
            } else {
                "network_error"
            }
        }
        ProviderErrorKind::Parse => "parse_error",
    }
}
fn clean(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

async fn run(cli: Cli) -> Result<u8> {
    let path = cli.cache.unwrap_or_else(cache::default_path);
    let mut out = io::BufWriter::new(io::stdout());
    match cli.command {
        Command::Resolve {
            infohash,
            name,
            tracker,
            json,
        } => {
            let hash = match normalize_hash(&infohash) {
                Ok(hash) => hash,
                Err(e) => return invalid(&e.to_string()),
            };
            let mut row = Torrent {
                title: name,
                info_hash: Some(hash),
                trackers: tracker,
                ..Default::default()
            };
            row.normalize()?;
            if json {
                serde_json::to_writer(&mut out, &row)?;
                writeln!(out)?;
            } else {
                writeln!(out, "{}", row.magnet.unwrap())?;
            }
        }
        Command::Get { id, json } => {
            let rows = cache::read(&path)?;
            let Some(row) = rows.iter().find(|r| r.id as u64 == id) else {
                eprintln!("magnet: ID not found in last search");
                return Ok(1);
            };
            if json {
                serde_json::to_writer(&mut out, row)?;
                writeln!(out)?;
            } else if let Some(magnet) = &row.magnet {
                writeln!(out, "{magnet}")?;
            } else {
                eprintln!("magnet: result has no BTIH/magnet; inspect its detail_url with --json");
                return Ok(1);
            }
        }
        Command::Providers { json } => {
            let configs = match providers::configuration(cli.config.as_deref()) {
                Ok(c) => c,
                Err(e) => return invalid(&e.to_string()),
            };
            let rows: Vec<_> = configs
                .iter()
                .map(|c| serde_json::json!({"name": c.name, "kind": c.kind, "default_search": c.default_search}))
                .collect();
            if json {
                serde_json::to_writer(&mut out, &rows)?;
                writeln!(out)?;
            } else {
                for row in rows {
                    writeln!(
                        out,
                        "{}\t{}",
                        row["name"].as_str().unwrap(),
                        row["kind"].as_str().unwrap()
                    )?;
                }
            }
        }
        Command::Doctor(args) => {
            if args.query.trim().is_empty() {
                return invalid("query must not be empty");
            }
            let mut configs = match providers::configuration(cli.config.as_deref()) {
                Ok(c) => c,
                Err(e) => return invalid(&e.to_string()),
            };
            for source in &args.source {
                if !configs.iter().any(|c| &c.name == source) {
                    return invalid(&format!("unknown source: {source}"));
                }
            }
            if !args.source.is_empty() {
                configs.retain(|c| args.source.contains(&c.name));
            }
            let kinds: Vec<String> = configs
                .iter()
                .map(|c| {
                    serde_json::to_value(&c.kind)
                        .ok()
                        .and_then(|value| value.as_str().map(str::to_owned))
                        .unwrap_or_default()
                })
                .collect();
            let timeout = Duration::from_secs(args.timeout);
            let client = reqwest::Client::builder()
                .timeout(timeout)
                .connect_timeout(timeout.min(Duration::from_secs(10)))
                .user_agent(concat!("magnet-cli/", env!("CARGO_PKG_VERSION")))
                .build()?;
            let checked: Vec<Box<dyn Provider>> = configs
                .into_iter()
                .map(|config| {
                    Box::new(HttpProvider {
                        config,
                        client: client.clone(),
                    }) as Box<dyn Provider>
                })
                .collect();
            let query = &args.query;
            let mut pending = futures::stream::iter(checked.iter().enumerate().map(
                |(index, provider)| async move {
                    let started = tokio::time::Instant::now();
                    let deadline = started + timeout;
                    let result = tokio::time::timeout_at(
                        deadline,
                        provider.search_pages_outcome(query, 1, Some(deadline)),
                    )
                    .await;
                    let (status, results, message) = match result {
                        Err(_) => ("timeout", None, Some("request timed out".to_string())),
                        Ok(outcome) => match outcome.error {
                            Some(error) => (doctor_status(&error), None, Some(error.message)),
                            None if outcome.results.is_empty() => ("empty", Some(0), None),
                            None => {
                                let count = outcome.results.len();
                                ("ok", Some(count), None)
                            }
                        },
                    };
                    let elapsed_ms =
                        u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                    (
                        index,
                        provider.name().to_owned(),
                        status,
                        results,
                        elapsed_ms,
                        message,
                    )
                },
            ))
            .buffer_unordered(8);
            let mut rows: Vec<_> = Vec::new();
            while let Some(row) = pending.next().await {
                rows.push(row);
            }
            rows.sort_by_key(|row| row.0);
            let responded = rows
                .iter()
                .filter(|row| matches!(row.2, "ok" | "empty"))
                .count();
            if args.json {
                // ProviderError messages never contain URLs or credentials,
                // and no endpoint is printed, so secrets cannot leak here.
                let values: Vec<_> = rows
                    .iter()
                    .map(|row| {
                        serde_json::json!({
                            "name": row.1,
                            "kind": kinds[row.0],
                            "status": row.2,
                            "results": row.3,
                            "elapsed_ms": row.4,
                            "message": row.5.as_deref().map(clean),
                        })
                    })
                    .collect();
                serde_json::to_writer(&mut out, &values)?;
                writeln!(out)?;
            } else {
                for row in &rows {
                    writeln!(
                        out,
                        "{}\t{}\t{}\t{}ms{}",
                        row.1,
                        row.2,
                        row.3
                            .map(|count| count.to_string())
                            .unwrap_or_else(|| "-".into()),
                        row.4,
                        row.5
                            .as_ref()
                            .map(|message| format!("\t{}", clean(message)))
                            .unwrap_or_default()
                    )?;
                }
            }
            out.flush()?;
            return Ok(if responded == rows.len() {
                0
            } else if responded > 0 {
                1
            } else if rows
                .iter()
                .all(|row| matches!(row.2, "timeout" | "http_error" | "network_error"))
            {
                4
            } else {
                2
            });
        }
        Command::Search(args) => {
            if args.query.trim().is_empty() {
                return invalid("query must not be empty");
            }
            if args
                .min_size
                .zip(args.max_size)
                .is_some_and(|(min, max)| min > max)
            {
                return invalid("min-size exceeds max-size");
            }
            let mut configs = match providers::configuration(cli.config.as_deref()) {
                Ok(c) => c,
                Err(e) => return invalid(&e.to_string()),
            };
            for source in &args.source {
                if !configs.iter().any(|c| &c.name == source) {
                    return invalid(&format!("unknown source: {source}"));
                }
            }
            configs.retain(|c| {
                if args.source.is_empty() {
                    c.default_search
                } else {
                    args.source.contains(&c.name)
                }
            });
            if configs.is_empty() {
                return invalid("no default search providers; select one with --source");
            }
            let timeout = Duration::from_secs(args.timeout);
            let client = reqwest::Client::builder()
                .timeout(timeout)
                .connect_timeout(timeout.min(Duration::from_secs(10)))
                .user_agent(concat!("magnet-cli/", env!("CARGO_PKG_VERSION")))
                .build()?;
            let providers: Vec<Box<dyn Provider>> = configs
                .into_iter()
                .map(|config| {
                    Box::new(HttpProvider {
                        config,
                        client: client.clone(),
                    }) as Box<dyn Provider>
                })
                .collect();
            let mut report = search::search_with_options(
                &providers,
                &args.query,
                search::SearchOptions {
                    provider_timeout: timeout,
                    concurrency: args.concurrency.into(),
                    deadline: args.deadline.map(Duration::from_secs),
                    pages: args.pages,
                    title_filter: !args.no_title_filter,
                },
            )
            .await;
            for warning in &report.warnings {
                eprintln!("magnet: {warning}");
            }
            if args.stats {
                for stat in &report.provider_stats {
                    match &stat.error {
                        Some(error) => eprintln!(
                            "magnet: stats: {}: {}ms failed: {}",
                            stat.name,
                            stat.elapsed.as_millis(),
                            clean(error)
                        ),
                        None => eprintln!(
                            "magnet: stats: {}: {}ms raw={} invalid={} unmatched={} kept={}{}",
                            stat.name,
                            stat.elapsed.as_millis(),
                            stat.raw,
                            stat.invalid,
                            stat.unmatched,
                            stat.kept,
                            if stat.partial { " (partial)" } else { "" }
                        ),
                    }
                }
            }
            report.results.retain(|r| {
                args.min_seeds
                    .is_none_or(|min| r.seeders.is_some_and(|n| n >= min))
                    && args
                        .min_size
                        .is_none_or(|min| r.size.is_some_and(|n| n >= min))
                    && args
                        .max_size
                        .is_none_or(|max| r.size.is_some_and(|n| n <= max))
                    && (!args.magnet || r.magnet.is_some())
            });
            report.results.sort_by(|a, b| {
                let ordering = match args.sort {
                    Sort::Seeds => b.seeders.cmp(&a.seeders),
                    Sort::Size => b.size.cmp(&a.size),
                    Sort::Date => b.published_at.cmp(&a.published_at),
                    Sort::Title => a.title.cmp(&b.title),
                };
                ordering
                    .then_with(|| a.title.cmp(&b.title))
                    .then_with(|| a.info_hash.cmp(&b.info_hash))
            });
            report.results.truncate(args.limit as usize);
            for (i, row) in report.results.iter_mut().enumerate() {
                row.id = i + 1;
            }
            cache::save(&path, &report.results).context("cannot save search snapshot")?;
            if args.json {
                serde_json::to_writer(&mut out, &report.results)?;
                writeln!(out)?;
            } else if args.jsonl {
                for row in &report.results {
                    serde_json::to_writer(&mut out, row)?;
                    writeln!(out)?;
                }
            } else if args.magnet {
                for row in &report.results {
                    writeln!(out, "{}", row.magnet.as_ref().unwrap())?;
                }
            } else {
                writeln!(
                    out,
                    " ID  SEED      SIZE       AGE      SOURCE          NAME"
                )?;
                for row in &report.results {
                    let age = row
                        .published_at
                        .map(|d| format!("{}d", (chrono::Utc::now() - d).num_days().max(0)))
                        .unwrap_or_else(|| "?".into());
                    writeln!(
                        out,
                        "{:>3}  {:<8}  {:<9}  {:<7}  {:<14}  {}",
                        row.id,
                        row.seeders
                            .map(|n| n.to_string())
                            .unwrap_or_else(|| "?".into()),
                        row.size
                            .map(|n| format!("{:.2} GB", n as f64 / 1e9))
                            .unwrap_or_else(|| "?".into()),
                        age,
                        row.sources.join(","),
                        clean(&row.title)
                    )?;
                }
            }
            out.flush()?;
            return Ok(if report.successes == 0 {
                if report.network_only { 4 } else { 2 }
            } else if report.results.is_empty() {
                1
            } else {
                0
            });
        }
    }
    out.flush()?;
    Ok(0)
}

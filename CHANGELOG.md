# Changelog

All notable changes to this project are documented in this file. The format is
based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and releases
follow [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## Unreleased

### Changed

- Record Trusted Publishing as configured and required on crates.io
  (verified by the 0.4.0 release, old registry secret deleted), correct the
  usage tutorials to five subcommands including `doctor`, and refresh the
  documentation index entries for the keyword library and `--stats`.

## 0.4.0 - 2026-12-18

### Added

- Expand `testdata/search-keywords.csv` into a 188-term keyword library with
  an `expect` column (`results`/`empty`/`either`) across 28 categories (CJK,
  English, numeric/version, person, catalog, anime, movie, tv, music, game,
  book, software, course, documentary, quality, special-character, no-match
  sentinels, and Korean/Russian/Spanish/Arabic scripts) for testing resource
  richness per source, validated offline by `cargo test --test keywords`.
  Add stdlib-only `scripts/test_keywords.py` to run the library live as a
  regression (exact UTF-8 keywords, per-term exit/result/title-match report,
  expectation assertions, and a per-category richness summary on stderr).
- `magnet doctor` probes each configured provider and classifies it as
  `ok`, `empty`, `timeout`, `http_error`, `network_error`, or `parse_error`,
  without printing URLs or credentials. It accepts `--source`, `--query`,
  `--timeout`, and `--json`.
- `search --stats` prints per-provider elapsed time and raw/invalid/
  unmatched/kept counts to stderr; stdout formats are unchanged. Library
  callers get the same data via `SearchReport.provider_stats` and can retain
  partial pagination progress via `Provider::search_pages_outcome` and
  `ProviderOutcome`.

### Changed

- **Breaking:** `ProviderError` gains a `kind` field (`ProviderErrorKind`);
  construct it with `ProviderError::data(..)` or `ProviderError::timeout()`.
- Define `--deadline` as the search-phase limit (queued providers and
  in-flight pagination), excluding local aggregation, snapshot writing, and
  output, and align the CLI help and both language docs with the scheduler.
- Register built-in providers centrally in `BUILTIN_PROVIDERS` instead of
  repeating a `ProviderConfig` literal per source.
- Publish to crates.io with Trusted Publishing (OIDC via
  `rust-lang/crates-io-auth-action`, job environment `publish`) instead of a
  long-lived `CRATES_API_TOKEN` secret; see `RELEASING.md` for the one-time
  crates.io configuration.
- Move the bilingual fzf integration examples to the
  [Agent tool index](https://github.com/ZeroMarker/agent/tree/main/cli-tools/magnet-cli),
  keeping links in the scripting guides.
- Reorganize the documentation: add a `docs/` index, split the provider and
  scripting guides out of the READMEs into dedicated English/Chinese pages, and
  add a bilingual usage tutorial. The root READMEs now link to the new guides
  instead of carrying the full reference.

### Fixed

- Keep pages already fetched when a later pagination page fails (HTTP error,
  parse failure, or timeout) in Torznab, Knaben, Bitsearch, and BtGoogle. The
  kept rows are returned with exit 0 when any remain, and stderr names the
  failed page (`NAME: page N: ...`) instead of discarding the whole provider.
  The overall `--deadline` now also returns pages fetched before it expires.
- Distinguish a real BtGoogle empty-results page (the live
  `No results for ...` / `<div class="empty">` markup) from an unrecognized
  page such as a maintenance notice: only the former is an empty success
  (exit 1 alone); the latter is a parse failure (exit 2 alone) with a warning.
- Rebuild magnets once per merged row at the end of deduplication instead of
  on every merge (60,000-row micro-benchmark: ~153 ms to ~42 ms median, output
  verified identical; see `benches/dedup.rs`).
- Update the dependency lockfile to patched releases (rustls, quinn-proto,
  serde_json, url, webpki-roots and others) clearing the RustSec advisories
  reported by a pre-release `cargo audit`.

## 0.3.0 - 2026-09-28

### Added

- `--no-title-filter` opts out of the local relevance filter for queries whose
  spelling never appears literally in the titles they should match.
- `model::matches_query` exposes the title-match predicate that was previously a
  private APIBay helper, and `SearchOptions::title_filter` lets library callers
  control the behaviour.

### Changed

- **Breaking:** results whose title does not contain every query term are now
  dropped, for every query and every provider rather than only non-ASCII APIBay
  searches. Knaben, Bitsearch, Nyaa, and Sukebei all pad a query they cannot
  match with their most popular rows, so a default aggregate search for `子子西`
  returned 100 rows of which none matched; it now returns 12 rows and all 12
  match. Each drop is reported per provider on stderr, so nothing is lost
  silently. Ordinary queries are unaffected: `ubuntu`, `big buck bunny`,
  `ubuntu 24.04`, `SPY x FAMILY`, `苏畅`, and `1080p` all keep a 100% survival
  rate.
- Enable BtGoogle in default aggregate searches, and archive APIBay from them;
  APIBay remains available through `--source apibay`.
- Document that `default_search` defaults to `true`, which is why an example
  config has to set it to `false` explicitly to exclude a source.

### Fixed

- Update rustls to 0.23.45 for RUSTSEC-2026-0285, where a TLS 1.3 peer could
  send handshake messages at the wrong encryption level and rustls accepted them
  instead of alerting as RFC 8446 section 5.1 requires.
- Keep valid BtGoogle rows when one returned magnet is malformed. A single bad
  row now costs only itself and reports `skipped N invalid result(s)` like every
  other provider, instead of failing the whole source.
- Decode BtGoogle HTML entities in one pass, so `&amp;lt;` no longer collapses to
  `<`, and add the numeric `&` and `/` references that appear inside magnets.
- Find the BtGoogle publication date by value instead of assuming it is the
  second `src` span, so an added or removed tracker label cannot shift it.
- Set `default_search = false` on the APIBay entry in `config.example.toml` and
  add the missing BtGoogle, DMHY, Anime Garden, and Mikan entries, so copying the
  example no longer re-enables a source that default searches exclude.
- Grant the RustSec audit job `checks: write`; `audit-check` reports through a
  check run and could not create one with `contents: read` alone.
- Correct the default provider list, the provider count, the source tree, and
  the "no HTML scraping" claim in both READMEs, and add the missing 0.2.1
  changelog link.

## 0.2.1 - 2026-09-15

### Fixed

- Filter unrelated APIBay fallback rows for non-ASCII/CJK queries and document the provider limitation.

### Added

- Add opt-in DMHY keyword RSS search via `--source dmhy`.
- Add opt-in Anime Garden JSON search via `--source animegarden`.
- Add opt-in Mikan Project keyword RSS search via `--source mikan`.
- Add opt-in BtGoogle HTML search via `--source btgoogle`.

## 0.2.0 - 2026-09-12

### Added

- Optional provider pagination with `search --pages`.
- Built-in APIBay and Bitsearch search providers.
- Configurable provider concurrency and an optional total search deadline.
- Atom feed parsing for configured feed providers.
- A documented Rust 1.88 minimum supported version, Dependabot update automation,
  and RustSec CI.

### Changed

- Provider configuration now rejects `api_key_env` outside Torznab and Bitsearch
  entries, as well as invalid environment variable names.

## 0.1.0 - 2026-09-09

### Added

- Concurrent Nyaa, Knaben, Sukebei, Torznab, and RSS search.
- BTIH normalization, deduplication, tracker merging, filtering, and sorting.
- JSON, JSONL, magnet-only, and human-readable output.
- Atomic last-search snapshots with local `get` and `resolve` commands.

[Unreleased]: https://github.com/wustites/magnet-cli/compare/v0.4.0...HEAD
[0.4.0]: https://github.com/wustites/magnet-cli/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/wustites/magnet-cli/compare/v0.2.1...v0.3.0
[0.2.1]: https://github.com/wustites/magnet-cli/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/wustites/magnet-cli/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/wustites/magnet-cli/releases/tag/v0.1.0

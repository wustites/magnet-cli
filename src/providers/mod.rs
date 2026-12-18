mod animegarden;
mod apibay;
mod bitsearch;
mod btgoogle;
mod feeds;
mod knaben;

use crate::model::Torrent;
use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use futures::StreamExt;
use reqwest::{Client, RequestBuilder};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, future::Future, path::Path};
use url::Url;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
/// Built-in HTTP provider protocols.
pub enum Kind {
    /// Nyaa-compatible RSS search.
    Nyaa,
    /// Sukebei's Nyaa-compatible RSS search.
    Sukebei,
    /// Knaben JSON API.
    Knaben,
    /// APIBay JSON API for The Pirate Bay.
    Apibay,
    /// Bitsearch JSON API.
    Bitsearch,
    /// BtGoogle HTML search endpoint.
    Btgoogle,
    /// DMHY keyword RSS search.
    Dmhy,
    /// Anime Garden full-text JSON search.
    Animegarden,
    /// Mikan Project keyword RSS search.
    Mikan,
    /// Torznab RSS API.
    Torznab,
    /// A fixed RSS or Atom feed filtered locally.
    Rss,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
/// Configuration for one built-in HTTP provider.
pub struct ProviderConfig {
    /// Unique CLI-visible provider name.
    pub name: String,
    /// Wire protocol used by the provider.
    pub kind: Kind,
    /// Feed URL or API endpoint.
    pub url: String,
    /// Environment variable containing a Torznab or Bitsearch API key.
    pub api_key_env: Option<String>,
    #[serde(default = "default_search")]
    /// Whether this provider participates when `--source` is omitted.
    pub default_search: bool,
}
fn default_search() -> bool {
    true
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    providers: Vec<ProviderConfig>,
}

/// One built-in provider in the central registry used by [`configuration`].
struct BuiltinProvider {
    name: &'static str,
    kind: Kind,
    url: &'static str,
    default_search: bool,
}

const BUILTIN_PROVIDERS: &[BuiltinProvider] = &[
    BuiltinProvider {
        name: "nyaa",
        kind: Kind::Nyaa,
        url: "https://nyaa.si/",
        default_search: true,
    },
    BuiltinProvider {
        name: "knaben",
        kind: Kind::Knaben,
        url: "https://api.knaben.org/v1",
        default_search: true,
    },
    BuiltinProvider {
        name: "sukebei",
        kind: Kind::Sukebei,
        url: "https://sukebei.nyaa.si/",
        default_search: true,
    },
    BuiltinProvider {
        name: "apibay",
        kind: Kind::Apibay,
        url: "https://apibay.org/q.php",
        default_search: false,
    },
    BuiltinProvider {
        name: "bitsearch",
        kind: Kind::Bitsearch,
        url: "https://bitsearch.eu/api/v1/search",
        default_search: true,
    },
    BuiltinProvider {
        name: "btgoogle",
        kind: Kind::Btgoogle,
        url: "https://btgoogle.com/partials/search/results",
        default_search: true,
    },
    BuiltinProvider {
        name: "dmhy",
        kind: Kind::Dmhy,
        url: "https://share.dmhy.org/topics/rss/rss.xml",
        default_search: false,
    },
    BuiltinProvider {
        name: "animegarden",
        kind: Kind::Animegarden,
        url: "https://api.animes.garden/resources",
        default_search: false,
    },
    BuiltinProvider {
        name: "mikan",
        kind: Kind::Mikan,
        url: "https://mikanani.me/RSS/Search",
        default_search: false,
    },
];

/// Loads and validates provider configuration, or returns the built-in defaults.
pub fn configuration(path: Option<&Path>) -> Result<Vec<ProviderConfig>> {
    let configs = if let Some(path) = path {
        let contents = std::fs::read_to_string(path).context("cannot read config")?;
        toml::from_str::<Config>(&contents)
            .map_err(|_| anyhow::anyhow!("invalid provider TOML configuration"))?
            .providers
    } else {
        // Central registry of built-in providers. Adding a built-in source is
        // one entry here, plus a `Kind` variant and a dispatch arm in
        // `HttpProvider::search_pages_outcome` only when it speaks a new wire
        // protocol; kinds served by the shared feed reader need neither.
        BUILTIN_PROVIDERS
            .iter()
            .map(|builtin| ProviderConfig {
                name: builtin.name.into(),
                kind: builtin.kind.clone(),
                url: builtin.url.into(),
                api_key_env: None,
                default_search: builtin.default_search,
            })
            .collect()
    };
    let mut names = HashSet::new();
    for config in &configs {
        if config.name.is_empty()
            || !config
                .name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            || !names.insert(&config.name)
        {
            bail!(
                "provider names must be unique and contain only letters, digits, hyphens or underscores"
            );
        }
        let url = Url::parse(&config.url).map_err(|_| anyhow::anyhow!("invalid provider URL"))?;
        if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
            bail!("provider URLs must use HTTP(S)");
        }
        if config.api_key_env.is_some() && !matches!(config.kind, Kind::Torznab | Kind::Bitsearch) {
            bail!("api_key_env is only valid for Torznab or Bitsearch providers");
        }
        if config.api_key_env.as_ref().is_some_and(|name| {
            name.is_empty()
                || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                || name.as_bytes()[0].is_ascii_digit()
        }) {
            bail!("api_key_env must be a valid environment variable name");
        }
    }
    if configs.is_empty() {
        bail!("configure at least one provider");
    }
    Ok(configs)
}

/// Classification of a [`ProviderError`], for exit-code and health reporting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderErrorKind {
    /// The request or provider exceeded its time budget.
    Timeout,
    /// An HTTP status, transport, or connection failure.
    Http,
    /// A response that could not be parsed, or a runtime configuration error
    /// such as a missing API-key environment variable.
    Parse,
}

#[derive(Debug)]
/// A sanitized provider failure suitable for CLI diagnostics.
pub struct ProviderError {
    /// Error text that does not expose request URLs or credentials.
    pub message: String,
    /// Whether this was an HTTP, transport, or timeout-class failure.
    pub network: bool,
    /// Failure classification; see [`ProviderErrorKind`].
    pub kind: ProviderErrorKind,
}
impl ProviderError {
    /// A parse/runtime-config failure with a sanitized message.
    pub fn data(message: &str) -> Self {
        Self {
            message: message.into(),
            network: false,
            kind: ProviderErrorKind::Parse,
        }
    }
    /// A timeout failure.
    pub fn timeout() -> Self {
        Self {
            message: "request timed out".into(),
            network: true,
            kind: ProviderErrorKind::Timeout,
        }
    }
    fn http(error: reqwest::Error) -> Self {
        // Never print request URLs: Torznab URLs may contain API keys.
        if error.is_timeout() {
            return Self::timeout();
        }
        let message = if let Some(status) = error.status() {
            format!("HTTP {status}")
        } else {
            "HTTP transport error".into()
        };
        Self {
            message,
            network: true,
            kind: ProviderErrorKind::Http,
        }
    }
}

/// The result of one provider search, retaining partial pagination progress.
///
/// When a provider fetched at least one page successfully and a later page
/// fails, `results` holds the rows collected so far, `warnings` describes the
/// failed page (without the provider name; the scheduler prefixes it), and
/// `error` is `None`, so the provider still counts as having responded. Only
/// a failure before any page succeeded sets `error`, with empty `results`.
#[derive(Debug)]
pub struct ProviderOutcome {
    /// Rows collected from every successfully fetched page.
    pub results: Vec<Torrent>,
    /// Sanitized partial-failure notes, e.g. `page 2: HTTP 503`.
    pub warnings: Vec<String>,
    /// Set only when no page succeeded.
    pub error: Option<ProviderError>,
}
impl ProviderOutcome {
    /// A search that completed every requested page.
    pub fn complete(results: Vec<Torrent>) -> Self {
        Self {
            results,
            warnings: Vec::new(),
            error: None,
        }
    }
    /// A search that failed before collecting any page.
    pub fn failed(error: ProviderError) -> Self {
        Self {
            results: Vec::new(),
            warnings: Vec::new(),
            error: Some(error),
        }
    }
    /// A search that kept earlier pages after a later page failed.
    pub fn partial(results: Vec<Torrent>, warnings: Vec<String>) -> Self {
        Self {
            results,
            warnings,
            error: None,
        }
    }
}

/// Runs one page fetch, converting a deadline expiry into a timeout error so
/// paginated providers can keep earlier pages instead of being cancelled.
pub(crate) async fn run_page<T, F>(
    deadline: Option<tokio::time::Instant>,
    fetch: F,
) -> Result<T, ProviderError>
where
    F: Future<Output = Result<T, ProviderError>>,
{
    match deadline {
        Some(deadline) => match tokio::time::timeout_at(deadline, fetch).await {
            Ok(result) => result,
            Err(_) => Err(ProviderError::timeout()),
        },
        None => fetch.await,
    }
}

/// Builds the outcome for a failed page of a paginated search: a hard failure
/// when no earlier page succeeded, otherwise the kept rows plus a warning
/// naming the failed page.
pub(crate) fn page_failure(
    results: Vec<Torrent>,
    any_page_succeeded: bool,
    page: u32,
    error: ProviderError,
) -> ProviderOutcome {
    if any_page_succeeded {
        ProviderOutcome::partial(results, vec![format!("page {page}: {}", error.message)])
    } else {
        ProviderOutcome::failed(error)
    }
}

#[async_trait]
/// Asynchronous source of torrent search results.
pub trait Provider: Send + Sync {
    /// Returns the stable provider name used in diagnostics.
    fn name(&self) -> &str;
    /// Executes one logical search.
    async fn search(&self, query: &str) -> Result<Vec<Torrent>, ProviderError>;
    /// Executes a paginated search; basic providers may keep the default behavior.
    async fn search_pages(&self, query: &str, _pages: u16) -> Result<Vec<Torrent>, ProviderError> {
        self.search(query).await
    }
    /// Executes a paginated search that keeps earlier pages when a later page
    /// fails. The default implementation delegates to [`Provider::search_pages`]
    /// and therefore cannot retain partial progress; the scheduler still
    /// enforces `deadline` as a backstop. Built-in HTTP providers override
    /// this and race each page against `deadline` so a timeout mid-pagination
    /// returns a partial outcome instead of discarding fetched pages.
    async fn search_pages_outcome(
        &self,
        query: &str,
        pages: u16,
        _deadline: Option<tokio::time::Instant>,
    ) -> ProviderOutcome {
        match self.search_pages(query, pages).await {
            Ok(results) => ProviderOutcome::complete(results),
            Err(error) => ProviderOutcome::failed(error),
        }
    }
}

/// Built-in provider backed by a shared HTTP client.
pub struct HttpProvider {
    /// Validated provider configuration.
    pub config: ProviderConfig,
    /// HTTP client used for requests.
    pub client: Client,
}
#[async_trait]
impl Provider for HttpProvider {
    fn name(&self) -> &str {
        &self.config.name
    }
    async fn search(&self, query: &str) -> Result<Vec<Torrent>, ProviderError> {
        self.search_pages(query, 1).await
    }
    async fn search_pages(&self, query: &str, pages: u16) -> Result<Vec<Torrent>, ProviderError> {
        // Legacy entry point: partial-progress warnings are dropped here; use
        // `search_pages_outcome` to retain them.
        let outcome = self.search_pages_outcome(query, pages, None).await;
        match outcome.error {
            Some(error) => Err(error),
            None => Ok(outcome.results),
        }
    }
    async fn search_pages_outcome(
        &self,
        query: &str,
        pages: u16,
        deadline: Option<tokio::time::Instant>,
    ) -> ProviderOutcome {
        match self.config.kind {
            Kind::Knaben => knaben::search_outcome(self, query, pages, deadline).await,
            Kind::Apibay => apibay::search_outcome(self, query, deadline).await,
            Kind::Bitsearch => bitsearch::search_outcome(self, query, pages, deadline).await,
            Kind::Btgoogle => btgoogle::search_outcome(self, query, pages, deadline).await,
            Kind::Animegarden => animegarden::search_outcome(self, query, deadline).await,
            _ => feeds::search_outcome(self, query, pages, deadline).await,
        }
    }
}

async fn body(request: RequestBuilder) -> Result<Vec<u8>, ProviderError> {
    const MAX: usize = 8 * 1024 * 1024;
    let response = request
        .send()
        .await
        .map_err(ProviderError::http)?
        .error_for_status()
        .map_err(ProviderError::http)?;
    let mut stream = response.bytes_stream();
    let mut bytes = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(ProviderError::http)?;
        if bytes.len() + chunk.len() > MAX {
            return Err(ProviderError::data("response exceeds 8 MiB"));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(contents: &str) -> anyhow::Result<Vec<ProviderConfig>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("config.toml");
        std::fs::write(&path, contents)?;
        configuration(Some(&path))
    }

    #[test]
    fn validates_provider_specific_api_key_fields() {
        let rss = "[[providers]]\nname='feed'\nkind='rss'\nurl='https://example.org/feed'\napi_key_env='TOKEN'";
        assert!(
            config(rss)
                .err()
                .unwrap()
                .to_string()
                .contains("only valid")
        );

        let invalid_name = "[[providers]]\nname='indexer'\nkind='torznab'\nurl='https://example.org/api'\napi_key_env='1TOKEN'";
        assert!(
            config(invalid_name)
                .err()
                .unwrap()
                .to_string()
                .contains("valid environment variable")
        );
    }
}

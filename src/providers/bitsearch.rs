use super::*;
use crate::model::parse_date;
use serde::Deserialize;

const PAGE_SIZE: u16 = 100;

#[derive(Deserialize)]
struct Response {
    success: bool,
    #[serde(default)]
    results: Vec<Hit>,
    pagination: Option<Pagination>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Hit {
    title: String,
    infohash: String,
    size: Option<u64>,
    seeders: Option<u32>,
    leechers: Option<u32>,
    created_at: Option<String>,
    updated_at: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pagination {
    has_next: bool,
}

pub async fn search_outcome(
    provider: &HttpProvider,
    query: &str,
    pages: u16,
    deadline: Option<tokio::time::Instant>,
) -> ProviderOutcome {
    let api_key = match provider
        .config
        .api_key_env
        .as_ref()
        .map(|name| {
            std::env::var(name)
                .map_err(|_| ProviderError::data("API key environment variable is not set"))
        })
        .transpose()
    {
        Ok(key) => key,
        Err(error) => return ProviderOutcome::failed(error),
    };
    let mut results = Vec::new();
    let mut any_page_succeeded = false;
    for page in 1..=pages.max(1) {
        let fetch = async {
            let mut url = Url::parse(&provider.config.url)
                .map_err(|_| ProviderError::data("invalid Bitsearch URL"))?;
            let retained: Vec<_> = url
                .query_pairs()
                .filter(|(key, _)| {
                    !matches!(key.as_ref(), "q" | "page" | "limit" | "sort" | "order")
                })
                .map(|(key, value)| (key.into_owned(), value.into_owned()))
                .collect();
            url.set_query(None);
            url.query_pairs_mut().extend_pairs(retained);
            url.query_pairs_mut()
                .append_pair("q", query)
                .append_pair("page", &page.to_string())
                .append_pair("limit", &PAGE_SIZE.to_string())
                .append_pair("sort", "seeders")
                .append_pair("order", "desc");
            let mut request = provider.client.get(url);
            if let Some(key) = &api_key {
                request = request.header("x-api-key", key);
            }
            let bytes = body(request).await?;
            let response = parse_response(&bytes)?;
            if !response.success {
                return Err(ProviderError::data("Bitsearch API returned an error"));
            }
            let stop = response.results.is_empty()
                || response
                    .pagination
                    .as_ref()
                    .is_some_and(|value| !value.has_next);
            let rows = response
                .results
                .into_iter()
                .map(|hit| Torrent {
                    title: hit.title,
                    info_hash: Some(hit.infohash),
                    size: hit.size,
                    seeders: hit.seeders,
                    leechers: hit.leechers,
                    published_at: hit
                        .created_at
                        .as_deref()
                        .or(hit.updated_at.as_deref())
                        .and_then(parse_date),
                    sources: vec![provider.config.name.clone()],
                    ..Default::default()
                })
                .collect::<Vec<_>>();
            Ok((rows, stop))
        };
        match run_page(deadline, fetch).await {
            Ok((rows, stop)) => {
                any_page_succeeded = true;
                results.extend(rows);
                if stop {
                    break;
                }
            }
            Err(error) => {
                return page_failure(results, any_page_succeeded, u32::from(page), error);
            }
        }
    }
    ProviderOutcome::complete(results)
}

fn parse_response(bytes: &[u8]) -> Result<Response, ProviderError> {
    serde_json::from_slice(bytes)
        .map_err(|_| ProviderError::data("invalid Bitsearch JSON response"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_documented_and_live_timestamp_fields() {
        let documented = br#"{"success":true,"results":[{"title":"Ubuntu","infohash":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","size":42,"seeders":5,"leechers":1,"createdAt":"2024-01-15T10:30:00Z"}],"pagination":{"hasNext":false}}"#;
        let response = parse_response(documented).unwrap();
        assert!(response.success);
        assert_eq!(response.results[0].seeders, Some(5));
        assert_eq!(
            response.results[0].created_at.as_deref(),
            Some("2024-01-15T10:30:00Z")
        );

        let live = br#"{"success":true,"results":[{"title":"Ubuntu","infohash":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","updatedAt":"2026-09-12T04:31:03.481Z"}],"pagination":{"hasNext":true}}"#;
        let response = parse_response(live).unwrap();
        assert_eq!(
            response.results[0].updated_at.as_deref(),
            Some("2026-09-12T04:31:03.481Z")
        );
        assert!(response.pagination.unwrap().has_next);
    }
}

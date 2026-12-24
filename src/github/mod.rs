mod error;
mod parse;
mod query;
mod search;

use std::collections::HashSet;
use std::time::Duration;

use serde_json::json;

use crate::auth::{TokenKind, is_enterprise_server};
use crate::model::{Pr, Source};
pub use error::ApiError;
use error::{check_response, error_chain};
use parse::{parse_first_pages, parse_next_page, parse_viewer, sso_warning};
use query::{PR_QUERY, VIEWER_QUERY, search_query};

#[derive(Debug, Clone, PartialEq)]
pub struct Org {
    pub login: String,
    /// GitHub's database ID, as the `X-GitHub-SSO` header names orgs.
    pub id: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Viewer {
    pub login: String,
    /// The first page of orgs (up to 100), enough to name orgs in SSO warnings.
    pub orgs: Vec<Org>,
    /// How many orgs the viewer belongs to in total.
    pub org_count: usize,
    /// From `X-OAuth-Scopes`; None when GitHub doesn't send it (fine-grained tokens).
    pub scopes: Option<Vec<String>>,
    pub warnings: Vec<String>,
}

/// The PRs from one fetch, before merging and grouping.
#[derive(Debug, Clone, PartialEq)]
pub struct FetchResult {
    /// Every PR as returned, once per search that found it; `sources` names that search.
    pub prs: Vec<Pr>,
    /// GraphQL partial errors and SSO warnings.
    pub warnings: Vec<String>,
}

/// One page of a search's results.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchPage {
    pub source: Source,
    pub prs: Vec<Pr>,
    /// How many PRs the whole search matches.
    pub total: usize,
    /// Where the next page starts, or None on the last page.
    pub next_cursor: Option<String>,
}

/// Transport-independent view of an HTTP response. Header names are lowercase.
#[derive(Debug, Clone)]
pub struct RawResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl RawResponse {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(header_name, _)| header_name == name)
            .map(|(_, value)| value.as_str())
    }
}

/// Warnings for scopes the search needs but the token lacks. Only OAuth and classic tokens
/// have scopes to check.
pub fn scope_warnings(viewer: &Viewer, kind: TokenKind) -> Vec<String> {
    if !matches!(kind, TokenKind::OAuth | TokenKind::Classic) {
        return Vec::new();
    }
    let Some(scopes) = &viewer.scopes else {
        return Vec::new();
    };
    const REQUIRED_SCOPES: [&str; 2] = ["repo", "read:org"];
    REQUIRED_SCOPES
        .iter()
        .filter(|required| !scopes.iter().any(|scope| scope == *required))
        .map(|missing| format!("token lacks scope: {missing}"))
        .collect()
}

/// Talks to one GitHub server's GraphQL API with one token.
pub struct Client {
    token: String,
    host: String,
    graphql_url: String,
    http: reqwest::blocking::Client,
}

impl Client {
    /// Fails only if the TLS backend can't start (for example, unreadable system
    /// certificates).
    pub fn new(token: String, host: &str) -> Result<Client, ApiError> {
        let http = reqwest::blocking::Client::builder()
            .user_agent("gituppa")
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(|error| ApiError::Network(error_chain(&error)))?;
        Ok(Client {
            token,
            host: host.to_string(),
            graphql_url: graphql_url(host),
            http,
        })
    }

    pub fn viewer(&self) -> Result<Viewer, ApiError> {
        let response = self.post(json!({ "query": VIEWER_QUERY }))?;
        check_response(&response)?;
        parse_viewer(&response)
    }

    /// Runs the four searches: their first pages in one request, then any further pages of
    /// a search with more results. SSO warnings name orgs from the viewer's org list.
    pub fn pull_requests(
        &self,
        viewer: &Viewer,
        team_requests: bool,
    ) -> Result<FetchResult, ApiError> {
        let body = json!({
            "query": PR_QUERY,
            "operationName": "FirstPages",
            "variables": {
                "login": viewer.login,
                "reviewRequested": search_query(Source::ReviewRequested, team_requests),
                "assigned": search_query(Source::Assigned, team_requests),
                "authored": search_query(Source::Authored, team_requests),
                "reviewed": search_query(Source::Reviewed, team_requests),
            }
        });
        let response = self.post(body)?;
        check_response(&response)?;
        let (first_pages, mut warnings) = parse_first_pages(&response.body)?;
        warnings.extend(sso_warning(&response, &viewer.orgs, &self.host));

        let mut prs = Vec::new();
        for first_page in first_pages {
            let source = first_page.source;
            let query = search_query(source, team_requests);
            let search = search::read_all(first_page, |cursor| {
                self.next_page(&viewer.login, &query, source, cursor)
            })?;
            prs.extend(search.prs);
            warnings.extend(search.warnings);
        }
        Ok(FetchResult {
            prs,
            warnings: without_repeats(warnings),
        })
    }

    /// The page after `cursor` of the search `query`, its PRs tagged with `source`.
    fn next_page(
        &self,
        login: &str,
        query: &str,
        source: Source,
        cursor: &str,
    ) -> Result<(SearchPage, Vec<String>), ApiError> {
        let body = json!({
            "query": PR_QUERY,
            "operationName": "NextPage",
            "variables": { "login": login, "search": query, "after": cursor }
        });
        let response = self.post(body)?;
        check_response(&response)?;
        parse_next_page(&response.body, source)
    }

    /// Sends a GraphQL request and returns the response whatever its status.
    fn post(&self, body: serde_json::Value) -> Result<RawResponse, ApiError> {
        let response = self
            .http
            .post(&self.graphql_url)
            .bearer_auth(&self.token)
            .json(&body)
            .send()
            .map_err(|error| ApiError::Network(error_chain(&error)))?;
        let status = response.status().as_u16();
        let headers = response
            .headers()
            .iter()
            .map(|(name, value)| {
                (
                    name.as_str().to_lowercase(),
                    value.to_str().unwrap_or_default().to_string(),
                )
            })
            .collect();
        let body = response
            .text()
            .map_err(|error| ApiError::Network(error_chain(&error)))?;
        Ok(RawResponse {
            status,
            headers,
            body,
        })
    }
}

/// `warnings` with each one only once, in their first order: every page of a search can
/// repeat the same partial error.
fn without_repeats(mut warnings: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    warnings.retain(|warning| seen.insert(warning.clone()));
    warnings
}

/// Where `host` serves its GraphQL API. GitHub Enterprise Server serves it under `/api`;
/// github.com and GHE.com hosts serve it from an `api.` subdomain.
fn graphql_url(host: &str) -> String {
    if is_enterprise_server(host) {
        format!("https://{host}/api/graphql")
    } else {
        format!("https://api.{host}/graphql")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::viewer;

    mod scope_warnings {
        use super::*;

        #[test]
        fn it_warns_about_a_missing_read_org_scope() {
            // Given
            let viewer = viewer().with_scopes(&["repo"]);

            // When
            let warnings = scope_warnings(&viewer, TokenKind::Classic);

            // Then
            assert_eq!(warnings, vec!["token lacks scope: read:org"]);
        }

        #[test]
        fn it_warns_about_every_missing_scope() {
            // Given
            let viewer = viewer().with_scopes(&[]);

            // When
            let warnings = scope_warnings(&viewer, TokenKind::OAuth);

            // Then
            assert_eq!(
                warnings,
                vec!["token lacks scope: repo", "token lacks scope: read:org"]
            );
        }

        #[test]
        fn it_does_not_check_scopes_of_a_fine_grained_token() {
            // Given (fine-grained tokens have permissions, not scopes)
            let viewer = viewer().with_scopes(&["repo"]);

            // When
            let warnings = scope_warnings(&viewer, TokenKind::FineGrained);

            // Then
            assert!(warnings.is_empty());
        }

        #[test]
        fn it_does_not_warn_without_a_scope_header() {
            // Given
            let viewer = viewer().without_scope_header();

            // When
            let warnings = scope_warnings(&viewer, TokenKind::Classic);

            // Then
            assert!(warnings.is_empty());
        }
    }

    mod repeated_warnings {
        use super::*;

        #[test]
        fn it_keeps_each_warning_once_in_its_first_place() {
            // Given
            let warnings = vec!["a".to_string(), "b".to_string(), "a".to_string()];

            // When
            let kept = without_repeats(warnings);

            // Then
            assert_eq!(kept, vec!["a".to_string(), "b".to_string()]);
        }
    }

    mod api_urls {
        use super::*;

        #[test]
        fn it_finds_the_api_of_github_com() {
            // When
            let url = graphql_url("github.com");

            // Then
            assert_eq!(url, "https://api.github.com/graphql");
        }

        #[test]
        fn it_finds_the_api_of_a_ghe_com_host() {
            // When
            let url = graphql_url("acme.ghe.com");

            // Then
            assert_eq!(url, "https://api.acme.ghe.com/graphql");
        }

        #[test]
        fn it_finds_the_api_of_an_enterprise_server() {
            // When
            let url = graphql_url("github.acme.com");

            // Then
            assert_eq!(url, "https://github.acme.com/api/graphql");
        }
    }
}

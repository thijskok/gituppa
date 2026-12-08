use chrono::{DateTime, Local, Utc};
use std::time::Duration;

use serde::Deserialize;

use super::RawResponse;
use crate::auth::TokenSource;

/// Why a request to GitHub failed.
#[derive(Debug, Clone, PartialEq)]
pub enum ApiError {
    /// GitHub rejected the token (HTTP 401).
    Unauthorized,
    /// The rate limit is used up, until `reset_at` when GitHub says.
    RateLimited { reset_at: Option<DateTime<Utc>> },
    /// GitHub couldn't be reached, with the full error chain.
    Network(String),
    /// Any other non-success status, with GitHub's message when it sent one.
    Http { status: u16, message: String },
    /// GitHub answered, but with errors and no data (for example a failed mutation).
    GraphQl(String),
    /// The response wasn't the JSON GitUppa expects.
    Parse(String),
}

impl ApiError {
    /// What to tell the user. `retry_in` is how soon the next automatic refresh runs.
    pub fn message(&self, source: TokenSource, has_cache: bool, retry_in: Duration) -> String {
        match self {
            ApiError::Unauthorized => match source {
                TokenSource::Env(variable) => format!(
                    "GitHub rejected the token from {variable}. Check or unset the variable."
                ),
                // Demo mode never reaches GitHub, so it can't be rejected.
                TokenSource::Gh | TokenSource::Demo => {
                    "GitHub rejected the token from gh. Run gh auth login again.".to_string()
                }
            },
            ApiError::RateLimited { reset_at } => {
                let mut message = match reset_at {
                    Some(reset) => format!(
                        "Rate limited by GitHub until {}.",
                        reset.with_timezone(&Local).format("%H:%M")
                    ),
                    None => "Rate limited by GitHub.".to_string(),
                };
                if has_cache {
                    message.push_str(" Showing cached data.");
                }
                message
            }
            ApiError::Network(detail) if has_cache => format!(
                "Can't reach GitHub ({detail}). Showing cached data, retrying in {}.",
                short_duration(retry_in)
            ),
            ApiError::Network(detail) => format!(
                "Can't reach GitHub ({detail}). Retrying in {}.",
                short_duration(retry_in)
            ),
            ApiError::Http { status, message } if message.is_empty() => {
                format!("GitHub returned {status}.")
            }
            ApiError::Http { status, message } => format!("GitHub returned {status}: {message}"),
            ApiError::GraphQl(message) => format!("GitHub reported: {message}"),
            ApiError::Parse(detail) => format!("Unexpected response from GitHub: {detail}"),
        }
    }
}

/// The error and all its sources, joined with ": ". reqwest's own message hides the
/// root cause (for example a certificate failure behind a proxy).
pub fn error_chain(error: &dyn std::error::Error) -> String {
    let mut parts = vec![error.to_string()];
    let mut source = error.source();
    while let Some(cause) = source {
        parts.push(cause.to_string());
        source = cause.source();
    }
    parts.join(": ")
}

/// Turns a non-success response into the matching error.
pub fn check_response(response: &RawResponse) -> Result<(), ApiError> {
    let rate_limited = is_rate_limited(response);
    if (200..300).contains(&response.status) && !rate_limited {
        return Ok(());
    }
    if response.status == 401 {
        return Err(ApiError::Unauthorized);
    }
    if rate_limited {
        return Err(ApiError::RateLimited {
            reset_at: rate_limit_reset(response),
        });
    }
    let message = serde_json::from_str::<ErrorBody>(&response.body)
        .map(|error_body| error_body.message)
        .unwrap_or_else(|_| plain_body(&response.body));
    Err(ApiError::Http {
        status: response.status,
        message,
    })
}

/// "45s", "2m" or "24h": the retry interval as it reads in a message.
fn short_duration(duration: Duration) -> String {
    let seconds = duration.as_secs();
    if seconds < 60 {
        return format!("{seconds}s");
    }
    if seconds < 3600 {
        return format!("{}m", seconds / 60);
    }
    format!("{}h", seconds / 3600)
}

/// The value of a header, looked up by its lowercase name.
pub(super) fn header<'a>(response: &'a RawResponse, name: &str) -> Option<&'a str> {
    response
        .headers
        .iter()
        .find(|(header_name, _)| header_name == name)
        .map(|(_, value)| value.as_str())
}

/// Whether the quota is used up and GitHub refused the request for it.
fn is_rate_limited(response: &RawResponse) -> bool {
    let out_of_quota = header(response, "x-ratelimit-remaining") == Some("0");
    // GraphQL reports its rate limit as HTTP 200 with an error of type RATE_LIMITED.
    let graphql_limited = response.body.contains("\"RATE_LIMITED\"");
    out_of_quota && (matches!(response.status, 403 | 429) || graphql_limited)
}

/// When the quota resets, from `X-RateLimit-Reset` (Unix seconds).
fn rate_limit_reset(response: &RawResponse) -> Option<DateTime<Utc>> {
    header(response, "x-ratelimit-reset")
        .and_then(|value| value.parse::<i64>().ok())
        .and_then(|seconds| DateTime::from_timestamp(seconds, 0))
}

/// The JSON body of a GitHub REST-style error.
#[derive(Deserialize)]
struct ErrorBody {
    message: String,
}

/// A non-JSON error body, fit for a one-line message: HTML error pages say nothing useful,
/// and anything else is cut short.
fn plain_body(body: &str) -> String {
    const MAX_CHARS: usize = 120;
    let body = body.trim();
    if body.starts_with('<') {
        return String::new();
    }
    if body.chars().count() <= MAX_CHARS {
        return body.to_string();
    }
    let shortened: String = body.chars().take(MAX_CHARS).collect();
    format!("{shortened}…")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::response;

    /// The default refresh interval.
    const REFRESH_INTERVAL: Duration = Duration::from_secs(120);

    fn rate_limited(status: u16) -> RawResponse {
        response(status).with_header("x-ratelimit-remaining", "0")
    }

    mod classifying_responses {
        use super::*;

        #[test]
        fn it_accepts_a_successful_response() {
            // Given
            let ok = response(200).with_body("{}");

            // When
            let result = check_response(&ok);

            // Then
            assert_eq!(result, Ok(()));
        }

        #[test]
        fn it_treats_a_401_as_unauthorized() {
            // Given
            let rejected = response(401).with_body(r#"{"message":"Bad credentials"}"#);

            // When
            let result = check_response(&rejected);

            // Then
            assert_eq!(result, Err(ApiError::Unauthorized));
        }

        #[test]
        fn it_detects_a_rate_limit_with_its_reset_time() {
            // Given
            let limited = rate_limited(403)
                .with_header("x-ratelimit-reset", "1765000000")
                .with_body(r#"{"message":"API rate limit exceeded"}"#);

            // When
            let result = check_response(&limited);

            // Then
            let reset_at = DateTime::from_timestamp(1765000000, 0);
            assert_eq!(result, Err(ApiError::RateLimited { reset_at }));
        }

        #[test]
        fn it_detects_a_rate_limit_without_a_reset_time() {
            // Given
            let limited = rate_limited(429);

            // When
            let result = check_response(&limited);

            // Then
            assert_eq!(result, Err(ApiError::RateLimited { reset_at: None }));
        }

        #[test]
        fn it_detects_a_graphql_rate_limit_reported_as_a_200() {
            // Given
            let limited = rate_limited(200)
                .with_header("x-ratelimit-reset", "1765000000")
                .with_body(r#"{"data":null,"errors":[{"type":"RATE_LIMITED","message":"API rate limit exceeded"}]}"#);

            // When
            let result = check_response(&limited);

            // Then
            let reset_at = DateTime::from_timestamp(1765000000, 0);
            assert_eq!(result, Err(ApiError::RateLimited { reset_at }));
        }

        #[test]
        fn it_does_not_treat_the_last_allowed_request_as_rate_limited() {
            // Given (the quota hits zero on a request that still succeeded)
            let last_allowed =
                rate_limited(200).with_body(&crate::test_support::fixture("search_ok.json"));

            // When
            let result = check_response(&last_allowed);

            // Then
            assert_eq!(result, Ok(()));
        }

        #[test]
        fn it_reads_the_message_of_any_other_error() {
            // Given
            let forbidden = response(403)
                .with_header("x-ratelimit-remaining", "12")
                .with_body(r#"{"message":"Forbidden thing"}"#);

            // When
            let result = check_response(&forbidden);

            // Then
            assert_eq!(
                result,
                Err(ApiError::Http {
                    status: 403,
                    message: "Forbidden thing".into()
                })
            );
        }

        #[test]
        fn it_uses_a_plain_text_body_as_the_message() {
            // Given
            let bad_gateway = response(502).with_body("Bad gateway");

            // When
            let result = check_response(&bad_gateway);

            // Then
            assert_eq!(
                result,
                Err(ApiError::Http {
                    status: 502,
                    message: "Bad gateway".into()
                })
            );
        }

        #[test]
        fn it_drops_an_html_error_page() {
            // Given
            let unicorn =
                response(502).with_body("<!DOCTYPE html><html><body>Unicorn!</body></html>");

            // When
            let result = check_response(&unicorn);

            // Then
            assert_eq!(
                result,
                Err(ApiError::Http {
                    status: 502,
                    message: String::new()
                })
            );
        }

        #[test]
        fn it_shortens_a_long_plain_text_body() {
            // Given
            let rambling = response(500).with_body(&"x".repeat(500));

            // When
            let message = check_response(&rambling).unwrap_err().message(
                TokenSource::Gh,
                false,
                REFRESH_INTERVAL,
            );

            // Then
            assert!(message.ends_with('…'), "{message}");
            assert!(message.chars().count() < 160, "{message}");
        }
    }

    mod messages {
        use super::*;

        fn message_for(error: ApiError, has_cache: bool) -> String {
            error.message(TokenSource::Gh, has_cache, REFRESH_INTERVAL)
        }

        fn reset_time() -> DateTime<Utc> {
            DateTime::from_timestamp(1765000000, 0).unwrap()
        }

        #[test]
        fn it_tells_you_to_check_the_variable_when_an_env_token_is_rejected() {
            // Given
            let source = TokenSource::Env("GH_TOKEN");

            // When
            let message = ApiError::Unauthorized.message(source, false, REFRESH_INTERVAL);

            // Then
            assert_eq!(
                message,
                "GitHub rejected the token from GH_TOKEN. Check or unset the variable."
            );
        }

        #[test]
        fn it_tells_you_to_log_in_again_when_the_gh_token_is_rejected() {
            // Given
            let error = ApiError::Unauthorized;

            // When
            let message = message_for(error, false);

            // Then
            assert_eq!(
                message,
                "GitHub rejected the token from gh. Run gh auth login again."
            );
        }

        #[test]
        fn it_shows_when_a_rate_limit_resets() {
            // Given
            let error = ApiError::RateLimited {
                reset_at: Some(reset_time()),
            };

            // When
            let message = message_for(error, false);

            // Then
            let local = reset_time().with_timezone(&Local).format("%H:%M");
            assert_eq!(message, format!("Rate limited by GitHub until {local}."));
        }

        #[test]
        fn it_mentions_cached_data_when_rate_limited_with_a_cache() {
            // Given
            let error = ApiError::RateLimited {
                reset_at: Some(reset_time()),
            };

            // When
            let message = message_for(error, true);

            // Then
            let local = reset_time().with_timezone(&Local).format("%H:%M");
            assert_eq!(
                message,
                format!("Rate limited by GitHub until {local}. Showing cached data.")
            );
        }

        #[test]
        fn it_says_rate_limited_without_a_reset_time() {
            // Given
            let error = ApiError::RateLimited { reset_at: None };

            // When
            let message = message_for(error, false);

            // Then
            assert_eq!(message, "Rate limited by GitHub.");
        }

        #[test]
        fn it_shows_the_network_error_and_when_it_retries() {
            // Given
            let error = ApiError::Network("invalid peer certificate: UnknownIssuer".into());

            // When
            let message = message_for(error, false);

            // Then
            assert_eq!(
                message,
                "Can't reach GitHub (invalid peer certificate: UnknownIssuer). Retrying in 2m."
            );
        }

        #[test]
        fn it_mentions_cached_data_when_offline_with_a_cache() {
            // Given
            let error = ApiError::Network("dns".into());

            // When
            let message = message_for(error, true);

            // Then
            assert_eq!(
                message,
                "Can't reach GitHub (dns). Showing cached data, retrying in 2m."
            );
        }

        #[test]
        fn it_shows_a_retry_time_under_a_minute_in_seconds() {
            // Given
            let error = ApiError::Network("dns".into());

            // When
            let message = error.message(TokenSource::Gh, false, Duration::from_secs(45));

            // Then
            assert_eq!(message, "Can't reach GitHub (dns). Retrying in 45s.");
        }

        #[test]
        fn it_shows_a_retry_time_of_hours_in_hours() {
            // Given
            let error = ApiError::Network("dns".into());

            // When
            let message = error.message(TokenSource::Gh, false, Duration::from_secs(86_400));

            // Then
            assert_eq!(message, "Can't reach GitHub (dns). Retrying in 24h.");
        }

        #[test]
        fn it_shows_the_status_and_message_of_an_http_error() {
            // Given
            let error = ApiError::Http {
                status: 502,
                message: "Bad gateway".into(),
            };

            // When
            let message = message_for(error, false);

            // Then
            assert_eq!(message, "GitHub returned 502: Bad gateway");
        }

        #[test]
        fn it_shows_only_the_status_of_an_http_error_without_a_message() {
            // Given
            let error = ApiError::Http {
                status: 502,
                message: String::new(),
            };

            // When
            let message = message_for(error, false);

            // Then
            assert_eq!(message, "GitHub returned 502.");
        }

        #[test]
        fn it_shows_what_github_reported_for_a_graphql_error() {
            // Given
            let error = ApiError::GraphQl("Pull request is not mergeable".into());

            // When
            let message = message_for(error, false);

            // Then
            assert_eq!(message, "GitHub reported: Pull request is not mergeable");
        }

        #[test]
        fn it_shows_an_unexpected_response() {
            // Given
            let error = ApiError::Parse("missing field".into());

            // When
            let message = message_for(error, false);

            // Then
            assert_eq!(message, "Unexpected response from GitHub: missing field");
        }
    }

    mod error_chains {
        use super::*;

        #[derive(Debug)]
        struct SendFailed(std::io::Error);

        impl std::fmt::Display for SendFailed {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, "error sending request")
            }
        }

        impl std::error::Error for SendFailed {
            fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
                Some(&self.0)
            }
        }

        #[test]
        fn it_includes_the_root_cause_of_a_transport_error() {
            // Given
            let error = SendFailed(std::io::Error::other(
                "invalid peer certificate: UnknownIssuer",
            ));

            // When
            let chain = error_chain(&error);

            // Then
            assert_eq!(
                chain,
                "error sending request: invalid peer certificate: UnknownIssuer"
            );
        }
    }
}

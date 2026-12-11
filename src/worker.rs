use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use chrono::{DateTime, Utc};

use crate::auth::{Token, TokenKind};
use crate::cache;
use crate::github::{ApiError, Client, FetchResult, Viewer, scope_warnings};
use crate::grouping::build_sections;
use crate::model::Snapshot;

/// What the UI asks the worker to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    Refresh { team_requests: bool },
}

/// What the worker reports back to the UI.
pub enum Event {
    /// Sent once, when the viewer is first known.
    Viewer(String),
    Snapshot(Snapshot),
    /// The fetch failed; the UI keeps what it shows.
    Failed(ApiError),
}

/// Starts the thread that owns the HTTP client. It handles one request at a time and
/// exits when the request channel closes.
pub fn spawn(token: Token, cache_path: Option<PathBuf>) -> (Sender<Request>, Receiver<Event>) {
    let (request_sender, request_receiver) = mpsc::channel();
    let (event_sender, event_receiver) = mpsc::channel();

    thread::spawn(move || {
        let client = Client::new(token.value.clone(), &token.host);
        let mut viewer = None;
        for Request::Refresh { team_requests } in request_receiver {
            let events = match &client {
                Ok(client) => refresh(
                    client,
                    &mut viewer,
                    token.kind,
                    team_requests,
                    cache_path.as_deref(),
                ),
                // Without a client every refresh fails the same way; keep saying so.
                Err(error) => vec![Event::Failed(error.clone())],
            };
            for event in events {
                if event_sender.send(event).is_err() {
                    return; // The UI is gone.
                }
            }
        }
    });

    (request_sender, event_receiver)
}

/// One refresh. Fetches the viewer first if this run doesn't know it yet (and announces
/// it, so the UI can drop another account's cache), then fetches the PRs.
fn refresh(
    client: &Client,
    viewer: &mut Option<Viewer>,
    kind: TokenKind,
    team_requests: bool,
    cache_path: Option<&Path>,
) -> Vec<Event> {
    let mut events = Vec::new();
    let viewer = match viewer {
        Some(known) => known,
        None => match client.viewer() {
            Ok(fetched) => {
                events.push(Event::Viewer(fetched.login.clone()));
                viewer.insert(fetched)
            }
            Err(error) => {
                events.push(Event::Failed(error));
                return events;
            }
        },
    };

    events.push(match client.pull_requests(viewer, team_requests) {
        Ok(fetched) => {
            let snapshot = build_snapshot(viewer, kind, fetched, team_requests, Utc::now());
            Event::Snapshot(save_to_cache(snapshot, cache_path))
        }
        Err(error) => Event::Failed(error),
    });
    events
}

/// Groups a fetch's PRs into a snapshot, with every warning about the token and the fetch.
fn build_snapshot(
    viewer: &Viewer,
    kind: TokenKind,
    fetched: FetchResult,
    team_requests: bool,
    now: DateTime<Utc>,
) -> Snapshot {
    let mut warnings = scope_warnings(viewer, kind);
    warnings.extend(viewer.warnings.iter().cloned());
    warnings.extend(fetched.warnings);
    Snapshot {
        login: viewer.login.clone(),
        org_count: viewer.org_count,
        fetched_at: now,
        team_requests,
        sections: build_sections(fetched.prs),
        warnings,
    }
}

/// Writes the snapshot to the cache, adding a warning to it when that fails.
fn save_to_cache(mut snapshot: Snapshot, path: Option<&Path>) -> Snapshot {
    if let Some(path) = path
        && let Err(error) = cache::save(path, &snapshot)
    {
        snapshot
            .warnings
            .push(format!("Couldn't write cache: {error}"));
    }
    snapshot
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Group, Pr};
    use crate::test_support::{now, pr, viewer};

    // Tested through build_snapshot: spawn itself needs a live GitHub connection.

    fn fetched(prs: Vec<Pr>, warnings: &[&str]) -> FetchResult {
        FetchResult {
            prs,
            warnings: warnings.iter().map(|warning| warning.to_string()).collect(),
        }
    }

    #[test]
    fn it_builds_a_snapshot_for_the_viewer() {
        // Given
        let viewer = viewer();

        // When
        let snapshot = build_snapshot(&viewer, TokenKind::OAuth, fetched(vec![], &[]), true, now());

        // Then
        assert_eq!(snapshot.login, "tkok");
        assert_eq!(snapshot.org_count, 2);
        assert_eq!(snapshot.fetched_at, now());
        assert!(snapshot.team_requests);
    }

    #[test]
    fn it_groups_the_fetched_prs() {
        // Given
        let found_twice = vec![pr("a").assigned(), pr("a").review_requested()];

        // When
        let snapshot = build_snapshot(
            &viewer(),
            TokenKind::OAuth,
            fetched(found_twice, &[]),
            false,
            now(),
        );

        // Then
        assert_eq!(snapshot.sections.len(), 1);
        assert_eq!(snapshot.sections[0].group, Group::Review);
    }

    #[test]
    fn it_lists_scope_warnings_before_fetch_warnings() {
        // Given
        let viewer = viewer().with_scopes(&["repo"]);

        // When
        let snapshot = build_snapshot(
            &viewer,
            TokenKind::Classic,
            fetched(vec![], &["GitHub: partial"]),
            false,
            now(),
        );

        // Then
        assert_eq!(
            snapshot.warnings,
            vec!["token lacks scope: read:org", "GitHub: partial"]
        );
    }

    #[test]
    fn it_includes_warnings_from_the_viewer_query() {
        // Given
        let viewer = viewer().with_warning("GitHub: orgs hidden");

        // When
        let snapshot = build_snapshot(
            &viewer,
            TokenKind::OAuth,
            fetched(vec![], &[]),
            false,
            now(),
        );

        // Then
        assert_eq!(snapshot.warnings, vec!["GitHub: orgs hidden"]);
    }
}

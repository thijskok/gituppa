//! Demo mode: made-up PRs in place of GitHub, for trying GitUppa and for screenshots.
//!
//! The demo stands in for the worker only. Its PRs are raw, so the real grouping rules
//! sort them and the rest of the app runs as usual.

use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};

use crate::auth::{Token, TokenKind, TokenSource};
use crate::grouping::build_sections;
use crate::model::{Checks, Ci, Mergeable, Pr, ReviewDecision, Snapshot, Source};
use crate::worker::{Event, Request};

const LOGIN: &str = "you";

/// The token demo mode runs with: it is never sent anywhere.
pub fn token() -> Token {
    Token {
        value: String::new(),
        host: "github.com".into(),
        source: TokenSource::Demo,
        kind: TokenKind::OAuth,
        gh_available: false,
    }
}

/// Starts a thread that answers refreshes like the worker does, after a short pause so
/// the loading and refreshing animations show.
pub fn spawn() -> (Sender<Request>, Receiver<Event>) {
    const PAUSE: Duration = Duration::from_millis(1200);
    let (request_sender, request_receiver) = mpsc::channel();
    let (event_sender, event_receiver) = mpsc::channel();

    thread::spawn(move || {
        let mut events = vec![Event::Viewer(LOGIN.to_string())];
        for (refreshes, Request::Refresh { team_requests }) in
            request_receiver.into_iter().enumerate()
        {
            thread::sleep(PAUSE);
            let snapshot = snapshot(refreshes as u32, team_requests, Utc::now());
            events.push(Event::Snapshot(snapshot));
            for event in events.drain(..) {
                if event_sender.send(event).is_err() {
                    return; // The UI is gone.
                }
            }
        }
    });

    (request_sender, event_receiver)
}

/// The demo PRs, grouped as a fetch at `now` would be after `refreshes` earlier
/// refreshes: running CI moves on a check per refresh.
fn snapshot(refreshes: u32, team_requests: bool, now: DateTime<Utc>) -> Snapshot {
    let prs = pull_requests(now)
        .into_iter()
        .map(|pr| run_checks(pr, refreshes))
        .collect();
    Snapshot {
        login: LOGIN.to_string(),
        org_count: 3,
        fetched_at: now,
        team_requests,
        sections: build_sections(prs),
        warnings: Vec::new(),
    }
}

/// Moves a PR's running checks on by `refreshes` steps, passing CI once they're all done.
fn run_checks(mut pr: Pr, refreshes: u32) -> Pr {
    let Some(Checks { done, total }) = pr.checks else {
        return pr;
    };
    let done = (done + refreshes).min(total);
    pr.checks = Some(Checks { done, total });
    if done == total {
        pr.ci = Ci::Success;
    }
    pr
}

/// A dozen PRs that fill every group, with ages relative to `now`.
fn pull_requests(now: DateTime<Utc>) -> Vec<Pr> {
    let ago = |minutes: i64| now - TimeDelta::minutes(minutes);
    vec![
        // MERGE
        Pr {
            review_decision: ReviewDecision::Approved,
            review_count: 2,
            ..pr(
                "fieldnotes/site",
                58,
                "Publish the winter release notes",
                LOGIN,
                ago(15),
            )
        },
        // REVIEW
        Pr {
            sources: vec![Source::ReviewRequested],
            ..pr(
                "orbit/web",
                1932,
                "Add keyboard shortcuts to the command palette",
                "mira",
                ago(25),
            )
        },
        Pr {
            sources: vec![Source::Reviewed],
            head_committed_at: Some(ago(90)),
            my_last_review_at: Some(ago(300)),
            ..pr(
                "acme/billing-api",
                842,
                "Fix idempotency for retries on charge capture",
                "anika",
                ago(90),
            )
        },
        // FIX
        Pr {
            ci: Ci::Failure,
            ..pr(
                "acme/checkout",
                311,
                "Cache tax rates per region",
                LOGIN,
                ago(40),
            )
        },
        Pr {
            review_decision: ReviewDecision::ChangesRequested,
            review_count: 1,
            ..pr(
                "orbit/mobile",
                77,
                "Migrate the settings screen to the new design tokens",
                LOGIN,
                ago(180),
            )
        },
        Pr {
            mergeable: Mergeable::Conflicting,
            review_count: 1,
            ..pr(
                "acme/platform",
                1204,
                "Upgrade the Postgres driver to 3.x",
                LOGIN,
                ago(1500),
            )
        },
        // BUILD
        Pr {
            is_draft: true,
            ci: Ci::Pending,
            checks: Some(Checks { done: 2, total: 5 }),
            ..pr(
                "orbit/web",
                1940,
                "Explore server-side rendering for the dashboard",
                LOGIN,
                ago(10),
            )
        },
        pr(
            "acme/infra",
            96,
            "Rotate staging certificates automatically",
            LOGIN,
            ago(300),
        ),
        // WAITING
        Pr {
            requested_reviewers: vec!["mira".into(), "jonas".into()],
            ..pr(
                "acme/billing-api",
                851,
                "Verify webhook signatures",
                LOGIN,
                ago(60),
            )
        },
        Pr {
            ci: Ci::Pending,
            checks: Some(Checks { done: 4, total: 7 }),
            requested_reviewers: vec!["anika".into()],
            ..pr(
                "orbit/api",
                412,
                "Rate limit the public search endpoint",
                LOGIN,
                ago(20),
            )
        },
        Pr {
            sources: vec![Source::Assigned],
            review_decision: ReviewDecision::ChangesRequested,
            requested_reviewers: vec!["anika".into()],
            review_count: 1,
            ..pr(
                "acme/checkout",
                305,
                "Retry failed card payments once",
                "priya",
                ago(360),
            )
        },
        Pr {
            sources: vec![Source::Reviewed],
            head_committed_at: Some(ago(4000)),
            my_last_review_at: Some(ago(2900)),
            ..pr(
                "fieldnotes/cli",
                23,
                "Read config files from XDG locations",
                "jonas",
                ago(2900),
            )
        },
    ]
}

/// A PR you authored with passing CI, no reviews yet and no conflicts; the list above
/// changes what each demo PR needs.
fn pr(repo: &str, number: u64, title: &str, author: &str, updated_at: DateTime<Utc>) -> Pr {
    let url = format!("https://github.com/{repo}/pull/{number}");
    Pr {
        review_url: format!("{url}/files"),
        checks_url: format!("{url}/checks"),
        url,
        repo: repo.to_string(),
        number,
        title: title.to_string(),
        author: author.to_string(),
        sources: vec![Source::Authored],
        is_draft: false,
        updated_at,
        ci: Ci::Success,
        checks: None,
        review_decision: ReviewDecision::None,
        requested_reviewers: vec![],
        review_count: 0,
        mergeable: Mergeable::Mergeable,
        head_committed_at: Some(updated_at),
        my_last_review_at: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Group, Reason};
    use crate::test_support::now;

    fn placements() -> Vec<(Group, Reason)> {
        snapshot(0, false, now())
            .sections
            .iter()
            .flat_map(|section| {
                section
                    .entries
                    .iter()
                    .map(|entry| (section.group, entry.reason))
            })
            .collect()
    }

    #[test]
    fn it_fills_every_group() {
        // Given
        let all_groups = [
            Group::Merge,
            Group::Review,
            Group::Fix,
            Group::Build,
            Group::Waiting,
        ];

        // When
        let groups: Vec<Group> = snapshot(0, false, now())
            .sections
            .iter()
            .map(|section| section.group)
            .collect();

        // Then
        assert_eq!(groups, all_groups);
    }

    #[test]
    fn it_gives_every_pr_its_own_reason() {
        // Given
        let placements = placements();

        // When
        let mut reasons: Vec<Reason> = placements.iter().map(|(_, reason)| *reason).collect();
        reasons.sort_by_key(|reason| reason.label());
        reasons.dedup();

        // Then
        assert_eq!(reasons.len(), placements.len(), "{placements:?}");
    }

    #[test]
    fn it_uses_the_demo_login_and_the_team_setting() {
        // Given
        let team_requests = true;

        // When
        let snapshot = snapshot(0, team_requests, now());

        // Then
        assert_eq!(snapshot.login, "you");
        assert!(snapshot.team_requests);
    }
}

use std::collections::HashMap;

use crate::model::{Ci, Entry, Group, Mergeable, Pr, Reason, ReviewDecision, Section, Source};

/// Merges, classifies and sorts PRs into the non-empty groups, in display order.
///
/// A PR found by several searches shows once. Each group lists its newest PRs first.
pub fn build_sections(prs: Vec<Pr>) -> Vec<Section> {
    let mut sections: Vec<Section> = group_entries(merge_by_url(prs))
        .into_iter()
        .map(|(group, mut entries)| {
            entries.sort_by_key(|entry| std::cmp::Reverse(entry.pr.updated_at));
            Section { group, entries }
        })
        .collect();
    sections.sort_by_key(|section| section.group);
    sections
}

/// One PR per URL, with the sources of every search that found it, sorted and deduplicated.
fn merge_by_url(prs: Vec<Pr>) -> HashMap<String, Pr> {
    let mut by_url: HashMap<String, Pr> = HashMap::new();
    for pr in prs {
        match by_url.get_mut(&pr.url) {
            Some(existing) => existing.sources.extend(pr.sources),
            None => {
                by_url.insert(pr.url.clone(), pr);
            }
        }
    }
    for pr in by_url.values_mut() {
        pr.sources.sort();
        pr.sources.dedup();
    }
    by_url
}

/// Classifies each PR and collects the entries per group, in no particular order.
fn group_entries(by_url: HashMap<String, Pr>) -> HashMap<Group, Vec<Entry>> {
    let mut groups: HashMap<Group, Vec<Entry>> = HashMap::new();
    for pr in by_url.into_values() {
        let (group, reason) = classify(&pr);
        groups.entry(group).or_default().push(Entry { pr, reason });
    }
    groups
}

/// Decides whose turn it is: the first matching rule wins.
pub fn classify(pr: &Pr) -> (Group, Reason) {
    // Your own PR can carry a team review request (CODEOWNERS); that isn't yours to review.
    let asked_to_review =
        pr.sources.contains(&Source::ReviewRequested) && !pr.sources.contains(&Source::Authored);
    if asked_to_review {
        return (Group::Review, Reason::ReviewRequested);
    }
    if pr.is_mine() {
        return classify_mine(pr);
    }
    if has_new_commits(pr) {
        return (Group::Review, Reason::NewCommits);
    }
    (Group::Waiting, Reason::Reviewed)
}

/// Rules for PRs you authored or are assigned to, in priority order.
fn classify_mine(pr: &Pr) -> (Group, Reason) {
    let approved = pr.review_decision == ReviewDecision::Approved;
    let changes_requested = pr.review_decision == ReviewDecision::ChangesRequested;
    let ci_ok = matches!(pr.ci, Ci::Success | Ci::None);
    let review_pending = pr.pending_review_requests > 0;

    if pr.is_draft {
        return (Group::Build, Reason::Draft);
    }
    if pr.ci == Ci::Failure {
        return (Group::Fix, Reason::CiFailing);
    }
    // GitHub keeps "changes requested" until the reviewer looks again.
    if changes_requested && review_pending {
        return (Group::Waiting, Reason::ReReviewPending);
    }
    if changes_requested {
        return (Group::Fix, Reason::ChangesRequested);
    }
    if pr.mergeable == Mergeable::Conflicting {
        return (Group::Fix, Reason::Conflicts);
    }
    if approved && ci_ok && pr.mergeable == Mergeable::Mergeable {
        return (Group::Merge, Reason::Ready);
    }
    if pr.ci == Ci::Pending {
        return (Group::Waiting, Reason::CiRunning);
    }
    if approved {
        return (Group::Waiting, Reason::MergeCheck);
    }
    if review_pending {
        return (Group::Waiting, Reason::ReviewPending);
    }
    if pr.review_count == 0 {
        return (Group::Build, Reason::NoReviewer);
    }
    (Group::Build, Reason::Commented)
}

/// Whether the head commit is newer than your last review of the PR.
fn has_new_commits(pr: &Pr) -> bool {
    matches!(
        (pr.head_committed_at, pr.my_last_review_at),
        (Some(head), Some(review)) if head > review
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::pr;

    mod sections {
        use super::*;

        #[test]
        fn it_merges_a_pr_found_by_several_searches_into_one_entry() {
            // Given
            let assigned = pr("a").assigned();
            let requested = pr("a").review_requested();

            // When
            let sections = build_sections(vec![assigned, requested]);

            // Then
            assert_eq!(sections.len(), 1);
            assert_eq!(sections[0].group, Group::Review);
            assert_eq!(sections[0].entries.len(), 1);
            assert_eq!(
                sections[0].entries[0].pr.sources,
                vec![Source::ReviewRequested, Source::Assigned]
            );
        }

        #[test]
        fn it_orders_groups_by_next_action_and_leaves_out_empty_ones() {
            // Given
            let running = pr("w").pending_ci();
            let failing = pr("f").failing_ci();

            // When
            let sections = build_sections(vec![running, failing]);

            // Then
            let groups: Vec<Group> = sections.iter().map(|section| section.group).collect();
            assert_eq!(groups, vec![Group::Fix, Group::Waiting]);
        }

        #[test]
        fn it_puts_prs_ready_to_merge_above_review_requests() {
            // Given
            let to_review = pr("r").review_requested();
            let ready = pr("m").approved().mergeable();

            // When
            let sections = build_sections(vec![to_review, ready]);

            // Then
            let groups: Vec<Group> = sections.iter().map(|section| section.group).collect();
            assert_eq!(groups, vec![Group::Merge, Group::Review]);
        }

        #[test]
        fn it_puts_the_most_recently_updated_pr_first_within_a_group() {
            // Given
            let older = pr("older").failing_ci().updated_minutes_ago(90);
            let newer = pr("newer").failing_ci().updated_minutes_ago(5);

            // When
            let sections = build_sections(vec![older, newer]);

            // Then
            let urls: Vec<&str> = sections[0]
                .entries
                .iter()
                .map(|entry| entry.pr.url.as_str())
                .collect();
            assert_eq!(urls, vec!["newer", "older"]);
        }

        #[test]
        fn it_keeps_the_reason_next_to_each_pr() {
            // Given
            let conflicting = pr("a").conflicting();

            // When
            let sections = build_sections(vec![conflicting]);

            // Then
            assert_eq!(sections[0].entries[0].reason, Reason::Conflicts);
        }
    }

    mod others_prs {
        use super::*;

        #[test]
        fn it_groups_a_review_request_under_review() {
            // Given
            let requested = pr("a").review_requested();

            // When
            let placement = classify(&requested);

            // Then
            assert_eq!(placement, (Group::Review, Reason::ReviewRequested));
        }

        #[test]
        fn it_groups_a_review_request_under_review_even_when_it_is_assigned_to_you() {
            // Given
            let requested_and_assigned = pr("a")
                .found_by(&[Source::ReviewRequested, Source::Assigned])
                .failing_ci();

            // When
            let placement = classify(&requested_and_assigned);

            // Then
            assert_eq!(placement, (Group::Review, Reason::ReviewRequested));
        }

        #[test]
        fn it_groups_a_pr_you_reviewed_under_review_when_new_commits_arrived() {
            // Given
            let pushed_since = pr("a").reviewed_by_me().with_new_commits_since_my_review();

            // When
            let placement = classify(&pushed_since);

            // Then
            assert_eq!(placement, (Group::Review, Reason::NewCommits));
        }

        #[test]
        fn it_does_not_group_a_team_review_request_on_your_own_pr_under_review() {
            // Given (CODEOWNERS can request your own team on your PR)
            let own_with_team_request = pr("a")
                .found_by(&[Source::Authored, Source::ReviewRequested])
                .failing_ci();

            // When
            let placement = classify(&own_with_team_request);

            // Then
            assert_eq!(placement, (Group::Fix, Reason::CiFailing));
        }

        #[test]
        fn it_groups_a_pr_you_reviewed_under_waiting_when_nothing_changed() {
            // Given
            let unchanged = pr("a")
                .reviewed_by_me()
                .with_my_review_after_the_last_commit();

            // When
            let placement = classify(&unchanged);

            // Then
            assert_eq!(placement, (Group::Waiting, Reason::Reviewed));
        }

        #[test]
        fn it_groups_a_pr_you_reviewed_under_waiting_when_review_dates_are_unknown() {
            // Given
            let undated = pr("a").reviewed_by_me();

            // When
            let placement = classify(&undated);

            // Then
            assert_eq!(placement, (Group::Waiting, Reason::Reviewed));
        }
    }

    mod own_prs {
        use super::*;

        #[test]
        fn it_groups_a_draft_under_build_even_when_ci_fails() {
            // Given
            let draft = pr("a").draft().failing_ci();

            // When
            let placement = classify(&draft);

            // Then
            assert_eq!(placement, (Group::Build, Reason::Draft));
        }

        #[test]
        fn it_groups_your_pr_under_fix_when_ci_fails() {
            // Given
            let failing = pr("a").failing_ci();

            // When
            let placement = classify(&failing);

            // Then
            assert_eq!(placement, (Group::Fix, Reason::CiFailing));
        }

        #[test]
        fn it_groups_your_pr_under_waiting_when_a_re_review_is_pending() {
            // Given (GitHub keeps "changes requested" until the reviewer looks again)
            let re_requested = pr("a").changes_requested().awaiting_review();

            // When
            let placement = classify(&re_requested);

            // Then
            assert_eq!(placement, (Group::Waiting, Reason::ReReviewPending));
        }

        #[test]
        fn it_groups_your_pr_under_fix_when_changes_are_requested() {
            // Given
            let changes = pr("a").changes_requested();

            // When
            let placement = classify(&changes);

            // Then
            assert_eq!(placement, (Group::Fix, Reason::ChangesRequested));
        }

        #[test]
        fn it_groups_your_pr_under_fix_when_it_has_conflicts() {
            // Given
            let conflicting = pr("a").conflicting();

            // When
            let placement = classify(&conflicting);

            // Then
            assert_eq!(placement, (Group::Fix, Reason::Conflicts));
        }

        #[test]
        fn it_groups_your_pr_under_merge_when_approved_green_and_mergeable() {
            // Given
            let ready = pr("a").approved().mergeable();

            // When
            let placement = classify(&ready);

            // Then
            assert_eq!(placement, (Group::Merge, Reason::Ready));
        }

        #[test]
        fn it_groups_your_pr_under_merge_when_the_repo_has_no_ci() {
            // Given
            let ready_without_ci = pr("a").approved().mergeable().without_ci();

            // When
            let placement = classify(&ready_without_ci);

            // Then
            assert_eq!(placement, (Group::Merge, Reason::Ready));
        }

        #[test]
        fn it_groups_an_assigned_pr_like_your_own() {
            // Given
            let assigned_ready = pr("a").assigned().approved().mergeable();

            // When
            let placement = classify(&assigned_ready);

            // Then
            assert_eq!(placement, (Group::Merge, Reason::Ready));
        }

        #[test]
        fn it_groups_your_pr_under_waiting_while_ci_runs() {
            // Given
            let running = pr("a").pending_ci();

            // When
            let placement = classify(&running);

            // Then
            assert_eq!(placement, (Group::Waiting, Reason::CiRunning));
        }

        #[test]
        fn it_groups_an_approved_pr_under_waiting_while_mergeability_is_unknown() {
            // Given
            let approved = pr("a").approved();

            // When
            let placement = classify(&approved);

            // Then
            assert_eq!(placement, (Group::Waiting, Reason::MergeCheck));
        }

        #[test]
        fn it_groups_your_pr_under_waiting_when_a_review_is_pending() {
            // Given
            let awaiting = pr("a").awaiting_review();

            // When
            let placement = classify(&awaiting);

            // Then
            assert_eq!(placement, (Group::Waiting, Reason::ReviewPending));
        }

        #[test]
        fn it_groups_your_pr_under_build_when_nobody_was_asked_to_review() {
            // Given
            let unreviewed = pr("a");

            // When
            let placement = classify(&unreviewed);

            // Then
            assert_eq!(placement, (Group::Build, Reason::NoReviewer));
        }

        #[test]
        fn it_groups_your_pr_under_build_when_reviewers_only_commented() {
            // Given
            let commented = pr("a").with_reviews(2);

            // When
            let placement = classify(&commented);

            // Then
            assert_eq!(placement, (Group::Build, Reason::Commented));
        }
    }
}

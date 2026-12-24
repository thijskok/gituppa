//! Small text helpers for rendering: CI symbols, relative ages and statuses.

use chrono::{DateTime, Utc};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::model::{Checks, Ci, Entry, Reason};

pub fn ci_symbol(ci: Ci) -> &'static str {
    match ci {
        Ci::Success => "✓",
        Ci::Failure => "✗",
        Ci::Pending => "⟳",
        Ci::None => "·",
    }
}

/// The CI column's text: how many checks have finished while CI runs, such as "4/7", and
/// the symbol otherwise.
pub fn ci_text(ci: Ci, checks: Option<Checks>) -> String {
    match (ci, checks) {
        (Ci::Pending, Some(Checks { done, total })) => format!("{done}/{total}"),
        _ => ci_symbol(ci).to_string(),
    }
}

/// "now", "5m", "3h", "2d" or "4mo": how long ago `then` was, short enough for the AGE
/// column.
pub fn relative_age(then: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let age = now - then;
    if age.num_minutes() < 1 {
        return "now".to_string();
    }
    if age.num_hours() < 1 {
        return format!("{}m", age.num_minutes());
    }
    if age.num_days() < 1 {
        return format!("{}h", age.num_hours());
    }
    if age.num_days() < 30 {
        return format!("{}d", age.num_days());
    }
    format!("{}mo", age.num_days() / 30)
}

/// The STATUS column's text: who a review waits on while one is pending, and why the PR
/// is in its group otherwise.
pub fn status_text(entry: &Entry) -> String {
    let reviewers = &entry.pr.requested_reviewers;
    match entry.reason {
        Reason::ReviewPending if !reviewers.is_empty() => reviewer_names(reviewers),
        Reason::ReReviewPending if !reviewers.is_empty() => {
            format!("re-review: {}", reviewer_names(reviewers))
        }
        reason => reason.label().to_string(),
    }
}

/// "mira", "mira, jonas" or "mira +2": two names at most, so the column stays narrow.
fn reviewer_names(reviewers: &[String]) -> String {
    match reviewers {
        [] => String::new(),
        [only] => only.clone(),
        [first, second] => format!("{first}, {second}"),
        [first, others @ ..] => format!("{first} +{}", others.len()),
    }
}

/// Truncates to `width` display columns, ending with an ellipsis when cut.
pub fn truncate(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.to_string();
    }
    if width == 0 {
        return String::new();
    }
    let mut truncated = String::new();
    let mut used = 0;
    for grapheme in text.graphemes(true) {
        let grapheme_width = grapheme.width();
        if used + grapheme_width > width - 1 {
            break;
        }
        truncated.push_str(grapheme);
        used += grapheme_width;
    }
    truncated.push('…');
    truncated
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{now, pr};
    use chrono::Duration;

    mod ci {
        use super::*;

        #[test]
        fn it_shows_a_check_mark_for_passing_ci() {
            // Given
            let ci = Ci::Success;

            // When
            let symbol = ci_symbol(ci);

            // Then
            assert_eq!(symbol, "✓");
        }

        #[test]
        fn it_shows_a_cross_for_failing_ci() {
            // Given
            let ci = Ci::Failure;

            // When
            let symbol = ci_symbol(ci);

            // Then
            assert_eq!(symbol, "✗");
        }

        #[test]
        fn it_shows_a_circle_arrow_for_running_ci() {
            // Given
            let ci = Ci::Pending;

            // When
            let symbol = ci_symbol(ci);

            // Then
            assert_eq!(symbol, "⟳");
        }

        #[test]
        fn it_shows_a_dot_without_ci() {
            // Given
            let ci = Ci::None;

            // When
            let symbol = ci_symbol(ci);

            // Then
            assert_eq!(symbol, "·");
        }

        #[test]
        fn it_counts_finished_checks_while_ci_runs() {
            // Given
            let checks = Some(Checks { done: 4, total: 7 });

            // When
            let text = ci_text(Ci::Pending, checks);

            // Then
            assert_eq!(text, "4/7");
        }

        #[test]
        fn it_shows_the_symbol_once_ci_has_finished() {
            // Given
            let checks = Some(Checks { done: 7, total: 7 });

            // When
            let text = ci_text(Ci::Failure, checks);

            // Then
            assert_eq!(text, "✗");
        }

        #[test]
        fn it_shows_the_running_symbol_without_a_check_count() {
            // Given
            let checks = None;

            // When
            let text = ci_text(Ci::Pending, checks);

            // Then
            assert_eq!(text, "⟳");
        }
    }

    mod relative_age {
        use super::*;

        fn age_of(elapsed: Duration) -> String {
            relative_age(now() - elapsed, now())
        }

        #[test]
        fn it_says_now_under_a_minute() {
            // Given
            let elapsed = Duration::seconds(30);

            // When
            let age = age_of(elapsed);

            // Then
            assert_eq!(age, "now");
        }

        #[test]
        fn it_shows_minutes_under_an_hour() {
            // Given
            let elapsed = Duration::minutes(5);

            // When
            let age = age_of(elapsed);

            // Then
            assert_eq!(age, "5m");
        }

        #[test]
        fn it_shows_hours_under_a_day() {
            // Given
            let elapsed = Duration::hours(2);

            // When
            let age = age_of(elapsed);

            // Then
            assert_eq!(age, "2h");
        }

        #[test]
        fn it_shows_days_under_a_month() {
            // Given
            let elapsed = Duration::days(1);

            // When
            let age = age_of(elapsed);

            // Then
            assert_eq!(age, "1d");
        }

        #[test]
        fn it_shows_months_after_thirty_days() {
            // Given
            let elapsed = Duration::days(45);

            // When
            let age = age_of(elapsed);

            // Then
            assert_eq!(age, "1mo");
        }

        #[test]
        fn it_says_now_for_a_time_in_the_future() {
            // Given (clock skew between this machine and GitHub)
            let elapsed = -Duration::minutes(3);

            // When
            let age = age_of(elapsed);

            // Then
            assert_eq!(age, "now");
        }
    }

    // Tested directly: grapheme edge cases are unreadable through a rendered screen.
    mod status {
        use super::*;

        fn status_of(reason: Reason, reviewers: &[&str]) -> String {
            let pr = pr("a").awaiting_review_from(reviewers);
            status_text(&Entry { pr, reason })
        }

        #[test]
        fn it_names_the_reviewer_a_review_waits_on() {
            // When
            let status = status_of(Reason::ReviewPending, &["mira"]);

            // Then
            assert_eq!(status, "mira");
        }

        #[test]
        fn it_names_two_reviewers() {
            // When
            let status = status_of(Reason::ReviewPending, &["mira", "jonas"]);

            // Then
            assert_eq!(status, "mira, jonas");
        }

        #[test]
        fn it_counts_the_rest_beyond_two_reviewers() {
            // When
            let status = status_of(Reason::ReviewPending, &["mira", "jonas", "anika"]);

            // Then
            assert_eq!(status, "mira +2");
        }

        #[test]
        fn it_marks_a_re_review_before_the_names() {
            // When
            let status = status_of(Reason::ReReviewPending, &["anika"]);

            // Then
            assert_eq!(status, "re-review: anika");
        }

        #[test]
        fn it_shows_the_reason_for_anything_but_a_review() {
            // When
            let status = status_of(Reason::CiRunning, &["mira"]);

            // Then
            assert_eq!(status, "CI running");
        }

        #[test]
        fn it_shows_the_reason_when_no_reviewer_is_known() {
            // When
            let status = status_of(Reason::ReviewPending, &[]);

            // Then
            assert_eq!(status, "in review");
        }
    }

    mod truncation {
        use super::*;

        #[test]
        fn it_keeps_text_that_fits() {
            // Given
            let text = "abc";

            // When
            let truncated = truncate(text, 3);

            // Then
            assert_eq!(truncated, "abc");
        }

        #[test]
        fn it_ends_cut_text_with_an_ellipsis() {
            // Given
            let text = "abcd";

            // When
            let truncated = truncate(text, 3);

            // Then
            assert_eq!(truncated, "ab…");
        }

        #[test]
        fn it_counts_wide_characters_as_two_columns() {
            // Given
            let text = "ab🚀cd";

            // When
            let truncated = truncate(text, 4);

            // Then
            assert_eq!(truncated, "ab…");
        }

        #[test]
        fn it_keeps_emoji_with_modifiers_whole() {
            // Given (✔️ is U+2714 + U+FE0F: one grapheme, two columns)
            let checkmark = "✔️ done";
            let family = "👨‍👩‍👧 family";

            // When
            let truncated = [truncate(checkmark, 3), truncate(family, 4)];

            // Then
            assert_eq!(truncated, ["✔️…".to_string(), "👨‍👩‍👧 …".to_string()]);
        }

        #[test]
        fn it_returns_nothing_for_zero_width() {
            // Given
            let text = "abc";

            // When
            let truncated = truncate(text, 0);

            // Then
            assert_eq!(truncated, "");
        }
    }
}

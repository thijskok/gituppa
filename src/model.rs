use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// What to do next with a PR. Declaration order is display order: the quickest win
/// first, then whatever blocks others, then your own work, then what waits on others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Group {
    Merge,
    Review,
    Fix,
    Build,
    Waiting,
}

impl Group {
    /// The group's heading in the list: whose move it is, in a few words.
    pub fn title(self) -> &'static str {
        match self {
            Group::Merge => "READY TO MERGE",
            Group::Review => "AWAITING YOUR REVIEW",
            Group::Fix => "NEEDS FIXING",
            Group::Build => "IN PROGRESS",
            Group::Waiting => "WAITING ON OTHERS",
        }
    }
}

/// Which of the four searches returned a PR. A PR can come from several.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Source {
    ReviewRequested,
    Assigned,
    Authored,
    Reviewed,
}

/// The combined result of a PR's checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ci {
    Success,
    Failure,
    Pending,
    /// No checks, or a result GitUppa doesn't know.
    None,
}

/// Where the PR stands with its reviewers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReviewDecision {
    Approved,
    ChangesRequested,
    ReviewRequired,
    /// No decision yet, or one GitUppa doesn't know.
    None,
}

/// Whether the PR merges cleanly into its base.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[expect(
    clippy::enum_variant_names,
    reason = "variants mirror GitHub's MergeableState values"
)]
pub enum Mergeable {
    Mergeable,
    Conflicting,
    /// GitHub hasn't computed it yet.
    Unknown,
}

/// How far a commit's checks have got.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checks {
    pub done: u32,
    pub total: u32,
}

/// An open pull request, as the grouping rules see it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pr {
    /// The PR's main page.
    pub url: String,
    /// Where to review it: the PR's "files changed" page.
    pub review_url: String,
    /// Where to see why CI fails: the PR's checks page.
    pub checks_url: String,
    /// "owner/name".
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub author: String,
    /// Sorted and deduplicated.
    pub sources: Vec<Source>,
    pub is_draft: bool,
    pub updated_at: DateTime<Utc>,
    pub ci: Ci,
    /// How many of the head commit's checks have finished, if it has any.
    #[serde(default)]
    pub checks: Option<Checks>,
    /// GitHub's decision, or derived from the latest reviews when GitHub gives none.
    pub review_decision: ReviewDecision,
    /// Reviewers and teams asked to review who haven't yet.
    pub pending_review_requests: u32,
    /// Number of reviewers whose latest review counts.
    pub review_count: u32,
    pub mergeable: Mergeable,
    /// When the latest commit was made.
    pub head_committed_at: Option<DateTime<Utc>>,
    /// When you last submitted a review, if ever.
    pub my_last_review_at: Option<DateTime<Utc>>,
}

impl Pr {
    /// Authored by you or assigned to you.
    pub fn is_mine(&self) -> bool {
        self.sources
            .iter()
            .any(|source| matches!(source, Source::Authored | Source::Assigned))
    }
}

/// Why a PR sits in its group. Shown in the STATUS column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    ReviewRequested,
    NewCommits,
    Draft,
    CiFailing,
    ReReviewPending,
    ChangesRequested,
    Conflicts,
    Ready,
    CiRunning,
    MergeCheck,
    ReviewPending,
    NoReviewer,
    Commented,
    Reviewed,
}

impl Reason {
    /// The reason as it reads in the STATUS column.
    pub fn label(self) -> &'static str {
        match self {
            Reason::ReviewRequested => "first review",
            Reason::NewCommits => "new commits",
            Reason::Draft => "draft",
            Reason::CiFailing => "CI failing",
            Reason::ReReviewPending => "in re-review",
            Reason::ChangesRequested => "changes requested",
            Reason::Conflicts => "conflicts",
            Reason::Ready => "ready",
            Reason::CiRunning => "CI running",
            Reason::MergeCheck => "merge check",
            Reason::ReviewPending => "in review",
            Reason::NoReviewer => "no reviewer yet",
            Reason::Commented => "commented",
            Reason::Reviewed => "you reviewed",
        }
    }
}

/// A PR placed in a group, with the reason it is there.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub pr: Pr,
    pub reason: Reason,
}

/// One group's PRs, newest first.
#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub group: Group,
    pub entries: Vec<Entry>,
}

/// Everything one fetch found, grouped for display.
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    /// Whose PRs these are.
    pub login: String,
    /// How many orgs the viewer belongs to.
    pub org_count: usize,
    pub fetched_at: DateTime<Utc>,
    /// Whether the searches included review requests sent to your teams.
    pub team_requests: bool,
    /// The non-empty groups, in display order.
    pub sections: Vec<Section>,
    /// Problems that didn't stop the fetch, such as missing scopes.
    pub warnings: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels_of(reasons: &[Reason]) -> Vec<&'static str> {
        reasons.iter().map(|reason| reason.label()).collect()
    }

    #[test]
    fn it_labels_the_reason_to_merge() {
        // Given
        let reasons = [Reason::Ready];

        // When
        let labels = labels_of(&reasons);

        // Then
        assert_eq!(labels, ["ready"]);
    }

    #[test]
    fn it_labels_the_reasons_to_review() {
        // Given
        let reasons = [Reason::ReviewRequested, Reason::NewCommits];

        // When
        let labels = labels_of(&reasons);

        // Then
        assert_eq!(labels, ["first review", "new commits"]);
    }

    #[test]
    fn it_labels_the_reasons_to_fix() {
        // Given
        let reasons = [
            Reason::CiFailing,
            Reason::ChangesRequested,
            Reason::Conflicts,
        ];

        // When
        let labels = labels_of(&reasons);

        // Then
        assert_eq!(labels, ["CI failing", "changes requested", "conflicts"]);
    }

    #[test]
    fn it_labels_the_reasons_to_build() {
        // Given
        let reasons = [Reason::Draft, Reason::NoReviewer, Reason::Commented];

        // When
        let labels = labels_of(&reasons);

        // Then
        assert_eq!(labels, ["draft", "no reviewer yet", "commented"]);
    }

    #[test]
    fn it_labels_the_reasons_to_wait() {
        // Given
        let reasons = [
            Reason::CiRunning,
            Reason::ReviewPending,
            Reason::ReReviewPending,
            Reason::MergeCheck,
            Reason::Reviewed,
        ];

        // When
        let labels = labels_of(&reasons);

        // Then
        assert_eq!(
            labels,
            [
                "CI running",
                "in review",
                "in re-review",
                "merge check",
                "you reviewed"
            ]
        );
    }
}

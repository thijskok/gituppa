//! Turns GitHub's GraphQL responses into the model. GitHub's own shapes stay in this file:
//! the rest of the app only sees `Pr`, `Viewer` and `SearchPage`.

use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde::de::DeserializeOwned;

use super::{ApiError, Org, RawResponse, SearchPage, Viewer};
use crate::model::{Checks, Ci, Mergeable, Pr, ReviewDecision, Source};

/// Reads the viewer query: login, orgs, token scopes and any partial errors.
pub fn parse_viewer(response: &RawResponse) -> Result<Viewer, ApiError> {
    let (data, warnings): (ViewerData, Vec<String>) = parse_graphql(&response.body)?;
    let orgs = data
        .viewer
        .organizations
        .nodes
        .into_iter()
        .flatten()
        .map(|org| Org {
            login: org.login,
            id: org.database_id,
        })
        .collect();
    Ok(Viewer {
        login: data.viewer.login,
        org_count: data.viewer.organizations.total_count,
        orgs,
        scopes: scopes_from_header(response),
        warnings,
    })
}

/// The token's scopes from `X-OAuth-Scopes`. Fine-grained tokens don't send the header.
fn scopes_from_header(response: &RawResponse) -> Option<Vec<String>> {
    response.header("x-oauth-scopes").map(|value| {
        value
            .split(',')
            .map(|scope| scope.trim().to_string())
            .filter(|scope| !scope.is_empty())
            .collect()
    })
}

/// Reads the first page of each of the four searches, its PRs tagged with that search.
pub fn parse_first_pages(body: &str) -> Result<(Vec<SearchPage>, Vec<String>), ApiError> {
    let (data, warnings): (FirstPagesData, Vec<String>) = parse_graphql(body)?;
    let pages = vec![
        data.review_requested.into_page(Source::ReviewRequested),
        data.assigned.into_page(Source::Assigned),
        data.authored.into_page(Source::Authored),
        data.reviewed.into_page(Source::Reviewed),
    ];
    Ok((pages, warnings))
}

/// Reads a later page of the search for `source`.
pub fn parse_next_page(body: &str, source: Source) -> Result<(SearchPage, Vec<String>), ApiError> {
    let (data, warnings): (NextPageData, Vec<String>) = parse_graphql(body)?;
    Ok((data.search.into_page(source), warnings))
}

/// Names the orgs GitHub left out because the token isn't authorized for their SSO.
///
/// GitHub lists them by ID in the `X-GitHub-SSO` header.
pub fn sso_warning(response: &RawResponse, orgs: &[Org], host: &str) -> Option<String> {
    let header_value = response.header("x-github-sso")?;
    let org_ids = header_value
        .split(';')
        .find_map(|part| part.trim().strip_prefix("organizations="))?;
    let names: Vec<String> = org_ids
        .split(',')
        .filter_map(|id| id.trim().parse::<u64>().ok())
        .map(|id| org_name(orgs, id))
        .collect();
    if names.is_empty() {
        return None;
    }
    let listed = names.join(", ");
    // Unauthorized SAML orgs can be missing from the viewer's org list, so there may be
    // no org to link to.
    let Some(first_known) = orgs.iter().find(|org| names.contains(&org.login)) else {
        return Some(format!(
            "SSO not authorized for: {listed}. Authorize your token for SSO on GitHub."
        ));
    };
    Some(format!(
        "SSO not authorized for: {listed}. Authorize at https://{host}/orgs/{}/sso",
        first_known.login
    ))
}

/// An org's login, or "org #<id>" when the viewer's org list doesn't include it.
fn org_name(orgs: &[Org], id: u64) -> String {
    orgs.iter()
        .find(|org| org.id == id)
        .map_or_else(|| format!("org #{id}"), |org| org.login.clone())
}

/// Splits a GraphQL body into its data and its partial errors (as warnings). Errors without
/// any data fail with what GitHub reported.
fn parse_graphql<T: DeserializeOwned>(body: &str) -> Result<(T, Vec<String>), ApiError> {
    let parsed: GraphQlResponse<T> =
        serde_json::from_str(body).map_err(|error| ApiError::Parse(error.to_string()))?;
    let warnings = parsed
        .errors
        .iter()
        .map(|error| format!("GitHub: {}", error.message))
        .collect();
    let Some(data) = parsed.data else {
        let reported = parsed
            .errors
            .into_iter()
            .next()
            .map_or_else(|| "empty response".to_string(), |error| error.message);
        return Err(ApiError::GraphQl(reported));
    };
    Ok((data, warnings))
}

impl PrNode {
    fn into_pr(self, source: Source) -> Pr {
        let ci = self.ci();
        let checks = self.checks();
        let review_decision = self.review_decision();
        let requested_reviewers = self.requested_reviewers();
        let review_count = self.review_count();
        let head_committed_at = self.head_commit().map(|commit| commit.committed_date);
        let my_last_review_at = self.my_last_review_at();
        Pr {
            review_url: format!("{}/files", self.url),
            checks_url: format!("{}/checks", self.url),
            url: self.url,
            repo: self.repository.name_with_owner,
            number: self.number,
            title: self.title,
            author: self
                .author
                .map_or_else(|| "ghost".to_string(), |author| author.login),
            sources: vec![source],
            is_draft: self.is_draft,
            updated_at: self.updated_at,
            ci,
            checks,
            review_decision,
            requested_reviewers,
            review_count,
            mergeable: self.mergeable.into(),
            head_committed_at,
            my_last_review_at,
        }
    }

    fn head_commit(&self) -> Option<&CommitNode> {
        self.commits
            .nodes
            .iter()
            .flatten()
            .last()
            .map(|wrapper| &wrapper.commit)
    }

    /// The combined check result of the head commit, or none without checks.
    fn ci(&self) -> Ci {
        self.head_commit()
            .and_then(|commit| commit.status_check_rollup.as_ref())
            .map_or(Ci::None, |rollup| rollup.state.into())
    }

    /// How many of the head commit's checks have finished, or none without checks.
    fn checks(&self) -> Option<Checks> {
        let contexts = self
            .head_commit()?
            .status_check_rollup
            .as_ref()?
            .contexts
            .as_ref()?;
        const UNFINISHED_STATES: [&str; 5] =
            ["QUEUED", "IN_PROGRESS", "WAITING", "PENDING", "EXPECTED"];
        let total = contexts.check_run_count + contexts.status_context_count;
        if total == 0 {
            return None;
        }
        let unfinished = contexts
            .check_run_counts_by_state
            .iter()
            .chain(&contexts.status_context_counts_by_state)
            .filter(|counted| UNFINISHED_STATES.contains(&counted.state.as_str()))
            .map(|counted| counted.count)
            .sum::<u32>();
        Some(Checks {
            done: total.saturating_sub(unfinished),
            total,
        })
    }

    /// GitHub's decision when it gives one. Repos without branch protection don't, so fall
    /// back to each reviewer's latest approval or change request: a change request wins.
    fn review_decision(&self) -> ReviewDecision {
        if let Some(decision) = self.review_decision {
            return decision.into();
        }
        let latest: Vec<ReviewState> = self
            .latest_opinionated_reviews
            .nodes
            .iter()
            .flatten()
            .map(|review| review.state)
            .collect();
        if latest.contains(&ReviewState::ChangesRequested) {
            return ReviewDecision::ChangesRequested;
        }
        if latest.contains(&ReviewState::Approved) {
            return ReviewDecision::Approved;
        }
        ReviewDecision::None
    }

    /// Who was asked to review and hasn't yet. A deleted account or team still counts, as
    /// "ghost" like a deleted author.
    fn requested_reviewers(&self) -> Vec<String> {
        self.review_requests
            .nodes
            .iter()
            .flatten()
            .map(|request| {
                request
                    .requested_reviewer
                    .as_ref()
                    .and_then(RequestedReviewer::name)
                    .unwrap_or_else(|| "ghost".to_string())
            })
            .collect()
    }

    /// Reviewers whose latest review still counts: not the PR's author (commenting on your
    /// own PR isn't a review) and not dismissed. A deleted reviewer still counts.
    fn review_count(&self) -> u32 {
        let pr_author = self.author.as_ref().map(|author| author.login.as_str());
        let counts = |review: &&LatestReview| {
            let reviewer = review.author.as_ref().map(|author| author.login.as_str());
            let by_pr_author = pr_author.is_some() && reviewer == pr_author;
            !by_pr_author && review.state != ReviewState::Dismissed
        };
        self.latest_reviews
            .nodes
            .iter()
            .flatten()
            .filter(counts)
            .count() as u32
    }

    fn my_last_review_at(&self) -> Option<DateTime<Utc>> {
        self.reviews
            .nodes
            .iter()
            .flatten()
            .last()
            .and_then(|review| review.submitted_at)
    }
}

// GitHub's response shapes. Field names mirror the GraphQL schema.

/// A GraphQL response: data, partial errors, or both.
#[derive(Deserialize)]
struct GraphQlResponse<T> {
    data: Option<T>,
    #[serde(default)]
    errors: Vec<GraphQlError>,
}

#[derive(Deserialize)]
struct GraphQlError {
    message: String,
}

#[derive(Deserialize)]
struct ViewerData {
    viewer: ViewerNode,
}

#[derive(Deserialize)]
struct ViewerNode {
    login: String,
    organizations: OrgConnection,
}

/// Mirrors GraphQL `OrganizationConnection`: the first page and the total.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OrgConnection {
    total_count: usize,
    nodes: Vec<Option<OrgNode>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OrgNode {
    login: String,
    database_id: u64,
}

/// A GraphQL connection's `nodes`. GitHub returns null for nodes it can't show.
#[derive(Deserialize)]
struct Nodes<T> {
    nodes: Vec<Option<T>>,
}

/// The `FirstPages` query's `data`: one search per alias.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FirstPagesData {
    review_requested: SearchConnection,
    assigned: SearchConnection,
    authored: SearchConnection,
    reviewed: SearchConnection,
}

#[derive(Deserialize)]
struct NextPageData {
    search: SearchConnection,
}

/// Mirrors GraphQL `SearchResultItemConnection`: one page of results and the total.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchConnection {
    issue_count: usize,
    page_info: PageInfo,
    nodes: Vec<Option<PrNode>>,
}

impl SearchConnection {
    fn into_page(self, source: Source) -> SearchPage {
        let next_cursor = self
            .page_info
            .end_cursor
            .filter(|_| self.page_info.has_next_page);
        SearchPage {
            source,
            prs: self
                .nodes
                .into_iter()
                .flatten()
                .map(|node| node.into_pr(source))
                .collect(),
            total: self.issue_count,
            next_cursor,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PageInfo {
    has_next_page: bool,
    end_cursor: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PrNode {
    url: String,
    number: u64,
    title: String,
    is_draft: bool,
    updated_at: DateTime<Utc>,
    review_decision: Option<ReviewDecisionState>,
    mergeable: MergeableState,
    author: Option<Login>,
    repository: RepoNode,
    commits: Nodes<CommitWrapper>,
    review_requests: Nodes<ReviewRequest>,
    latest_reviews: Nodes<LatestReview>,
    latest_opinionated_reviews: Nodes<OpinionatedReview>,
    reviews: Nodes<MyReview>,
}

/// An `author { login }`. Null when the account was deleted.
#[derive(Deserialize)]
struct Login {
    login: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RepoNode {
    name_with_owner: String,
}

#[derive(Deserialize)]
struct CommitWrapper {
    commit: CommitNode,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommitNode {
    committed_date: DateTime<Utc>,
    status_check_rollup: Option<RollupNode>,
}

/// Mirrors GraphQL `StatusCheckRollup`: the combined result of a commit's checks.
#[derive(Deserialize)]
struct RollupNode {
    state: StatusState,
    contexts: Option<ContextsNode>,
}

/// Mirrors GraphQL `StatusCheckRollupContextConnection`, counts only.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ContextsNode {
    check_run_count: u32,
    check_run_counts_by_state: Vec<StateCount>,
    status_context_count: u32,
    status_context_counts_by_state: Vec<StateCount>,
}

#[derive(Deserialize)]
struct StateCount {
    state: String,
    count: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReviewRequest {
    requested_reviewer: Option<RequestedReviewer>,
}

/// Mirrors GraphQL `RequestedReviewer`: a user, bot or mannequin has a login, a team a
/// slug. Null when the account or team was deleted.
#[derive(Deserialize)]
struct RequestedReviewer {
    login: Option<String>,
    slug: Option<String>,
}

impl RequestedReviewer {
    fn name(&self) -> Option<String> {
        self.login.clone().or_else(|| self.slug.clone())
    }
}

/// A reviewer's latest review, with who left it.
#[derive(Deserialize)]
struct LatestReview {
    state: ReviewState,
    author: Option<Login>,
}

/// A reviewer's latest approval or change request.
#[derive(Deserialize)]
struct OpinionatedReview {
    state: ReviewState,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MyReview {
    submitted_at: Option<DateTime<Utc>>,
}

/// Mirrors GraphQL `StatusState`. Values GitHub may add later read as unknown.
#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum StatusState {
    Success,
    #[serde(alias = "ERROR")]
    Failure,
    #[serde(alias = "EXPECTED")]
    Pending,
    #[serde(other)]
    Unknown,
}

impl From<StatusState> for Ci {
    fn from(state: StatusState) -> Self {
        match state {
            StatusState::Success => Ci::Success,
            StatusState::Failure => Ci::Failure,
            StatusState::Pending => Ci::Pending,
            StatusState::Unknown => Ci::None,
        }
    }
}

/// Mirrors GraphQL `MergeableState`.
#[derive(Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum MergeableState {
    Mergeable,
    Conflicting,
    #[serde(other)]
    Unknown,
}

impl From<MergeableState> for Mergeable {
    fn from(state: MergeableState) -> Self {
        match state {
            MergeableState::Mergeable => Mergeable::Mergeable,
            MergeableState::Conflicting => Mergeable::Conflicting,
            MergeableState::Unknown => Mergeable::Unknown,
        }
    }
}

/// Mirrors GraphQL `PullRequestReviewDecision`.
#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum ReviewDecisionState {
    Approved,
    ChangesRequested,
    ReviewRequired,
    #[serde(other)]
    Unknown,
}

impl From<ReviewDecisionState> for ReviewDecision {
    fn from(state: ReviewDecisionState) -> Self {
        match state {
            ReviewDecisionState::Approved => ReviewDecision::Approved,
            ReviewDecisionState::ChangesRequested => ReviewDecision::ChangesRequested,
            ReviewDecisionState::ReviewRequired => ReviewDecision::ReviewRequired,
            ReviewDecisionState::Unknown => ReviewDecision::None,
        }
    }
}

/// Mirrors GraphQL `PullRequestReviewState`, as far as GitUppa cares.
#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum ReviewState {
    Approved,
    ChangesRequested,
    Dismissed,
    #[serde(other)]
    Other,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{fixture, orgs, response};

    /// The PRs on the first pages of all four searches in `body`.
    fn all_prs(body: &str) -> Vec<Pr> {
        let (pages, _) = parse_first_pages(body).unwrap();
        pages.into_iter().flat_map(|page| page.prs).collect()
    }

    fn page_of(pages: &[SearchPage], source: Source) -> &SearchPage {
        pages.iter().find(|page| page.source == source).unwrap()
    }

    fn prs_from(prs: &[Pr], source: Source) -> Vec<&Pr> {
        prs.iter().filter(|pr| pr.sources == [source]).collect()
    }

    fn fixture_pr(number: u64) -> Pr {
        all_prs(&fixture("search_ok.json"))
            .into_iter()
            .find(|pr| pr.number == number)
            .unwrap()
    }

    /// A search result with `nodes` and nothing beyond them.
    fn single_page(nodes: Vec<serde_json::Value>) -> serde_json::Value {
        serde_json::json!({
            "issueCount": nodes.len(),
            "pageInfo": {"hasNextPage": false, "endCursor": null},
            "nodes": nodes
        })
    }

    /// One PR of yours, parsed from a search response whose node takes `fields` over the
    /// defaults (no reviews, no checks, mergeability unknown).
    fn own_pr(fields: serde_json::Value) -> Pr {
        let mut node = serde_json::json!({
            "url": "https://github.com/acme/api/pull/1", "number": 1, "title": "t", "isDraft": false,
            "updatedAt": "2026-12-06T10:00:00Z", "reviewDecision": null, "mergeable": "UNKNOWN",
            "author": {"login": "tkok"}, "repository": {"nameWithOwner": "acme/api"},
            "commits": {"nodes": []}, "reviews": {"nodes": []}, "reviewRequests": {"nodes": []},
            "latestReviews": {"nodes": []}, "latestOpinionatedReviews": {"nodes": []}
        });
        for (key, value) in fields.as_object().unwrap() {
            node[key] = value.clone();
        }
        let empty = single_page(vec![]);
        let body = serde_json::json!({"data": {
            "reviewRequested": empty, "assigned": empty, "authored": single_page(vec![node]), "reviewed": empty
        }});
        all_prs(&body.to_string()).remove(0)
    }

    fn decision_of(review_decision: Option<&str>, opinionated: &[&str]) -> ReviewDecision {
        let states: Vec<serde_json::Value> = opinionated
            .iter()
            .map(|state| serde_json::json!({"state": state}))
            .collect();
        own_pr(serde_json::json!({
            "reviewDecision": review_decision,
            "latestOpinionatedReviews": {"nodes": states}
        }))
        .review_decision
    }

    /// One PR of yours whose head commit has the given `statusCheckRollup`.
    fn pr_with_rollup(rollup: serde_json::Value) -> Pr {
        own_pr(serde_json::json!({"commits": {"nodes": [{"commit": {
            "committedDate": "2026-12-06T09:00:00Z",
            "statusCheckRollup": rollup
        }}]}}))
    }

    mod viewer {
        use super::*;

        fn parsed_viewer() -> Viewer {
            parse_viewer(&response(200).with_body(&fixture("viewer.json"))).unwrap()
        }

        #[test]
        fn it_reads_the_login_and_orgs() {
            // Given
            let body = fixture("viewer.json");

            // When
            let viewer = parse_viewer(&response(200).with_body(&body)).unwrap();

            // Then
            assert_eq!(viewer.login, "tkok");
            assert_eq!(viewer.orgs, orgs());
        }

        #[test]
        fn it_counts_all_orgs_not_just_the_first_page() {
            // Given (the fixture reports 150 orgs and returns 2)
            let viewer = parsed_viewer();

            // When
            let count = viewer.org_count;

            // Then
            assert_eq!(count, 150);
        }

        #[test]
        fn it_reads_the_token_scopes_from_the_header() {
            // Given
            let with_scopes = response(200)
                .with_header("x-oauth-scopes", "repo, read:org, gist")
                .with_body(&fixture("viewer.json"));

            // When
            let viewer = parse_viewer(&with_scopes).unwrap();

            // Then
            assert_eq!(
                viewer.scopes,
                Some(vec!["repo".into(), "read:org".into(), "gist".into()])
            );
        }

        #[test]
        fn it_reads_no_scopes_without_the_header() {
            // Given (fine-grained tokens get no X-OAuth-Scopes header)
            let viewer = parsed_viewer();

            // When
            let scopes = viewer.scopes;

            // Then
            assert_eq!(scopes, None);
        }

        #[test]
        fn it_keeps_partial_errors_from_the_viewer_query() {
            // Given
            let body = r#"{"data":{"viewer":{"login":"tkok","organizations":{"totalCount":0,"nodes":[]}}},"errors":[{"message":"orgs hidden"}]}"#;

            // When
            let viewer = parse_viewer(&response(200).with_body(body)).unwrap();

            // Then
            assert_eq!(viewer.warnings, vec!["GitHub: orgs hidden".to_string()]);
        }
    }

    mod paging {
        use super::*;

        /// A `FirstPages` response whose "reviewed" search matches 340 PRs and has more
        /// after its first page.
        fn reviewed_with_more_pages() -> String {
            let empty = single_page(vec![]);
            serde_json::json!({"data": {
                "reviewRequested": empty, "assigned": empty, "authored": empty,
                "reviewed": {
                    "issueCount": 340,
                    "pageInfo": {"hasNextPage": true, "endCursor": "Y3Vyc29yOjUw"},
                    "nodes": []
                }
            }})
            .to_string()
        }

        #[test]
        fn it_reads_one_first_page_per_search() {
            // Given
            let body = fixture("search_ok.json");

            // When
            let (pages, _) = parse_first_pages(&body).unwrap();

            // Then
            let sources: Vec<Source> = pages.iter().map(|page| page.source).collect();
            assert_eq!(
                sources,
                [
                    Source::ReviewRequested,
                    Source::Assigned,
                    Source::Authored,
                    Source::Reviewed
                ]
            );
        }

        #[test]
        fn it_reads_the_total_and_where_the_next_page_starts() {
            // Given
            let body = reviewed_with_more_pages();

            // When
            let (pages, _) = parse_first_pages(&body).unwrap();

            // Then
            let reviewed = page_of(&pages, Source::Reviewed);
            assert_eq!(reviewed.total, 340);
            assert_eq!(reviewed.next_cursor.as_deref(), Some("Y3Vyc29yOjUw"));
        }

        #[test]
        fn it_ignores_the_cursor_on_the_last_page() {
            // Given (GitHub also sends an end cursor when no page follows)
            let body = serde_json::json!({"data": {"search": {
                "issueCount": 1,
                "pageInfo": {"hasNextPage": false, "endCursor": "Y3Vyc29yOjE="},
                "nodes": []
            }}})
            .to_string();

            // When
            let (page, _) = parse_next_page(&body, Source::Reviewed).unwrap();

            // Then
            assert_eq!(page.next_cursor, None);
        }

        #[test]
        fn it_tags_a_next_page_with_its_search() {
            // Given
            let node = serde_json::from_str::<serde_json::Value>(&fixture("search_ok.json"))
                .unwrap()["data"]["reviewRequested"]["nodes"][0]
                .clone();
            let body = serde_json::json!({"data": {"search": single_page(vec![node])}}).to_string();

            // When
            let (page, _) = parse_next_page(&body, Source::Reviewed).unwrap();

            // Then
            assert_eq!(page.prs[0].sources, [Source::Reviewed]);
        }
    }

    mod prs {
        use super::*;

        #[test]
        fn it_reads_the_fields_of_a_pr() {
            // Given
            let body = fixture("search_ok.json");

            // When
            let fetched = all_prs(&body);

            // Then
            let pr = prs_from(&fetched, Source::ReviewRequested)[0];
            assert_eq!(pr.url, "https://github.com/acme/api/pull/812");
            assert_eq!(pr.repo, "acme/api");
            assert_eq!(pr.number, 812);
            assert_eq!(pr.title, "Add rate limiter");
            assert_eq!(pr.author, "jdoe");
            assert_eq!(pr.ci, Ci::Success);
            assert_eq!(pr.review_decision, ReviewDecision::ReviewRequired);
            assert_eq!(pr.mergeable, Mergeable::Mergeable);
            assert_eq!(pr.updated_at.to_rfc3339(), "2026-12-06T10:00:00+00:00");
        }

        #[test]
        fn it_tags_each_pr_with_the_search_that_found_it() {
            // Given
            let body = fixture("search_ok.json");

            // When
            let fetched = all_prs(&body);

            // Then
            assert_eq!(prs_from(&fetched, Source::ReviewRequested).len(), 1);
            assert_eq!(prs_from(&fetched, Source::Assigned).len(), 1);
            assert_eq!(prs_from(&fetched, Source::Authored).len(), 2);
            assert_eq!(prs_from(&fetched, Source::Reviewed).len(), 1);
        }

        #[test]
        fn it_links_to_the_files_changed_page_for_reviewing() {
            // Given
            let body = fixture("search_ok.json");

            // When
            let fetched = all_prs(&body);

            // Then
            let pr = prs_from(&fetched, Source::ReviewRequested)[0];
            assert_eq!(pr.review_url, "https://github.com/acme/api/pull/812/files");
        }

        #[test]
        fn it_links_to_the_checks_page_for_fixing_ci() {
            // Given
            let body = fixture("search_ok.json");

            // When
            let fetched = all_prs(&body);

            // Then
            let pr = prs_from(&fetched, Source::ReviewRequested)[0];
            assert_eq!(pr.checks_url, "https://github.com/acme/api/pull/812/checks");
        }

        #[test]
        fn it_reads_a_draft_with_running_ci() {
            // Given (#8 is a draft whose checks are still running)
            let number = 8;

            // When
            let draft = fixture_pr(number);

            // Then
            assert!(draft.is_draft);
            assert_eq!(draft.ci, Ci::Pending);
            assert_eq!(draft.mergeable, Mergeable::Unknown);
        }

        #[test]
        fn it_reads_new_commits_since_your_last_review() {
            // Given
            let pr = fixture_pr(790);

            // When
            let (head, reviewed) = (pr.head_committed_at.unwrap(), pr.my_last_review_at.unwrap());

            // Then
            assert!(head > reviewed);
        }

        #[test]
        fn it_skips_missing_nodes() {
            // Given
            let body = fixture("search_nulls.json");

            // When
            let fetched = all_prs(&body);

            // Then
            assert_eq!(prs_from(&fetched, Source::ReviewRequested).len(), 1);
        }

        #[test]
        fn it_names_a_deleted_author_ghost() {
            // Given
            let body = fixture("search_nulls.json");

            // When
            let fetched = all_prs(&body);

            // Then
            assert_eq!(
                prs_from(&fetched, Source::ReviewRequested)[0].author,
                "ghost"
            );
        }

        #[test]
        fn it_reads_no_ci_for_a_pr_without_commits() {
            // Given
            let body = fixture("search_nulls.json");

            // When
            let fetched = all_prs(&body);

            // Then
            let pr = prs_from(&fetched, Source::ReviewRequested)[0];
            assert_eq!(pr.ci, Ci::None);
            assert_eq!(pr.head_committed_at, None);
        }

        #[test]
        fn it_reads_no_ci_for_a_repo_without_checks() {
            // Given
            let body = fixture("search_nulls.json");

            // When
            let fetched = all_prs(&body);

            // Then
            let pr = prs_from(&fetched, Source::Assigned)[0];
            assert_eq!(pr.ci, Ci::None);
            assert!(pr.head_committed_at.is_some());
        }
    }

    mod checks {
        use super::*;

        fn checks_of(contexts: serde_json::Value) -> Option<Checks> {
            pr_with_rollup(serde_json::json!({"state": "PENDING", "contexts": contexts})).checks
        }

        #[test]
        fn it_counts_finished_check_runs_and_statuses_together() {
            // Given (5 check runs, 2 still going; 2 statuses, 1 still pending)
            let contexts = serde_json::json!({
                "checkRunCount": 5,
                "checkRunCountsByState": [
                    {"state": "SUCCESS", "count": 2},
                    {"state": "SKIPPED", "count": 1},
                    {"state": "IN_PROGRESS", "count": 1},
                    {"state": "QUEUED", "count": 1}
                ],
                "statusContextCount": 2,
                "statusContextCountsByState": [
                    {"state": "SUCCESS", "count": 1},
                    {"state": "PENDING", "count": 1}
                ]
            });

            // When
            let checks = checks_of(contexts);

            // Then
            assert_eq!(checks, Some(Checks { done: 4, total: 7 }));
        }

        #[test]
        fn it_counts_failed_checks_as_finished() {
            // Given
            let contexts = serde_json::json!({
                "checkRunCount": 3,
                "checkRunCountsByState": [
                    {"state": "FAILURE", "count": 1},
                    {"state": "TIMED_OUT", "count": 1},
                    {"state": "WAITING", "count": 1}
                ],
                "statusContextCount": 0,
                "statusContextCountsByState": []
            });

            // When
            let checks = checks_of(contexts);

            // Then
            assert_eq!(checks, Some(Checks { done: 2, total: 3 }));
        }

        #[test]
        fn it_reads_no_check_count_when_there_are_no_checks() {
            // Given
            let contexts = serde_json::json!({
                "checkRunCount": 0,
                "checkRunCountsByState": [],
                "statusContextCount": 0,
                "statusContextCountsByState": []
            });

            // When
            let checks = checks_of(contexts);

            // Then
            assert_eq!(checks, None);
        }

        #[test]
        fn it_reads_no_check_count_without_a_rollup() {
            // Given
            let rollup = serde_json::Value::Null;

            // When
            let checks = pr_with_rollup(rollup).checks;

            // Then
            assert_eq!(checks, None);
        }
    }

    mod reviews {
        use super::*;

        #[test]
        fn it_uses_githubs_review_decision_when_there_is_one() {
            // Given
            let review_decision = Some("APPROVED");

            // When
            let decision = decision_of(review_decision, &["CHANGES_REQUESTED"]);

            // Then
            assert_eq!(decision, ReviewDecision::Approved);
        }

        #[test]
        fn it_derives_an_approval_without_branch_protection() {
            // Given (#21's repo has no branch protection, so GitHub gives no decision)
            let pr = fixture_pr(21);

            // When
            let decision = pr.review_decision;

            // Then
            assert_eq!(decision, ReviewDecision::Approved);
        }

        #[test]
        fn it_lets_a_change_request_win_over_an_approval() {
            // Given (#790: one reviewer requested changes, another approved)
            let pr = fixture_pr(790);

            // When
            let decision = pr.review_decision;

            // Then
            assert_eq!(decision, ReviewDecision::ChangesRequested);
        }

        #[test]
        fn it_reads_no_decision_without_approvals_or_change_requests() {
            // Given
            let review_decision = None;

            // When
            let decision = decision_of(review_decision, &[]);

            // Then
            assert_eq!(decision, ReviewDecision::None);
        }

        #[test]
        fn it_names_requested_teams_by_their_short_name() {
            // Given (#812 waits on mira and the backend team)
            let pr = fixture_pr(812);

            // When
            let reviewers = pr.requested_reviewers;

            // Then
            assert_eq!(reviewers, ["mira", "backend"]);
        }

        #[test]
        fn it_names_a_deleted_reviewer_ghost() {
            // Given
            let requests = serde_json::json!({"nodes": [{"requestedReviewer": null}]});

            // When
            let pr = own_pr(serde_json::json!({ "reviewRequests": requests }));

            // Then
            assert_eq!(pr.requested_reviewers, ["ghost"]);
        }

        #[test]
        fn it_does_not_count_the_authors_own_or_dismissed_reviews() {
            // Given (#21 by tkok also has tkok's own comment and a dismissed review)
            let pr = fixture_pr(21);

            // When
            let count = pr.review_count;

            // Then
            assert_eq!(count, 1);
        }
    }

    mod warnings {
        use super::*;

        #[test]
        fn it_turns_partial_errors_into_warnings_and_keeps_the_data() {
            // Given
            let body = fixture("search_partial_errors.json");

            // When
            let (pages, warnings) = parse_first_pages(&body).unwrap();

            // Then
            assert_eq!(
                warnings,
                vec!["GitHub: Resource protected by organization SAML enforcement.".to_string()]
            );
            assert_eq!(page_of(&pages, Source::Authored).prs.len(), 2);
        }

        #[test]
        fn it_fails_with_what_github_reported_when_there_is_no_data() {
            // Given
            let body = r#"{"errors":[{"message":"Something broke"}]}"#;

            // When
            let result = parse_first_pages(body);

            // Then
            assert_eq!(
                result.unwrap_err(),
                ApiError::GraphQl("Something broke".into())
            );
        }

        #[test]
        fn it_names_the_orgs_whose_sso_is_not_authorized() {
            // Given
            let sso = response(200)
                .with_header("x-github-sso", "partial-results; organizations=1001,999");

            // When
            let warning = sso_warning(&sso, &orgs(), "github.com");

            // Then
            assert_eq!(
                warning.as_deref(),
                Some(
                    "SSO not authorized for: acme, org #999. Authorize at https://github.com/orgs/acme/sso"
                )
            );
        }

        #[test]
        fn it_still_warns_when_no_sso_org_is_known() {
            // Given (unauthorized SAML orgs can be hidden from the viewer's org list)
            let sso =
                response(200).with_header("x-github-sso", "partial-results; organizations=999");

            // When
            let warning = sso_warning(&sso, &orgs(), "github.com");

            // Then
            assert_eq!(
                warning.as_deref(),
                Some("SSO not authorized for: org #999. Authorize your token for SSO on GitHub.")
            );
        }

        #[test]
        fn it_does_not_warn_without_the_sso_header() {
            // Given
            let plain = response(200);

            // When
            let warning = sso_warning(&plain, &orgs(), "github.com");

            // Then
            assert_eq!(warning, None);
        }
    }

    mod github_values {
        use super::*;

        fn ci_of(rollup_state: &str) -> Ci {
            pr_with_rollup(serde_json::json!({"state": rollup_state})).ci
        }

        #[test]
        fn it_reads_a_check_error_as_failing_ci() {
            // Given
            let rollup_state = "ERROR";

            // When
            let ci = ci_of(rollup_state);

            // Then
            assert_eq!(ci, Ci::Failure);
        }

        #[test]
        fn it_reads_an_expected_check_as_running_ci() {
            // Given (EXPECTED: a required check that hasn't reported yet)
            let rollup_state = "EXPECTED";

            // When
            let ci = ci_of(rollup_state);

            // Then
            assert_eq!(ci, Ci::Pending);
        }

        #[test]
        fn it_reads_a_check_state_it_does_not_know_as_no_ci() {
            // Given (GitHub may add states later)
            let rollup_state = "SOMETHING_NEW";

            // When
            let ci = ci_of(rollup_state);

            // Then
            assert_eq!(ci, Ci::None);
        }

        #[test]
        fn it_reads_a_review_decision_it_does_not_know_as_none_without_falling_back() {
            // Given
            let review_decision = Some("SOMETHING_NEW");

            // When
            let decision = decision_of(review_decision, &["APPROVED"]);

            // Then
            assert_eq!(decision, ReviewDecision::None);
        }

        #[test]
        fn it_reads_a_mergeable_state_it_does_not_know_as_unknown() {
            // Given
            let fields = serde_json::json!({"mergeable": "SOMETHING_NEW"});

            // When
            let pr = own_pr(fields);

            // Then
            assert_eq!(pr.mergeable, Mergeable::Unknown);
        }
    }
}

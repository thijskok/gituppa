use crate::model::Source;

/// The GitHub search for one source. With `team_requests`, review requests include those
/// sent to your teams. The most recently updated come first, so a search cut short by
/// paging keeps those.
pub fn search_query(source: Source, team_requests: bool) -> String {
    let filter = match source {
        Source::ReviewRequested if team_requests => "review-requested:@me",
        Source::ReviewRequested => "user-review-requested:@me",
        Source::Assigned => "assignee:@me",
        Source::Authored => "author:@me",
        Source::Reviewed => "reviewed-by:@me -author:@me",
    };
    format!("is:pr is:open archived:false sort:updated-desc {filter}")
}

/// Who the token belongs to, and their orgs.
pub const VIEWER_QUERY: &str = r#"
query {
  viewer {
    login
    organizations(first: 100) {
      totalCount
      nodes { login databaseId }
    }
  }
}
"#;

/// Two operations that share the PR fields: `FirstPages` runs the four searches in one
/// request, each alias tagging its PRs with one `Source`. `NextPage` fetches one search's
/// next page, for a search with more results than fit on its first.
pub const PR_QUERY: &str = r#"
query FirstPages(
  $login: String!
  $reviewRequested: String!
  $assigned: String!
  $authored: String!
  $reviewed: String!
) {
  reviewRequested: search(query: $reviewRequested, type: ISSUE, first: 50) { ...SearchFields }
  assigned: search(query: $assigned, type: ISSUE, first: 50) { ...SearchFields }
  authored: search(query: $authored, type: ISSUE, first: 50) { ...SearchFields }
  reviewed: search(query: $reviewed, type: ISSUE, first: 50) { ...SearchFields }
}

query NextPage($login: String!, $search: String!, $after: String!) {
  search(query: $search, type: ISSUE, first: 50, after: $after) { ...SearchFields }
}

fragment SearchFields on SearchResultItemConnection {
  issueCount
  pageInfo { hasNextPage endCursor }
  nodes { ...PrFields }
}

fragment PrFields on PullRequest {
  url
  number
  title
  isDraft
  updatedAt
  reviewDecision
  mergeable
  author { login }
  repository { nameWithOwner }
  commits(last: 1) {
    nodes {
      commit {
        committedDate
        statusCheckRollup {
          state
          contexts(first: 0) {
            checkRunCount
            checkRunCountsByState { state count }
            statusContextCount
            statusContextCountsByState { state count }
          }
        }
      }
    }
  }
  reviewRequests(first: 20) {
    nodes {
      requestedReviewer {
        ... on User { login }
        ... on Bot { login }
        ... on Mannequin { login }
        ... on Team { slug }
      }
    }
  }
  latestReviews(first: 20) {
    nodes { state author { login } }
  }
  # Approvals and change requests only: a later plain comment must not hide them.
  latestOpinionatedReviews(first: 20) {
    nodes { state }
  }
  # Submitted reviews only: a pending draft review has no submittedAt.
  reviews(last: 1, author: $login, states: [APPROVED, CHANGES_REQUESTED, COMMENTED, DISMISSED]) {
    nodes { submittedAt }
  }
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_searches_review_requests_sent_to_you_personally() {
        // Given
        let team_requests = false;

        // When
        let query = search_query(Source::ReviewRequested, team_requests);

        // Then
        assert_eq!(
            query,
            "is:pr is:open archived:false sort:updated-desc user-review-requested:@me"
        );
    }

    #[test]
    fn it_includes_your_teams_review_requests_when_asked() {
        // Given
        let team_requests = true;

        // When
        let query = search_query(Source::ReviewRequested, team_requests);

        // Then
        assert_eq!(
            query,
            "is:pr is:open archived:false sort:updated-desc review-requested:@me"
        );
    }

    #[test]
    fn it_searches_prs_assigned_to_you() {
        // Given
        let team_requests = false;

        // When
        let query = search_query(Source::Assigned, team_requests);

        // Then
        assert_eq!(
            query,
            "is:pr is:open archived:false sort:updated-desc assignee:@me"
        );
    }

    #[test]
    fn it_searches_prs_you_opened() {
        // Given
        let team_requests = false;

        // When
        let query = search_query(Source::Authored, team_requests);

        // Then
        assert_eq!(
            query,
            "is:pr is:open archived:false sort:updated-desc author:@me"
        );
    }

    #[test]
    fn it_searches_prs_you_reviewed_except_your_own() {
        // Given
        let team_requests = false;

        // When
        let query = search_query(Source::Reviewed, team_requests);

        // Then
        assert_eq!(
            query,
            "is:pr is:open archived:false sort:updated-desc reviewed-by:@me -author:@me"
        );
    }

    #[test]
    fn it_does_not_change_other_searches_for_team_requests() {
        // Given
        let team_requests = true;

        // When
        let query = search_query(Source::Authored, team_requests);

        // Then
        assert_eq!(
            query,
            "is:pr is:open archived:false sort:updated-desc author:@me"
        );
    }
}

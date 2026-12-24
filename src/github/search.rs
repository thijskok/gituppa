//! Paging through one search. GitHub returns 50 results a page, so a search with more
//! fetches further pages, up to a limit that keeps each refresh to a few requests.

use super::{ApiError, FetchResult, SearchPage};
use crate::model::Source;

/// The most results read from one search: four pages of 50. Beyond it, a warning says how
/// many were left out.
const MAX_RESULTS: usize = 200;

/// Every result of a search from its first page, fetching the next ones with `next_page`
/// until the search ends or reaches `MAX_RESULTS`. The fetch is passed in so tests don't
/// need GitHub.
pub fn read_all(
    first_page: SearchPage,
    mut next_page: impl FnMut(&str) -> Result<(SearchPage, Vec<String>), ApiError>,
) -> Result<FetchResult, ApiError> {
    let SearchPage {
        source,
        mut prs,
        total,
        mut next_cursor,
    } = first_page;
    let mut warnings = Vec::new();

    while prs.len() < MAX_RESULTS
        && let Some(cursor) = next_cursor.take()
    {
        let (page, page_warnings) = next_page(&cursor)?;
        prs.extend(page.prs);
        warnings.extend(page_warnings);
        next_cursor = page.next_cursor;
    }

    if next_cursor.is_some() {
        warnings.push(left_out_warning(source, prs.len(), total));
    }
    Ok(FetchResult { prs, warnings })
}

fn left_out_warning(source: Source, shown: usize, total: usize) -> String {
    let searched = match source {
        Source::ReviewRequested => "review requests",
        Source::Assigned => "pull requests assigned to you",
        Source::Authored => "pull requests you opened",
        Source::Reviewed => "pull requests you reviewed",
    };
    format!("Showing the latest {shown} of {total} {searched}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::pr;

    /// A page of `count` PRs from the "reviewed by me" search, numbered from `first`.
    fn page(first: u64, count: u64, next_cursor: Option<&str>) -> SearchPage {
        SearchPage {
            source: Source::Reviewed,
            prs: (first..first + count)
                .map(|number| pr(&format!("https://x/{number}")).numbered(number))
                .collect(),
            total: 340,
            next_cursor: next_cursor.map(str::to_string),
        }
    }

    /// Answers each next-page request with 50 more PRs, up to `page_count` pages in all.
    fn next_pages_up_to(
        page_count: u64,
    ) -> impl FnMut(&str) -> Result<(SearchPage, Vec<String>), ApiError> {
        move |cursor| {
            let number: u64 = cursor.parse().unwrap();
            let is_last = number + 1 == page_count;
            let next = (!is_last).then(|| (number + 1).to_string());
            Ok((page(number * 50, 50, next.as_deref()), vec![]))
        }
    }

    #[test]
    fn it_reads_a_single_page_without_another_request() {
        // Given
        let first_page = page(0, 3, None);

        // When
        let search = read_all(first_page, |_| panic!("no next page")).unwrap();

        // Then
        assert_eq!(search.prs.len(), 3);
        assert!(search.warnings.is_empty());
    }

    #[test]
    fn it_follows_the_cursor_to_the_last_page() {
        // Given
        let first_page = page(0, 50, Some("1"));

        // When
        let search = read_all(first_page, next_pages_up_to(3)).unwrap();

        // Then
        assert_eq!(search.prs.len(), 150);
        assert!(search.warnings.is_empty());
    }

    #[test]
    fn it_stops_at_the_limit_and_says_how_many_were_left_out() {
        // Given
        let first_page = page(0, 50, Some("1"));

        // When
        let search = read_all(first_page, next_pages_up_to(7)).unwrap();

        // Then
        assert_eq!(search.prs.len(), MAX_RESULTS);
        assert_eq!(
            search.warnings,
            vec!["Showing the latest 200 of 340 pull requests you reviewed".to_string()]
        );
    }

    #[test]
    fn it_keeps_the_warnings_of_later_pages() {
        // Given
        let first_page = page(0, 50, Some("1"));

        // When
        let search = read_all(first_page, |_| {
            Ok((page(50, 1, None), vec!["GitHub: hidden".to_string()]))
        })
        .unwrap();

        // Then
        assert_eq!(search.warnings, vec!["GitHub: hidden".to_string()]);
    }

    #[test]
    fn it_fails_when_a_later_page_fails() {
        // Given
        let first_page = page(0, 50, Some("1"));

        // When
        let result = read_all(first_page, |_| Err(ApiError::Network("timeout".into())));

        // Then
        assert_eq!(result.unwrap_err(), ApiError::Network("timeout".into()));
    }
}

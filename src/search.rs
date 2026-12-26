//! The text typed after `/`, and which PRs it lets through.

use crate::model::Pr;

/// Narrows the list to PRs whose repo, title or author contain every typed word.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Search {
    text: String,
}

impl Search {
    pub fn text(&self) -> &str {
        &self.text
    }

    /// True for text of only spaces too.
    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty()
    }

    pub fn push(&mut self, character: char) {
        self.text.push(character);
    }

    pub fn pop(&mut self) {
        self.text.pop();
    }

    pub fn clear(&mut self) {
        self.text.clear();
    }

    /// True when every word occurs in the repo, title or author, ignoring case. Each word
    /// may match a different field.
    pub fn matches(&self, pr: &Pr) -> bool {
        let fields = [&pr.repo, &pr.title, &pr.author].map(|field| field.to_lowercase());
        self.text
            .to_lowercase()
            .split_whitespace()
            .all(|word| fields.iter().any(|field| field.contains(word)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::pr;

    fn search_for(text: &str) -> Search {
        let mut search = Search::default();
        text.chars().for_each(|character| search.push(character));
        search
    }

    fn rate_limits() -> Pr {
        pr("a")
            .in_repo("acme/web")
            .titled("Add rate limits")
            .by("jdoe")
    }

    mod matches {
        use super::*;

        #[test]
        fn it_lets_everything_through_without_text() {
            // Given
            let search = search_for("");

            // When
            let result = search.matches(&rate_limits());

            // Then
            assert!(result);
        }

        #[test]
        fn it_matches_the_repo() {
            // Given
            let search = search_for("web");

            // When
            let result = search.matches(&rate_limits());

            // Then
            assert!(result);
        }

        #[test]
        fn it_matches_the_title() {
            // Given
            let search = search_for("rate");

            // When
            let result = search.matches(&rate_limits());

            // Then
            assert!(result);
        }

        #[test]
        fn it_matches_the_author() {
            // Given
            let search = search_for("jdoe");

            // When
            let result = search.matches(&rate_limits());

            // Then
            assert!(result);
        }

        #[test]
        fn it_ignores_case() {
            // Given
            let search = search_for("RATE Limits");

            // When
            let result = search.matches(&rate_limits());

            // Then
            assert!(result);
        }

        #[test]
        fn it_matches_each_word_in_any_field() {
            // Given (repo, author)
            let search = search_for("web jdoe");

            // When
            let result = search.matches(&rate_limits());

            // Then
            assert!(result);
        }

        #[test]
        fn it_needs_every_word_to_match() {
            // Given
            let search = search_for("web alice");

            // When
            let result = search.matches(&rate_limits());

            // Then
            assert!(!result);
        }

        #[test]
        fn it_rejects_text_found_in_no_field() {
            // Given
            let search = search_for("billing");

            // When
            let result = search.matches(&rate_limits());

            // Then
            assert!(!result);
        }
    }

    mod editing {
        use super::*;

        #[test]
        fn it_removes_the_last_character() {
            // Given
            let mut search = search_for("web");

            // When
            search.pop();

            // Then
            assert_eq!(search.text(), "we");
        }

        #[test]
        fn it_counts_only_spaces_as_empty() {
            // Given
            let search = search_for("  ");

            // When
            let result = search.is_empty();

            // Then
            assert!(result);
        }
    }
}

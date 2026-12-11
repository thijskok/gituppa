use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::auth::DEFAULT_HOST;
use crate::grouping::build_sections;
use crate::model::{Pr, Snapshot};

/// Where the cache for `host` lives, in the platform's cache directory: `gituppa/cache.json`
/// for github.com, and a file named after the server for any other, so servers never show
/// each other's PRs.
pub fn default_path(host: &str) -> Option<PathBuf> {
    dirs::cache_dir().map(|cache_directory| cache_directory.join("gituppa").join(file_name(host)))
}

fn file_name(host: &str) -> String {
    if host == DEFAULT_HOST {
        return "cache.json".to_string();
    }
    let safe_host: String = host
        .chars()
        .map(|character| match character {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '.' | '-' => character,
            _ => '_',
        })
        .collect();
    format!("cache-{safe_host}.json")
}

/// What goes on disk: the raw PRs, not their groups. Groups and reasons are rebuilt on
/// load, so a change to the grouping rules never meets stale classifications.
#[derive(Serialize, Deserialize)]
struct CacheFile {
    login: String,
    org_count: usize,
    fetched_at: DateTime<Utc>,
    team_requests: bool,
    warnings: Vec<String>,
    prs: Vec<Pr>,
}

/// Any read or parse failure means "no cache": a bad file is overwritten by the next fetch.
pub fn load(path: &Path) -> Option<Snapshot> {
    let text = fs::read_to_string(path).ok()?;
    let stored: CacheFile = serde_json::from_str(&text).ok()?;
    Some(Snapshot {
        login: stored.login,
        org_count: stored.org_count,
        fetched_at: stored.fetched_at,
        team_requests: stored.team_requests,
        warnings: stored.warnings,
        sections: build_sections(stored.prs),
    })
}

/// Writes to a temp file and renames, so a crash never leaves a half-written cache.
pub fn save(path: &Path, snapshot: &Snapshot) -> io::Result<()> {
    let stored = CacheFile {
        login: snapshot.login.clone(),
        org_count: snapshot.org_count,
        fetched_at: snapshot.fetched_at,
        team_requests: snapshot.team_requests,
        warnings: snapshot.warnings.clone(),
        prs: snapshot
            .sections
            .iter()
            .flat_map(|section| section.entries.iter().map(|entry| entry.pr.clone()))
            .collect(),
    };
    if let Some(directory) = path.parent() {
        fs::create_dir_all(directory)?;
    }
    let temporary_path = path.with_extension("json.tmp");
    fs::write(&temporary_path, serde_json::to_vec(&stored)?)?;
    fs::rename(temporary_path, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Group, Reason};
    use crate::test_support::{pr, section, snapshot_of, temporary_directory, write_file};

    fn saved_snapshot() -> Snapshot {
        snapshot_of(vec![pr("a").review_requested(), pr("b").failing_ci()])
            .with_warnings(&["a warning"])
    }

    mod file_names {
        use super::*;

        #[test]
        fn it_keeps_the_plain_name_for_github_com() {
            // When
            let name = file_name("github.com");

            // Then
            assert_eq!(name, "cache.json");
        }

        #[test]
        fn it_names_the_file_after_any_other_server() {
            // When
            let name = file_name("github.acme.com");

            // Then
            assert_eq!(name, "cache-github.acme.com.json");
        }

        #[test]
        fn it_keeps_the_file_name_safe_when_the_host_has_a_port() {
            // When
            let name = file_name("github.acme.com:8443");

            // Then
            assert_eq!(name, "cache-github.acme.com_8443.json");
        }
    }

    mod round_trip {
        use super::*;

        #[test]
        fn it_can_load_a_saved_snapshot() {
            // Given
            let path = temporary_directory("cache-round-trip").join("cache.json");
            save(&path, &saved_snapshot()).unwrap();

            // When
            let loaded = load(&path);

            // Then
            assert_eq!(loaded, Some(saved_snapshot()));
        }

        #[test]
        fn it_creates_missing_folders_and_leaves_no_temp_file() {
            // Given
            let path = temporary_directory("cache-nested")
                .join("a")
                .join("b")
                .join("cache.json");

            // When
            save(&path, &saved_snapshot()).unwrap();

            // Then
            assert!(path.exists());
            assert!(!path.with_extension("json.tmp").exists());
        }

        #[test]
        fn it_regroups_prs_with_the_current_rules_on_load() {
            // Given (stored under MERGE, as an older rule set might have, but CI is failing)
            let stale = Snapshot {
                sections: vec![section(Group::Merge, vec![pr("a").failing_ci()])],
                ..saved_snapshot()
            };
            let path = temporary_directory("cache-regroup").join("cache.json");
            save(&path, &stale).unwrap();

            // When
            let loaded = load(&path).unwrap();

            // Then
            assert_eq!(loaded.sections[0].group, Group::Fix);
            assert_eq!(loaded.sections[0].entries[0].reason, Reason::CiFailing);
        }
    }

    mod unusable_files {
        use super::*;

        fn load_text(name: &str, text: &str) -> Option<Snapshot> {
            load(&write_file(&temporary_directory(name), "cache.json", text))
        }

        #[test]
        fn it_finds_no_cache_when_there_is_no_file() {
            // Given
            let path = temporary_directory("cache-missing").join("cache.json");

            // When
            let loaded = load(&path);

            // Then
            assert_eq!(loaded, None);
        }

        #[test]
        fn it_ignores_a_corrupt_file() {
            // Given
            let text = "{not json";

            // When
            let loaded = load_text("cache-corrupt", text);

            // Then
            assert_eq!(loaded, None);
        }

        #[test]
        fn it_ignores_a_file_from_the_first_version() {
            // Given (v1 stored relationship groups and PRs without sources)
            let text = r#"{"login":"tkok","org_count":2,"fetched_at":"2026-12-06T12:00:00Z","team_requests":false,
                "sections":[{"group":"NeedsReview","prs":[{"url":"u","repo":"acme/api","number":1,"title":"t",
                "author":"jdoe","is_draft":false,"updated_at":"2026-12-06T12:00:00Z","ci":"Success",
                "review_decision":"None","mergeable":"Unknown","head_committed_at":null,"my_last_review_at":null}]}],
                "warnings":[]}"#;

            // When
            let loaded = load_text("cache-v1", text);

            // Then
            assert_eq!(loaded, None);
        }

        #[test]
        fn it_ignores_a_file_that_stored_groups_instead_of_prs() {
            // Given (an older cache stored grouped sections)
            let text = r#"{"login":"tkok","org_count":2,"fetched_at":"2026-12-06T12:00:00Z","team_requests":false,
                "sections":[{"group":"Build","prs":[]}],"warnings":[]}"#;

            // When
            let loaded = load_text("cache-sections", text);

            // Then
            assert_eq!(loaded, None);
        }

        #[test]
        fn it_ignores_a_file_with_missing_fields() {
            // Given
            let text = r#"{"login":"x"}"#;

            // When
            let loaded = load_text("cache-partial", text);

            // Then
            assert_eq!(loaded, None);
        }
    }
}

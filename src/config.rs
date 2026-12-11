//! Settings from `~/.config/gituppa/config.toml`. Every key is optional.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

/// Written on first run, so every option is discoverable. Parses to the defaults.
pub const TEMPLATE: &str = r#"# GitUppa configuration. Remove the # in front of a line to change it.

# Only show PRs from repositories owned by these organisations or users.
# orgs = ["my-company", "my-username"]

# Start with review requests sent to your teams included (toggle with t).
# team_requests = false

# Refresh automatically every this many seconds (at least 30).
# refresh_secs = 120

# Start in the compact layout: column labels once on top, no rule under each group
# (toggle with v).
# compact = false

# In Rex, let the pane alert you when something needs you.
# notify = true
"#;

/// The user's settings, with defaults for every key the file leaves out.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Owners (orgs or users) to show; empty means all.
    pub orgs: Vec<String>,
    /// Whether to start with review requests sent to your teams included.
    pub team_requests: bool,
    /// Seconds between automatic refreshes. The name is the config file's key.
    pub refresh_secs: u64,
    /// Whether Rex may alert when something needs you.
    pub notify: bool,
    /// Whether to start in the compact layout.
    pub compact: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            orgs: Vec::new(),
            team_requests: false,
            refresh_secs: 120,
            notify: true,
            compact: false,
        }
    }
}

impl Config {
    /// The automatic refresh interval.
    pub fn refresh_interval(&self) -> Duration {
        Duration::from_secs(self.refresh_secs)
    }
}

/// `~/.config/gituppa/config.toml`: the XDG-style path, also on macOS.
pub fn path() -> Option<PathBuf> {
    dirs::home_dir().map(|home| home.join(".config").join("gituppa").join("config.toml"))
}

/// Reads a config file's text, rejecting unknown keys and too short refresh intervals.
pub fn parse(text: &str) -> Result<Config, String> {
    const MIN_REFRESH_SECONDS: u64 = 30;
    let mut config: Config = toml::from_str(text).map_err(|error| error.message().to_string())?;
    // " acme " or "" would silently filter everything out.
    config.orgs = config
        .orgs
        .iter()
        .map(|org| org.trim().to_string())
        .filter(|org| !org.is_empty())
        .collect();
    if config.refresh_secs < MIN_REFRESH_SECONDS {
        return Err(format!(
            "refresh_secs must be at least {MIN_REFRESH_SECONDS}, got {}",
            config.refresh_secs
        ));
    }
    Ok(config)
}

/// Reads the config. A missing file gets the commented template (best effort) and the
/// defaults; a file that can't be read or parsed is an error.
pub fn load(path: &Path) -> Result<Config, String> {
    match fs::read_to_string(path) {
        Ok(text) => parse(&text),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            write_template(path);
            Ok(Config::default())
        }
        Err(error) => Err(error.to_string()),
    }
}

/// Failing to write the template doesn't matter: the defaults still apply.
fn write_template(path: &Path) {
    if let Some(directory) = path.parent() {
        let _ = fs::create_dir_all(directory);
    }
    let _ = fs::write(path, TEMPLATE);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{temporary_directory, write_file};

    mod parsing {
        use super::*;

        #[test]
        fn it_uses_the_defaults_for_an_empty_file() {
            // Given
            let text = "";

            // When
            let config = parse(text);

            // Then
            assert_eq!(config, Ok(Config::default()));
        }

        #[test]
        fn it_reads_every_setting() {
            // Given
            let text = r#"
                orgs = ["acme", "tkok"]
                team_requests = true
                refresh_secs = 300
                notify = false
                compact = true
            "#;

            // When
            let config = parse(text).unwrap();

            // Then
            assert_eq!(config.orgs, vec!["acme", "tkok"]);
            assert!(config.team_requests);
            assert_eq!(config.refresh_interval(), Duration::from_secs(300));
            assert!(!config.notify);
            assert!(config.compact);
        }

        #[test]
        fn it_trims_org_names_and_drops_blank_ones() {
            // Given (" acme " or "" would otherwise filter out everything)
            let text = r#"orgs = [" acme ", "", "globex"]"#;

            // When
            let config = parse(text).unwrap();

            // Then
            assert_eq!(config.orgs, vec!["acme", "globex"]);
        }

        #[test]
        fn it_parses_the_template_to_the_defaults() {
            // Given
            let text = TEMPLATE;

            // When
            let config = parse(text);

            // Then
            assert_eq!(config, Ok(Config::default()));
        }

        #[test]
        fn it_cannot_parse_an_unknown_setting() {
            // Given
            let text = "beeep = false";

            // When
            let error = parse(text).unwrap_err();

            // Then
            assert!(error.contains("beeep"), "{error}");
        }

        #[test]
        fn it_cannot_parse_a_refresh_interval_below_the_minimum() {
            // Given
            let text = "refresh_secs = 5";

            // When
            let error = parse(text).unwrap_err();

            // Then
            assert!(
                error.contains("refresh_secs") && error.contains("30"),
                "{error}"
            );
        }

        #[test]
        fn it_cannot_parse_invalid_toml() {
            // Given
            let text = "orgs = [";

            // When
            let result = parse(text);

            // Then
            assert!(result.is_err());
        }
    }

    mod loading {
        use super::*;

        #[test]
        fn it_reads_an_existing_file() {
            // Given
            let path = write_file(
                &temporary_directory("config-existing"),
                "config.toml",
                "notify = false",
            );

            // When
            let config = load(&path).unwrap();

            // Then
            assert!(!config.notify);
        }

        #[test]
        fn it_writes_the_template_and_uses_the_defaults_when_the_file_is_missing() {
            // Given
            let path = temporary_directory("config-missing")
                .join("gituppa")
                .join("config.toml");

            // When
            let config = load(&path);

            // Then
            assert_eq!(config, Ok(Config::default()));
            assert_eq!(fs::read_to_string(&path).unwrap(), TEMPLATE);
        }

        #[test]
        fn it_cannot_load_a_directory_in_place_of_the_file() {
            // Given
            let path = temporary_directory("config-directory").join("config.toml");
            fs::create_dir_all(&path).unwrap();

            // When
            let result = load(&path);

            // Then
            assert!(result.is_err());
            assert!(path.is_dir(), "no template written over it");
        }

        #[cfg(unix)]
        #[test]
        fn it_cannot_load_from_an_unreadable_folder() {
            // Given
            use std::os::unix::fs::PermissionsExt;
            let directory = temporary_directory("config-locked");
            let path = write_file(&directory, "config.toml", "notify = false");
            fs::set_permissions(&directory, fs::Permissions::from_mode(0o000)).unwrap();
            if fs::read_dir(&directory).is_ok() {
                // Running as root, which ignores permissions: nothing to test here.
                fs::set_permissions(&directory, fs::Permissions::from_mode(0o755)).unwrap();
                return;
            }

            // When
            let result = load(&path);

            // Then
            fs::set_permissions(&directory, fs::Permissions::from_mode(0o755)).unwrap();
            assert!(result.is_err(), "{result:?}");
        }
    }
}

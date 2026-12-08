use std::fmt;
use std::process::Command;

/// Where the token came from, so error messages can say what to fix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenSource {
    /// An environment variable, by name.
    Env(&'static str),
    /// The GitHub CLI's login (`gh auth token`).
    Gh,
    /// No token: demo mode shows made-up PRs.
    Demo,
}

impl fmt::Display for TokenSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TokenSource::Env(_) => write!(f, "env"),
            TokenSource::Gh => write!(f, "gh"),
            TokenSource::Demo => write!(f, "demo"),
        }
    }
}

/// The kind of GitHub token, told apart by its prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    OAuth,
    Classic,
    FineGrained,
    /// A GitHub App installation token, such as the one GitHub Actions provides.
    Installation,
    Unknown,
}

impl TokenKind {
    /// The kind that `token`'s prefix announces.
    pub fn from_token(token: &str) -> TokenKind {
        const PREFIXES: [(&str, TokenKind); 4] = [
            ("gho_", TokenKind::OAuth),
            ("ghp_", TokenKind::Classic),
            ("github_pat_", TokenKind::FineGrained),
            ("ghs_", TokenKind::Installation),
        ];
        PREFIXES
            .iter()
            .find(|(prefix, _)| token.starts_with(prefix))
            .map_or(TokenKind::Unknown, |(_, kind)| *kind)
    }

    /// The kind as it reads in the UI.
    pub fn label(self) -> &'static str {
        match self {
            TokenKind::OAuth => "OAuth",
            TokenKind::Classic => "classic PAT",
            TokenKind::FineGrained => "fine-grained PAT",
            TokenKind::Installation => "Actions token",
            TokenKind::Unknown => "unknown token",
        }
    }

    /// Tokens that can be scoped to a single owner, so search silently returns fewer results.
    pub fn is_limited(self) -> bool {
        matches!(self, TokenKind::FineGrained | TokenKind::Installation)
    }
}

/// The token GitUppa talks to GitHub with, and what is known about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub value: String,
    pub source: TokenSource,
    pub kind: TokenKind,
    /// Whether `gh auth token` would also work. Only probed for limited env tokens.
    pub gh_available: bool,
}

/// Finds a token: `GITHUB_TOKEN`, then `GH_TOKEN`, then the gh login. Empty variables are
/// skipped. The lookups are passed in so tests don't touch the real environment.
pub fn resolve(
    env: impl Fn(&str) -> Option<String>,
    gh: impl Fn() -> Option<String>,
) -> Option<Token> {
    const ENV_VARS: [&str; 2] = ["GITHUB_TOKEN", "GH_TOKEN"];
    for name in ENV_VARS {
        let Some(value) = env(name).filter(|value| !value.is_empty()) else {
            continue;
        };
        let kind = TokenKind::from_token(&value);
        let gh_available = kind.is_limited() && gh().is_some();
        return Some(Token {
            value,
            source: TokenSource::Env(name),
            kind,
            gh_available,
        });
    }

    let value = gh()?;
    Some(Token {
        kind: TokenKind::from_token(&value),
        value,
        source: TokenSource::Gh,
        gh_available: true,
    })
}

/// Finds a token in the real environment and gh.
pub fn resolve_from_system() -> Option<Token> {
    resolve(|name| std::env::var(name).ok(), gh_token)
}

/// Runs `gh auth token`. None when gh is missing, fails, or prints nothing.
pub fn gh_token() -> Option<String> {
    let output = Command::new("gh").args(["auth", "token"]).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let token = String::from_utf8(output.stdout).ok()?.trim().to_string();
    (!token.is_empty()).then_some(token)
}

/// A warning for tokens that may only see one org, with a way out when gh would work.
pub fn limited_token_warning(token: &Token) -> Option<String> {
    let token_name = match token.kind {
        TokenKind::FineGrained => "fine-grained token",
        TokenKind::Installation => "Actions token",
        TokenKind::OAuth | TokenKind::Classic | TokenKind::Unknown => return None,
    };
    let mut warning = format!("{token_name}: may only see one org");
    if let (TokenSource::Env(variable), true) = (token.source, token.gh_available) {
        warning.push_str(&format!(" · unset {variable} to use your gh login"));
    }
    Some(warning)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{classic_env_token, fine_grained_env_token};

    /// An environment with only the given variables set.
    fn env_with(variables: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let variables: Vec<(String, String)> = variables
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        move |wanted| {
            variables
                .iter()
                .find(|(name, _)| name == wanted)
                .map(|(_, value)| value.clone())
        }
    }

    fn no_gh() -> Option<String> {
        None
    }

    /// The kind of a token found in GITHUB_TOKEN.
    fn kind_of(value: &str) -> TokenKind {
        resolve(env_with(&[("GITHUB_TOKEN", value)]), no_gh)
            .unwrap()
            .kind
    }

    mod resolving {
        use super::*;

        #[test]
        fn it_prefers_github_token_over_gh_token_and_the_gh_login() {
            // Given
            let env = env_with(&[("GITHUB_TOKEN", "ghp_a"), ("GH_TOKEN", "ghp_b")]);

            // When
            let token = resolve(env, || Some("gho_c".into())).unwrap();

            // Then
            assert_eq!(token.value, "ghp_a");
            assert_eq!(token.source, TokenSource::Env("GITHUB_TOKEN"));
        }

        #[test]
        fn it_uses_gh_token_when_github_token_is_unset() {
            // Given
            let env = env_with(&[("GH_TOKEN", "ghp_b")]);

            // When
            let token = resolve(env, no_gh).unwrap();

            // Then
            assert_eq!(token.value, "ghp_b");
            assert_eq!(token.source, TokenSource::Env("GH_TOKEN"));
        }

        #[test]
        fn it_ignores_an_empty_variable() {
            // Given
            let env = env_with(&[("GITHUB_TOKEN", "")]);

            // When
            let token = resolve(env, || Some("gho_x".into())).unwrap();

            // Then
            assert_eq!(token.source, TokenSource::Gh);
        }

        #[test]
        fn it_falls_back_to_the_gh_login() {
            // Given
            let env = env_with(&[]);

            // When
            let token = resolve(env, || Some("gho_x".into())).unwrap();

            // Then
            assert_eq!(token.value, "gho_x");
            assert_eq!(token.source, TokenSource::Gh);
        }

        #[test]
        fn it_cannot_find_a_token_without_variables_or_a_gh_login() {
            // Given
            let env = env_with(&[]);

            // When
            let token = resolve(env, no_gh);

            // Then
            assert_eq!(token, None);
        }

        #[test]
        fn it_checks_for_a_gh_login_when_the_env_token_is_limited() {
            // Given
            let env = env_with(&[("GITHUB_TOKEN", "github_pat_x")]);

            // When
            let token = resolve(env, || Some("gho_y".into())).unwrap();

            // Then
            assert_eq!(token.value, "github_pat_x");
            assert!(token.gh_available);
        }

        #[test]
        fn it_does_not_run_gh_for_an_env_token_that_sees_every_org() {
            // Given
            let env = env_with(&[("GITHUB_TOKEN", "ghp_x")]);

            // When
            let token = resolve(env, || panic!("gh must not run")).unwrap();

            // Then
            assert!(!token.gh_available);
        }
    }

    mod token_kinds {
        use super::*;

        #[test]
        fn it_recognises_an_oauth_token() {
            // Given
            let value = "gho_1";

            // When
            let kind = kind_of(value);

            // Then
            assert_eq!(kind, TokenKind::OAuth);
        }

        #[test]
        fn it_recognises_a_classic_personal_access_token() {
            // Given
            let value = "ghp_1";

            // When
            let kind = kind_of(value);

            // Then
            assert_eq!(kind, TokenKind::Classic);
        }

        #[test]
        fn it_recognises_a_fine_grained_token() {
            // Given
            let value = "github_pat_1";

            // When
            let kind = kind_of(value);

            // Then
            assert_eq!(kind, TokenKind::FineGrained);
        }

        #[test]
        fn it_recognises_an_actions_token() {
            // Given
            let value = "ghs_1";

            // When
            let kind = kind_of(value);

            // Then
            assert_eq!(kind, TokenKind::Installation);
        }

        #[test]
        fn it_treats_any_other_token_as_unknown() {
            // Given
            let value = "abc";

            // When
            let kind = kind_of(value);

            // Then
            assert_eq!(kind, TokenKind::Unknown);
        }
    }

    mod limited_token_warnings {
        use super::*;

        #[test]
        fn it_warns_that_a_fine_grained_token_may_see_one_org() {
            // Given
            let token = fine_grained_env_token(false);

            // When
            let warning = limited_token_warning(&token);

            // Then
            assert_eq!(
                warning.as_deref(),
                Some("fine-grained token: may only see one org")
            );
        }

        #[test]
        fn it_suggests_the_gh_login_when_one_is_available() {
            // Given
            let token = fine_grained_env_token(true);

            // When
            let warning = limited_token_warning(&token);

            // Then
            assert_eq!(
                warning.as_deref(),
                Some(
                    "fine-grained token: may only see one org · unset GITHUB_TOKEN to use your gh login"
                )
            );
        }

        #[test]
        fn it_names_the_variable_an_actions_token_came_from() {
            // Given
            let token = Token {
                value: "ghs_x".into(),
                source: TokenSource::Env("GH_TOKEN"),
                kind: TokenKind::Installation,
                gh_available: true,
            };

            // When
            let warning = limited_token_warning(&token);

            // Then
            assert_eq!(
                warning.as_deref(),
                Some("Actions token: may only see one org · unset GH_TOKEN to use your gh login")
            );
        }

        #[test]
        fn it_does_not_warn_about_a_token_that_sees_every_org() {
            // Given
            let token = classic_env_token("GITHUB_TOKEN");

            // When
            let warning = limited_token_warning(&token);

            // Then
            assert_eq!(warning, None);
        }
    }
}

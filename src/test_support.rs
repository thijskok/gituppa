//! Builders shared by the unit tests: named states instead of struct-update noise, so a
//! test's Given reads as what it sets up (`pr("a").draft().failing_ci()`).

use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Duration, Utc};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::{Buffer, Cell};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use unicode_width::UnicodeWidthStr;

use crate::app::{Action, App, SnapshotOrigin};
use crate::auth::{Token, TokenKind, TokenSource};
use crate::config::Config;
use crate::github::{Org, RawResponse, Viewer};
use crate::grouping::{build_sections, classify};
use crate::model::{
    Checks, Ci, Entry, Group, Mergeable, Pr, ReviewDecision, Section, Snapshot, Source,
};

/// A fixed "now", so ages in tests are stable.
pub fn now() -> DateTime<Utc> {
    DateTime::parse_from_rfc3339("2026-12-06T12:00:00Z")
        .unwrap()
        .into()
}

// PRs

/// An open PR by "jdoe" in acme/api, found by your "authored" search: green CI,
/// mergeability unknown, no reviews, updated a minute ago.
pub fn pr(url: &str) -> Pr {
    Pr {
        url: url.to_string(),
        review_url: format!("{url}/files"),
        checks_url: format!("{url}/checks"),
        repo: "acme/api".into(),
        number: 1,
        title: format!("PR {url}"),
        author: "jdoe".into(),
        sources: vec![Source::Authored],
        is_draft: false,
        updated_at: now() - Duration::minutes(1),
        ci: Ci::Success,
        checks: None,
        review_decision: ReviewDecision::None,
        requested_reviewers: vec![],
        review_count: 0,
        mergeable: Mergeable::Unknown,
        head_committed_at: None,
        my_last_review_at: None,
    }
}

/// Named states for a test PR. Each returns the changed PR, so states chain.
impl Pr {
    pub fn draft(mut self) -> Self {
        self.is_draft = true;
        self
    }

    pub fn failing_ci(mut self) -> Self {
        self.ci = Ci::Failure;
        self
    }

    pub fn pending_ci(mut self) -> Self {
        self.ci = Ci::Pending;
        self
    }

    /// CI running, with `done` of `total` checks finished.
    pub fn running_checks(mut self, done: u32, total: u32) -> Self {
        self.ci = Ci::Pending;
        self.checks = Some(Checks { done, total });
        self
    }

    pub fn without_ci(mut self) -> Self {
        self.ci = Ci::None;
        self
    }

    pub fn approved(mut self) -> Self {
        self.review_decision = ReviewDecision::Approved;
        self
    }

    pub fn changes_requested(mut self) -> Self {
        self.review_decision = ReviewDecision::ChangesRequested;
        self
    }

    /// A review request to mira is still open.
    pub fn awaiting_review(self) -> Self {
        self.awaiting_review_from(&["mira"])
    }

    pub fn awaiting_review_from(mut self, reviewers: &[&str]) -> Self {
        self.requested_reviewers = reviewers
            .iter()
            .map(|reviewer| reviewer.to_string())
            .collect();
        self
    }

    pub fn with_reviews(mut self, count: u32) -> Self {
        self.review_count = count;
        self
    }

    pub fn mergeable(mut self) -> Self {
        self.mergeable = Mergeable::Mergeable;
        self
    }

    pub fn conflicting(mut self) -> Self {
        self.mergeable = Mergeable::Conflicting;
        self
    }

    /// Found by the "review requested" search only.
    pub fn review_requested(mut self) -> Self {
        self.sources = vec![Source::ReviewRequested];
        self
    }

    /// Found by the "assigned" search only.
    pub fn assigned(mut self) -> Self {
        self.sources = vec![Source::Assigned];
        self
    }

    /// Found by the "reviewed by me" search only.
    pub fn reviewed_by_me(mut self) -> Self {
        self.sources = vec![Source::Reviewed];
        self
    }

    /// Found by the given searches, in this order.
    pub fn found_by(mut self, sources: &[Source]) -> Self {
        self.sources = sources.to_vec();
        self
    }

    /// The author pushed after your last review.
    pub fn with_new_commits_since_my_review(mut self) -> Self {
        self.my_last_review_at = Some(now() - Duration::hours(1));
        self.head_committed_at = Some(now());
        self
    }

    /// Your last review came after the latest commit.
    pub fn with_my_review_after_the_last_commit(mut self) -> Self {
        self.head_committed_at = Some(now() - Duration::hours(2));
        self.my_last_review_at = Some(now() - Duration::hours(1));
        self
    }

    pub fn in_repo(mut self, repo: &str) -> Self {
        self.repo = repo.to_string();
        self
    }

    pub fn numbered(mut self, number: u64) -> Self {
        self.number = number;
        self
    }

    pub fn titled(mut self, title: &str) -> Self {
        self.title = title.to_string();
        self
    }

    pub fn by(mut self, author: &str) -> Self {
        self.author = author.to_string();
        self
    }

    pub fn updated_minutes_ago(mut self, minutes: i64) -> Self {
        self.updated_at = now() - Duration::minutes(minutes);
        self
    }
}

/// PR #812 "Add rate limiter", updated two hours ago.
pub fn rate_limiter_pr() -> Pr {
    pr("https://x/812")
        .numbered(812)
        .titled("Add rate limiter")
        .updated_minutes_ago(120)
}

/// The draft PR #8 "Blog layout", updated ten hours ago.
pub fn blog_draft_pr() -> Pr {
    pr("https://x/8")
        .numbered(8)
        .titled("Blog layout")
        .draft()
        .updated_minutes_ago(600)
}

// Snapshots

/// A snapshot whose groups come from the real grouping rules.
pub fn snapshot_of(prs: Vec<Pr>) -> Snapshot {
    snapshot(build_sections(prs))
}

/// A snapshot for user "tkok" across 4 orgs, fetched now, team requests off.
pub fn snapshot(sections: Vec<Section>) -> Snapshot {
    Snapshot {
        login: "tkok".into(),
        org_count: 4,
        fetched_at: now(),
        team_requests: false,
        sections,
        warnings: vec![],
    }
}

/// A section placed by hand, for rendering tests. Each reason comes from `classify`, so it
/// may not match `group`; the UI shows whatever it is given.
pub fn section(group: Group, prs: Vec<Pr>) -> Section {
    let entries = prs
        .into_iter()
        .map(|pr| Entry {
            reason: classify(&pr).1,
            pr,
        })
        .collect();
    Section { group, entries }
}

/// Named states for a test snapshot.
impl Snapshot {
    pub fn with_warnings(mut self, warnings: &[&str]) -> Self {
        self.warnings = warnings.iter().map(|warning| warning.to_string()).collect();
        self
    }

    pub fn fetched_seconds_ago(mut self, seconds: i64) -> Self {
        self.fetched_at = now() - Duration::seconds(seconds);
        self
    }

    pub fn fetched_hours_ago(mut self, hours: i64) -> Self {
        self.fetched_at = now() - Duration::hours(hours);
        self
    }
}

// Apps

/// An app with the default config and a `gh` token, before any snapshot.
pub fn app() -> App {
    App::new(&gh_token(), &Config::default())
}

/// An app in demo mode.
pub fn demo_app() -> App {
    App::new(&crate::demo::token(), &Config::default())
}

/// An app talking to the GitHub Enterprise server github.acme.com, with a `gh` token.
pub fn enterprise_app() -> App {
    let token = Token {
        host: "github.acme.com".into(),
        ..gh_token()
    };
    App::new(&token, &Config::default())
}

/// An app with the given config and a `gh` token.
pub fn app_with(config: &Config) -> App {
    App::new(&gh_token(), config)
}

/// Test steps for an app, all through its real entry points.
impl App {
    pub fn showing(mut self, snapshot: Snapshot) -> Self {
        self.apply_snapshot(snapshot, SnapshotOrigin::Live);
        self
    }

    pub fn showing_cached(mut self, snapshot: Snapshot) -> Self {
        self.apply_snapshot(snapshot, SnapshotOrigin::Cache);
        self
    }

    pub fn with_help_open(mut self) -> Self {
        self.press(KeyCode::Char('?'));
        self
    }

    pub fn press(&mut self, code: KeyCode) -> Action {
        self.handle_key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    /// Presses a key per character, as typing does.
    pub fn type_text(&mut self, text: &str) {
        text.chars().for_each(|character| {
            self.press(KeyCode::Char(character));
        });
    }

    /// Types `text` after `/` and presses Enter, leaving the search on.
    pub fn searched_for(mut self, text: &str) -> Self {
        self.press(KeyCode::Char('/'));
        self.type_text(text);
        self.press(KeyCode::Enter);
        self
    }

    pub fn press_ctrl(&mut self, letter: char) -> Action {
        self.handle_key(KeyEvent::new(KeyCode::Char(letter), KeyModifiers::CONTROL))
    }

    pub fn selected_url(&self) -> Option<&str> {
        self.selected_pr().map(|pr| pr.url.as_str())
    }
}

/// An app showing the rate limiter PR under AWAITING YOUR REVIEW and the blog draft under
/// IN PROGRESS.
pub fn review_and_draft_app() -> App {
    app().showing(snapshot(vec![
        section(Group::Review, vec![rate_limiter_pr()]),
        section(Group::Build, vec![blog_draft_pr()]),
    ]))
}

// Config and tokens

/// The default config, ready for named states.
pub fn config() -> Config {
    Config::default()
}

/// Named states for a test config.
impl Config {
    pub fn with_orgs(mut self, orgs: &[&str]) -> Self {
        self.orgs = orgs.iter().map(|org| org.to_string()).collect();
        self
    }

    pub fn refreshing_every(mut self, seconds: u64) -> Self {
        self.refresh_secs = seconds;
        self
    }

    pub fn with_team_requests(mut self) -> Self {
        self.team_requests = true;
        self
    }

    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }
}

/// A `gh` OAuth token, the most common setup.
pub fn gh_token() -> Token {
    Token {
        value: "gho_x".into(),
        host: "github.com".into(),
        source: TokenSource::Gh,
        kind: TokenKind::OAuth,
        gh_available: true,
    }
}

/// A classic personal access token from the given environment variable.
pub fn classic_env_token(variable: &'static str) -> Token {
    Token {
        value: "ghp_x".into(),
        host: "github.com".into(),
        source: TokenSource::Env(variable),
        kind: TokenKind::Classic,
        gh_available: false,
    }
}

/// A fine-grained token from GITHUB_TOKEN, with `gh` available or not.
pub fn fine_grained_env_token(gh_available: bool) -> Token {
    Token {
        value: "github_pat_x".into(),
        host: "github.com".into(),
        source: TokenSource::Env("GITHUB_TOKEN"),
        kind: TokenKind::FineGrained,
        gh_available,
    }
}

// GitHub

/// A recorded GitHub response from tests/fixtures.
pub fn fixture(name: &str) -> String {
    fs::read_to_string(format!("tests/fixtures/{name}")).unwrap()
}

/// An HTTP response with no headers and an empty body, ready for named states.
pub fn response(status: u16) -> RawResponse {
    RawResponse {
        status,
        headers: vec![],
        body: String::new(),
    }
}

/// Named states for a test response.
impl RawResponse {
    pub fn with_header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }

    pub fn with_body(mut self, body: &str) -> Self {
        self.body = body.to_string();
        self
    }
}

/// The two orgs from the viewer fixture.
pub fn orgs() -> Vec<Org> {
    vec![
        Org {
            login: "acme".into(),
            id: 1001,
        },
        Org {
            login: "globex".into(),
            id: 1002,
        },
    ]
}

/// User "tkok" in the two fixture orgs, with full scopes and no warnings.
pub fn viewer() -> Viewer {
    Viewer {
        login: "tkok".into(),
        orgs: orgs(),
        org_count: 2,
        scopes: Some(vec!["repo".into(), "read:org".into()]),
        warnings: vec![],
    }
}

/// Named states for a test viewer.
impl Viewer {
    pub fn with_scopes(mut self, scopes: &[&str]) -> Self {
        self.scopes = Some(scopes.iter().map(|scope| scope.to_string()).collect());
        self
    }

    pub fn without_scope_header(mut self) -> Self {
        self.scopes = None;
        self
    }

    pub fn with_warning(mut self, warning: &str) -> Self {
        self.warnings.push(warning.to_string());
        self
    }
}

// Screens

/// What `ui::draw` put on a test terminal.
pub struct Screen {
    buffer: Buffer,
}

/// Draws the app once on a terminal of the given size.
pub fn render(app: &mut App, width: u16, height: u16) -> Screen {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal
        .draw(|frame| crate::ui::draw(frame, app, now()))
        .unwrap();
    Screen {
        buffer: terminal.backend().buffer().clone(),
    }
}

impl Screen {
    /// The screen as text. A wide character's continuation cell is skipped, so emoji read
    /// as they look.
    pub fn text(&self) -> String {
        (0..self.buffer.area.height)
            .map(|row| self.line(row))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The first line: the frame's top border with its titles.
    pub fn top_border(&self) -> String {
        self.line(0)
    }

    /// The line above the bottom border: the key hints.
    pub fn footer(&self) -> String {
        self.line(self.buffer.area.height.saturating_sub(2))
    }

    /// The first line that contains `marker`.
    pub fn row_containing(&self, marker: &str) -> String {
        self.text()
            .lines()
            .find(|line| line.contains(marker))
            .unwrap_or_else(|| panic!("no line contains {marker:?}:\n{}", self.text()))
            .to_string()
    }

    /// The cell where `marker` first starts, for checking colors and modifiers.
    pub fn cell_at(&self, marker: &str) -> &Cell {
        (0..self.buffer.area.height)
            .find_map(|row| self.cell_in_row(row, marker))
            .unwrap_or_else(|| panic!("{marker:?} is not on screen:\n{}", self.text()))
    }

    /// The cell where `marker` starts on the first line containing `row_marker`, so a
    /// symbol used elsewhere (like `·` in the top border) can't match instead.
    pub fn cell_at_in_row(&self, row_marker: &str, marker: &str) -> &Cell {
        (0..self.buffer.area.height)
            .filter(|row| self.line(*row).contains(row_marker))
            .find_map(|row| self.cell_in_row(row, marker))
            .unwrap_or_else(|| {
                panic!(
                    "{marker:?} is not on the {row_marker:?} line:\n{}",
                    self.text()
                )
            })
    }

    fn cell_in_row(&self, row: u16, marker: &str) -> Option<&Cell> {
        let line = self.line(row);
        let mut column = 0;
        let mut byte_offset = 0;
        while column < self.buffer.area.width {
            if line[byte_offset..].starts_with(marker) {
                return Some(&self.buffer[(column, row)]);
            }
            let symbol = self.buffer[(column, row)].symbol();
            byte_offset += symbol.len();
            column += symbol.width().max(1) as u16;
        }
        None
    }

    /// Every cell, for checks across the whole screen.
    pub fn cells(&self) -> &[Cell] {
        self.buffer.content()
    }

    fn line(&self, row: u16) -> String {
        let mut line = String::new();
        let mut column = 0;
        while column < self.buffer.area.width {
            let symbol = self.buffer[(column, row)].symbol();
            line.push_str(symbol);
            column += symbol.width().max(1) as u16;
        }
        line
    }
}

// Files

/// An empty directory under the system temp directory, unique to this process and `name`.
pub fn temporary_directory(name: &str) -> PathBuf {
    let directory =
        std::env::temp_dir().join(format!("gituppa-test-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&directory);
    fs::create_dir_all(&directory).unwrap();
    directory
}

/// Writes `contents` to `directory/name` and returns the path.
pub fn write_file(directory: &Path, name: &str, contents: &str) -> PathBuf {
    let path = directory.join(name);
    fs::write(&path, contents).unwrap();
    path
}

use std::time::Duration;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::widgets::ListState;

use crate::APP_NAME;
use crate::auth::{DEFAULT_HOST, Token, TokenKind, TokenSource, limited_token_warning};
use crate::config::Config;
use crate::model::{Group, Pr, Reason, Snapshot};
use crate::search::Search;
use crate::worker::Event;

/// One line of the list. Only `Pr` rows are selectable; the rest frame each group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    Header { group: Group, count: usize },
    Rule { group: Group },
    Labels,
    Spacer,
    Pr { section: usize, index: usize },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Nothing for the main loop to do; the app already handled the key.
    None,
    Quit,
    Open(String),
    Copy(String),
    Refresh,
}

/// What key presses do: act on the list, close the help popup, or type into the search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    List,
    Help,
    Search,
}

/// Where the shown snapshot came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapshotOrigin {
    /// Read from disk at startup, so it may be stale or another account's.
    Cache,
    Live,
}

/// Everything the UI shows, and how key presses and worker events change it.
pub struct App {
    /// Owners (orgs or users) to show; empty means all. Matched case-insensitively.
    pub orgs: Vec<String>,
    pub refresh_interval: Duration,
    pub snapshot: Option<Snapshot>,
    pub origin: SnapshotOrigin,
    pub token_source: TokenSource,
    /// The GitHub Enterprise server, or None for github.com.
    pub enterprise_host: Option<String>,
    pub token_kind: TokenKind,
    pub token_warning: Option<String>,
    pub team_requests: bool,
    /// The team setting of the fetch in flight (or the last one sent).
    in_flight_team_requests: bool,
    pub refreshing: bool,
    /// Latest fetch error; cleared by the next successful snapshot.
    pub error: Option<String>,
    /// A local hiccup (such as no browser), shown until the next key press. Unlike `error`,
    /// it says nothing about GitHub, so it doesn't change the Rex status.
    pub notice: Option<String>,
    pub mode: Mode,
    /// Narrows the list to matching PRs. The snapshot itself keeps every PR.
    pub search: Search,
    /// The selected row, counting the group rows too.
    ///
    /// Always a PR row or None.
    pub list_state: ListState,
    /// Body height in rows, set by the UI every frame.
    pub page_height: usize,
    /// Leaves out each group's rule and labels, with one label row at the top instead.
    pub compact: bool,
}

impl App {
    pub fn new(token: &Token, config: &Config) -> App {
        App {
            orgs: config.orgs.clone(),
            refresh_interval: config.refresh_interval(),
            snapshot: None,
            origin: SnapshotOrigin::Cache,
            token_source: token.source,
            enterprise_host: Some(token.host.clone()).filter(|host| host != DEFAULT_HOST),
            token_kind: token.kind,
            token_warning: limited_token_warning(token),
            team_requests: config.team_requests,
            in_flight_team_requests: config.team_requests,
            refreshing: false,
            error: None,
            notice: None,
            mode: Mode::List,
            search: Search::default(),
            list_state: ListState::default(),
            page_height: 0,
            compact: config.compact,
        }
    }

    /// The list's rows: per group a header, a rule, the column labels and its PRs, with a
    /// spacer between groups. Compact leaves out the rules and shows the labels once, on top.
    /// Only PRs that match the search are listed, and groups left without any are left out.
    pub fn rows(&self) -> Vec<Row> {
        let Some(snapshot) = &self.snapshot else {
            return Vec::new();
        };
        let mut rows = Vec::new();
        for (section_index, section) in snapshot.sections.iter().enumerate() {
            let matching: Vec<usize> = (0..section.entries.len())
                .filter(|&index| self.search.matches(&section.entries[index].pr))
                .collect();
            if matching.is_empty() {
                continue;
            }
            if !rows.is_empty() {
                rows.push(Row::Spacer);
            }
            rows.push(Row::Header {
                group: section.group,
                count: matching.len(),
            });
            if !self.compact {
                rows.push(Row::Rule {
                    group: section.group,
                });
                rows.push(Row::Labels);
            }
            rows.extend(matching.into_iter().map(|index| Row::Pr {
                section: section_index,
                index,
            }));
        }
        if self.compact && !rows.is_empty() {
            rows.splice(0..0, [Row::Labels, Row::Spacer]);
        }
        rows
    }

    pub fn selected_pr(&self) -> Option<&Pr> {
        let row = *self.rows().get(self.list_state.selected()?)?;
        self.pr_at(row)
    }

    /// True while the app waits on GitHub: loading the first snapshot, or refreshing.
    pub fn is_busy(&self) -> bool {
        let loading = self.snapshot.is_none() && self.error.is_none();
        loading || self.refreshing
    }

    /// Shows a new snapshot and keeps the selection on the same PR.
    ///
    /// When that PR is gone, the nearest PR row is selected instead.
    pub fn apply_snapshot(&mut self, snapshot: Snapshot, origin: SnapshotOrigin) {
        let snapshot = self.keep_configured_orgs(snapshot);
        self.keeping_selection(|app| {
            app.snapshot = Some(snapshot);
            app.origin = origin;
            app.refreshing = false;
            app.error = None;
        });
    }

    /// Shows a failed fetch, keeping whatever snapshot is already on screen.
    pub fn apply_error(&mut self, message: String) {
        self.error = Some(message);
        self.refreshing = false;
    }

    /// Marks a refresh as started. Returns false when one is already running.
    pub fn start_refresh(&mut self) -> bool {
        if self.refreshing {
            return false;
        }
        self.refreshing = true;
        self.in_flight_team_requests = self.team_requests;
        true
    }

    /// Applies what the worker reports. Returns true when the caller should send another
    /// refresh: the team setting changed while the fetch was in flight, whether that fetch
    /// succeeded or failed. The new refresh is already marked as started.
    pub fn apply_event(&mut self, event: Event) -> bool {
        match event {
            Event::Viewer(login) => self.apply_viewer(&login),
            Event::Snapshot(snapshot) => self.apply_snapshot(snapshot, SnapshotOrigin::Live),
            Event::Failed(error) => {
                let message = error.message(
                    self.token_source,
                    self.snapshot.is_some(),
                    self.refresh_interval,
                );
                self.apply_error(message);
            }
        }
        if self.refreshing || self.in_flight_team_requests == self.team_requests {
            return false;
        }
        self.start_refresh()
    }

    pub fn open_failed(&mut self) {
        self.notice = Some("Couldn't open browser. Press y to copy the link.".to_string());
    }

    /// The worker thread is gone: say so instead of spinning forever.
    pub fn worker_stopped(&mut self) {
        self.apply_error(format!("Background fetching stopped. Restart {APP_NAME}."));
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> Action {
        if key.kind != KeyEventKind::Press {
            return Action::None;
        }
        self.notice = None;
        let ctrl_c =
            key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl_c {
            return Action::Quit;
        }
        match self.mode {
            Mode::List => self.handle_list_key(key.code),
            Mode::Help => self.handle_help_key(key.code),
            Mode::Search => self.handle_search_key(key),
        }
    }

    fn handle_list_key(&mut self, code: KeyCode) -> Action {
        match code {
            KeyCode::Esc if !self.search.is_empty() => self.clear_search(),
            KeyCode::Char('q') | KeyCode::Esc => Action::Quit,
            KeyCode::Char('?') => {
                self.mode = Mode::Help;
                Action::None
            }
            KeyCode::Char('/') => {
                self.mode = Mode::Search;
                Action::None
            }
            KeyCode::Up | KeyCode::Char('k') => self.step(Direction::Up),
            KeyCode::Down | KeyCode::Char('j') => self.step(Direction::Down),
            KeyCode::PageUp => self.jump(-(self.page_height.max(1) as isize)),
            KeyCode::PageDown => self.jump(self.page_height.max(1) as isize),
            KeyCode::Home => self.jump(isize::MIN),
            KeyCode::End => self.jump(isize::MAX),
            KeyCode::Enter => self.open_selected(),
            KeyCode::Char('y') => self.copy_selected(),
            KeyCode::Char('r') if self.start_refresh() => Action::Refresh,
            KeyCode::Char('t') => self.toggle_team_requests(),
            KeyCode::Char('v') => self.toggle_compact(),
            _ => Action::None,
        }
    }

    /// Any key closes the help popup without acting on it; `q` still quits.
    fn handle_help_key(&mut self, code: KeyCode) -> Action {
        if code == KeyCode::Char('q') {
            return Action::Quit;
        }
        self.mode = Mode::List;
        Action::None
    }

    /// Characters type into the search, so `q`, `j` and the like don't act on the list.
    /// Ctrl and Alt combinations type nothing.
    fn handle_search_key(&mut self, key: KeyEvent) -> Action {
        let plain = key.modifiers.difference(KeyModifiers::SHIFT).is_empty();
        match key.code {
            KeyCode::Char(character) if plain => self.edit_search(|search| search.push(character)),
            KeyCode::Backspace => self.edit_search(Search::pop),
            KeyCode::Up => self.step(Direction::Up),
            KeyCode::Down => self.step(Direction::Down),
            KeyCode::Enter => self.finish_search(),
            KeyCode::Esc => self.clear_search(),
            _ => Action::None,
        }
    }

    /// The PR shown on `row`, or None for rows that frame a group.
    fn pr_at(&self, row: Row) -> Option<&Pr> {
        let Row::Pr { section, index } = row else {
            return None;
        };
        self.snapshot
            .as_ref()?
            .sections
            .get(section)?
            .entries
            .get(index)
            .map(|entry| &entry.pr)
    }

    fn row_of(&self, rows: &[Row], url: &str) -> Option<usize> {
        rows.iter()
            .position(|row| self.pr_at(*row).is_some_and(|pr| pr.url == url))
    }

    /// Drops PRs whose repo owner isn't in `orgs`, and groups left empty by that.
    fn keep_configured_orgs(&self, mut snapshot: Snapshot) -> Snapshot {
        if self.orgs.is_empty() {
            return snapshot;
        }
        let wanted = |repo: &str| {
            let owner = repo.split('/').next().unwrap_or_default();
            self.orgs.iter().any(|org| org.eq_ignore_ascii_case(owner))
        };
        for section in &mut snapshot.sections {
            section.entries.retain(|entry| wanted(&entry.pr.repo));
        }
        snapshot
            .sections
            .retain(|section| !section.entries.is_empty());
        snapshot
    }

    /// Drops a cached snapshot that belongs to another account. Live snapshots are
    /// always for the current viewer.
    fn apply_viewer(&mut self, login: &str) {
        let foreign_cache = self.origin == SnapshotOrigin::Cache
            && self
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot.login != login);
        if foreign_cache {
            self.snapshot = None;
            self.list_state.select(None);
        }
    }

    /// Opens the selected PR, or in demo mode says what it would open: demo links lead
    /// nowhere.
    fn open_selected(&mut self) -> Action {
        let Some(link) = self.link_to_open() else {
            return Action::None;
        };
        if self.token_source != TokenSource::Demo {
            return Action::Open(link);
        }
        self.notice = Some(format!("Demo mode: would open {link}"));
        Action::None
    }

    fn copy_selected(&mut self) -> Action {
        let Some(url) = self.selected_pr().map(|pr| pr.url.clone()) else {
            return Action::None;
        };
        self.notice = Some(format!("Copied {url}"));
        Action::Copy(url)
    }

    /// What Enter opens: the page with the next step on it. That is the "files changed" page
    /// when you're asked to review, the checks page when CI fails, and the PR's main page
    /// otherwise.
    fn link_to_open(&self) -> Option<String> {
        let row = *self.rows().get(self.list_state.selected()?)?;
        let Row::Pr { section, index } = row else {
            return None;
        };
        let section = self.snapshot.as_ref()?.sections.get(section)?;
        let entry = section.entries.get(index)?;
        let pr = &entry.pr;
        let link = match (section.group, entry.reason) {
            (Group::Review, _) => pr.review_url.clone(),
            (_, Reason::CiFailing) => pr.checks_url.clone(),
            _ => pr.url.clone(),
        };
        Some(link)
    }

    /// Switches between the regular and the compact layout, keeping the same PR selected.
    fn toggle_compact(&mut self) -> Action {
        self.keeping_selection(|app| app.compact = !app.compact);
        Action::None
    }

    /// Flips the team-requests setting and refetches with it.
    ///
    /// When a refresh is already running, its result triggers the refetch instead.
    fn toggle_team_requests(&mut self) -> Action {
        self.team_requests = !self.team_requests;
        if !self.start_refresh() {
            return Action::None;
        }
        Action::Refresh
    }

    fn edit_search(&mut self, edit: impl FnOnce(&mut Search)) -> Action {
        self.keeping_selection(|app| edit(&mut app.search));
        Action::None
    }

    /// Back to the list keys with the search on. A search of only spaces is dropped.
    fn finish_search(&mut self) -> Action {
        if self.search.is_empty() {
            self.search.clear();
        }
        self.mode = Mode::List;
        Action::None
    }

    /// Back to the list keys with every PR listed again.
    fn clear_search(&mut self) -> Action {
        self.mode = Mode::List;
        self.edit_search(Search::clear)
    }

    /// Applies `change` to what the list shows, then selects the same PR again. When that
    /// PR is no longer listed, the nearest PR row is selected instead.
    fn keeping_selection(&mut self, change: impl FnOnce(&mut App)) {
        let previous_url = self.selected_pr().map(|pr| pr.url.clone());
        let previous_row = self.list_state.selected().unwrap_or(0);
        change(self);
        let rows = self.rows();
        let same_pr = previous_url.and_then(|url| self.row_of(&rows, &url));
        let selected = same_pr.or_else(|| nearest_pr_row(&rows, previous_row, Direction::Down));
        self.list_state.select(selected);
    }

    /// Moves to the next PR row in `direction`, staying put at either end.
    fn step(&mut self, direction: Direction) -> Action {
        let Some(current) = self.list_state.selected() else {
            return Action::None;
        };
        let rows = self.rows();
        let next = match direction {
            Direction::Down => first_pr_row(&rows, current + 1, Direction::Down),
            Direction::Up => current
                .checked_sub(1)
                .and_then(|from| first_pr_row(&rows, from, Direction::Up)),
        };
        if let Some(next) = next {
            self.list_state.select(Some(next));
        }
        Action::None
    }

    /// Jumps `delta` rows (clamped to the list) and snaps to the nearest PR row.
    ///
    /// The snap prefers the direction of travel.
    fn jump(&mut self, delta: isize) -> Action {
        let Some(current) = self.list_state.selected() else {
            return Action::None;
        };
        let rows = self.rows();
        let last = rows.len().saturating_sub(1);
        let target = current.saturating_add_signed(delta).min(last);
        let direction = if delta < 0 {
            Direction::Up
        } else {
            Direction::Down
        };
        self.list_state
            .select(nearest_pr_row(&rows, target, direction));
        Action::None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Direction {
    Up,
    Down,
}

impl Direction {
    fn reverse(self) -> Direction {
        match self {
            Direction::Up => Direction::Down,
            Direction::Down => Direction::Up,
        }
    }
}

/// The first PR row at or beyond `from` in `direction`.
fn first_pr_row(rows: &[Row], from: usize, direction: Direction) -> Option<usize> {
    let is_pr = |row_index: &usize| matches!(rows[*row_index], Row::Pr { .. });
    match direction {
        Direction::Down => (from..rows.len()).find(is_pr),
        Direction::Up => (0..=from.min(rows.len().checked_sub(1)?)).rev().find(is_pr),
    }
}

/// A PR row near `from`, preferring `direction`, falling back to the other way.
fn nearest_pr_row(rows: &[Row], from: usize, direction: Direction) -> Option<usize> {
    first_pr_row(rows, from, direction).or_else(|| first_pr_row(rows, from, direction.reverse()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::github::ApiError;
    use crate::test_support::{
        app, app_with, config, demo_app, fine_grained_env_token, pr, snapshot, snapshot_of,
    };

    /// REVIEW holds "a" (newest) and "b"; BUILD holds "c".
    fn two_groups() -> Snapshot {
        snapshot_of(vec![
            pr("a").review_requested(),
            pr("b").review_requested().updated_minutes_ago(2),
            pr("c"),
        ])
    }

    fn pr_in(repo: &str) -> Pr {
        pr(repo).in_repo(repo)
    }

    fn offline() -> Event {
        Event::Failed(ApiError::Network("offline".into()))
    }

    fn urls(app: &App) -> Vec<String> {
        let Some(snapshot) = &app.snapshot else {
            return vec![];
        };
        snapshot
            .sections
            .iter()
            .flat_map(|section| section.entries.iter().map(|entry| entry.pr.url.clone()))
            .collect()
    }

    mod startup {
        use super::*;

        #[test]
        fn it_starts_with_team_requests_from_the_config() {
            // Given
            let config = config().with_team_requests();

            // When
            let app = app_with(&config);

            // Then
            assert!(app.team_requests);
        }

        #[test]
        fn it_warns_about_a_fine_grained_token() {
            // Given
            let token = fine_grained_env_token(false);

            // When
            let app = App::new(&token, &config());

            // Then
            assert_eq!(
                app.token_warning.as_deref(),
                Some("fine-grained token: may only see one org")
            );
        }

        #[test]
        fn it_starts_without_a_snapshot() {
            // Given
            let config = config();

            // When
            let app = app_with(&config);

            // Then
            assert!(app.snapshot.is_none());
        }
    }

    mod rows {
        use super::*;

        #[test]
        fn it_frames_each_group_with_a_header_rule_labels_and_spacer() {
            // Given
            let app = app().showing(two_groups());

            // When
            let rows = app.rows();

            // Then
            let pr = |section, index| Row::Pr { section, index };
            assert_eq!(
                rows,
                vec![
                    Row::Header {
                        group: Group::Review,
                        count: 2
                    },
                    Row::Rule {
                        group: Group::Review
                    },
                    Row::Labels,
                    pr(0, 0),
                    pr(0, 1),
                    Row::Spacer,
                    Row::Header {
                        group: Group::Build,
                        count: 1
                    },
                    Row::Rule {
                        group: Group::Build
                    },
                    Row::Labels,
                    pr(1, 0),
                ]
            );
        }
    }

    mod compact_rows {
        use super::*;

        #[test]
        fn it_shows_the_labels_once_on_top_and_no_rules() {
            // Given
            let app = app_with(&config().compact()).showing(two_groups());

            // When
            let rows = app.rows();

            // Then
            let pr = |section, index| Row::Pr { section, index };
            assert_eq!(
                rows,
                vec![
                    Row::Labels,
                    Row::Spacer,
                    Row::Header {
                        group: Group::Review,
                        count: 2
                    },
                    pr(0, 0),
                    pr(0, 1),
                    Row::Spacer,
                    Row::Header {
                        group: Group::Build,
                        count: 1
                    },
                    pr(1, 0),
                ]
            );
        }

        #[test]
        fn it_shows_no_rows_without_prs() {
            // Given
            let app = app_with(&config().compact()).showing(snapshot(vec![]));

            // When
            let rows = app.rows();

            // Then
            assert_eq!(rows, vec![]);
        }

        #[test]
        fn it_switches_layout_with_v_and_keeps_the_selected_pr() {
            // Given
            let mut app = app().showing(two_groups());
            app.press(KeyCode::End);

            // When
            let action = app.press(KeyCode::Char('v'));

            // Then
            assert_eq!(action, Action::None);
            assert!(app.compact);
            assert_eq!(app.selected_url(), Some("c"));
            assert!(!app.rows().contains(&Row::Rule {
                group: Group::Build
            }));
        }
    }

    mod selection {
        use super::*;

        #[test]
        fn it_selects_the_first_pr_when_a_snapshot_arrives() {
            // Given
            let app = app();

            // When
            let app = app.showing(two_groups());

            // Then
            assert_eq!(app.selected_url(), Some("a"));
        }

        #[test]
        fn it_keeps_the_selected_pr_selected_when_it_moves() {
            // Given
            let mut app = app().showing(two_groups());
            app.press(KeyCode::End);

            // When
            let app = app.showing(snapshot_of(vec![pr("c").review_requested(), pr("a")]));

            // Then
            assert_eq!(app.selected_url(), Some("c"));
        }

        #[test]
        fn it_selects_the_pr_on_the_same_row_when_the_selected_one_is_gone() {
            // Given
            let mut app = app().showing(two_groups());
            app.press(KeyCode::Down);

            // When
            let app = app.showing(snapshot_of(vec![
                pr("a").review_requested(),
                pr("x").review_requested().updated_minutes_ago(2),
                pr("y").review_requested().updated_minutes_ago(3),
            ]));

            // Then
            assert_eq!(app.selected_url(), Some("x"));
        }

        #[test]
        fn it_selects_the_last_pr_when_the_list_got_shorter() {
            // Given
            let mut app = app().showing(two_groups());
            app.press(KeyCode::End);

            // When
            let app = app.showing(snapshot_of(vec![pr("a").review_requested()]));

            // Then
            assert_eq!(app.selected_url(), Some("a"));
        }

        #[test]
        fn it_selects_nothing_when_the_list_is_empty() {
            // Given
            let app = app().showing(two_groups());

            // When
            let app = app.showing(snapshot_of(vec![]));

            // Then
            assert_eq!(app.list_state.selected(), None);
        }
    }

    mod org_filter {
        use super::*;

        #[test]
        fn it_shows_only_prs_from_the_configured_orgs() {
            // Given
            let app = app_with(&config().with_orgs(&["acme"]));

            // When
            let app = app.showing(snapshot_of(vec![pr_in("acme/api"), pr_in("globex/web")]));

            // Then
            assert_eq!(urls(&app), vec!["acme/api"]);
        }

        #[test]
        fn it_filters_a_cached_snapshot_too() {
            // Given
            let app = app_with(&config().with_orgs(&["acme"]));

            // When
            let app = app.showing_cached(snapshot_of(vec![pr_in("acme/api"), pr_in("globex/web")]));

            // Then
            assert_eq!(urls(&app), vec!["acme/api"]);
        }

        #[test]
        fn it_matches_org_names_regardless_of_case() {
            // Given
            let app = app_with(&config().with_orgs(&["Acme"]));

            // When
            let app = app.showing(snapshot_of(vec![pr_in("acme/api")]));

            // Then
            assert_eq!(urls(&app), vec!["acme/api"]);
        }

        #[test]
        fn it_leaves_out_groups_the_filter_emptied() {
            // Given
            let app = app_with(&config().with_orgs(&["acme"]));

            // When
            let app = app.showing(snapshot_of(vec![
                pr_in("acme/api").review_requested(),
                pr_in("globex/web").failing_ci(),
            ]));

            // Then
            let groups: Vec<Group> = app
                .snapshot
                .as_ref()
                .unwrap()
                .sections
                .iter()
                .map(|section| section.group)
                .collect();
            assert_eq!(groups, vec![Group::Review]);
        }
    }

    mod navigation {
        use super::*;

        #[test]
        fn it_can_move_to_the_next_pr_across_a_group_heading() {
            // Given
            let mut app = app().showing(two_groups());

            // When
            app.press(KeyCode::Down);
            app.press(KeyCode::Down);

            // Then
            assert_eq!(app.selected_url(), Some("c"));
        }

        #[test]
        fn it_can_move_with_j_and_k() {
            // Given
            let mut app = app().showing(two_groups());

            // When
            app.press(KeyCode::Char('j'));
            app.press(KeyCode::Char('j'));
            app.press(KeyCode::Char('k'));

            // Then
            assert_eq!(app.selected_url(), Some("b"));
        }

        #[test]
        fn it_can_jump_to_the_last_and_first_pr() {
            // Given
            let mut app = app().showing(two_groups());

            // When
            app.press(KeyCode::End);
            let after_end = app.selected_url().map(str::to_string);
            app.press(KeyCode::Home);

            // Then
            assert_eq!(after_end.as_deref(), Some("c"));
            assert_eq!(app.selected_url(), Some("a"));
        }

        #[test]
        fn it_can_page_down_and_up_landing_on_a_pr() {
            // Given (a page of 2 rows lands on the spacer, then on a rule)
            let mut app = app().showing(two_groups());
            app.page_height = 2;

            // When
            app.press(KeyCode::PageDown);
            let after_page_down = app.selected_url().map(str::to_string);
            app.press(KeyCode::PageUp);

            // Then
            assert_eq!(after_page_down.as_deref(), Some("c"));
            assert_eq!(app.selected_url(), Some("b"));
        }

        #[test]
        fn it_does_not_move_past_the_first_or_last_pr() {
            // Given
            let mut app = app().showing(two_groups());

            // When
            app.press(KeyCode::Up);
            let at_top = app.selected_url().map(str::to_string);
            app.press(KeyCode::End);
            app.press(KeyCode::Down);

            // Then
            assert_eq!(at_top.as_deref(), Some("a"));
            assert_eq!(app.selected_url(), Some("c"));
        }

        #[test]
        fn it_never_selects_a_heading_rule_label_or_spacer_row() {
            // Given
            let mut app = app().showing(two_groups());
            let keys = [
                KeyCode::PageDown,
                KeyCode::PageUp,
                KeyCode::Home,
                KeyCode::End,
            ];

            // When
            let mut selected_rows = vec![];
            for page_height in 1..=6 {
                app.page_height = page_height;
                for start in ["a", "b", "c"] {
                    for key in keys {
                        app.press(KeyCode::Home);
                        while app.selected_url() != Some(start) {
                            app.press(KeyCode::Down);
                        }
                        app.press(key);
                        selected_rows.push(app.rows()[app.list_state.selected().unwrap()]);
                    }
                }
            }

            // Then
            assert!(
                selected_rows
                    .iter()
                    .all(|row| matches!(row, Row::Pr { .. }))
            );
        }
    }

    mod opening {
        use super::*;

        #[test]
        fn it_can_open_the_files_changed_page_of_a_pr_to_review() {
            // Given
            let mut app = app().showing(two_groups());

            // When
            let action = app.press(KeyCode::Enter);

            // Then
            assert_eq!(action, Action::Open("a/files".into()));
        }

        #[test]
        fn it_can_open_the_pr_page_of_a_pr_outside_review() {
            // Given
            let mut app = app().showing(two_groups());
            app.press(KeyCode::End);

            // When
            let action = app.press(KeyCode::Enter);

            // Then
            assert_eq!(action, Action::Open("c".into()));
        }

        #[test]
        fn it_can_open_the_checks_page_of_a_pr_with_failing_ci() {
            // Given
            let mut app = app().showing(snapshot_of(vec![pr("d").failing_ci()]));

            // When
            let action = app.press(KeyCode::Enter);

            // Then
            assert_eq!(action, Action::Open("d/checks".into()));
        }

        #[test]
        fn it_does_not_open_anything_when_the_list_is_empty() {
            // Given
            let mut app = app().showing(snapshot_of(vec![]));

            // When
            let action = app.press(KeyCode::Enter);

            // Then
            assert_eq!(action, Action::None);
        }

        #[test]
        fn it_shows_a_notice_not_an_error_when_the_browser_cannot_be_opened() {
            // Given
            let mut app = app().showing(two_groups());

            // When
            app.open_failed();

            // Then
            assert_eq!(
                app.notice.as_deref(),
                Some("Couldn't open browser. Press y to copy the link.")
            );
            assert_eq!(app.error, None);
        }

        #[test]
        fn it_clears_the_notice_on_the_next_key_press() {
            // Given
            let mut app = app().showing(two_groups());
            app.open_failed();

            // When
            app.press(KeyCode::Down);

            // Then
            assert_eq!(app.notice, None);
        }

        #[test]
        fn it_does_not_open_made_up_links_in_demo_mode() {
            // Given
            let mut app = demo_app().showing(two_groups());

            // When
            let action = app.press(KeyCode::Enter);

            // Then
            assert_eq!(action, Action::None);
            assert_eq!(app.notice.as_deref(), Some("Demo mode: would open a/files"));
        }
    }

    mod copying {
        use super::*;

        #[test]
        fn it_copies_the_link_to_the_selected_pr() {
            // Given
            let mut app = app().showing(two_groups());

            // When
            let action = app.press(KeyCode::Char('y'));

            // Then
            assert_eq!(action, Action::Copy("a".into()));
            assert_eq!(app.notice.as_deref(), Some("Copied a"));
        }

        #[test]
        fn it_copies_nothing_when_the_list_is_empty() {
            // Given
            let mut app = app().showing(snapshot_of(vec![]));

            // When
            let action = app.press(KeyCode::Char('y'));

            // Then
            assert_eq!(action, Action::None);
            assert_eq!(app.notice, None);
        }
    }

    mod refreshing {
        use super::*;

        #[test]
        fn it_can_refresh() {
            // Given
            let mut app = app().showing(two_groups());

            // When
            let action = app.press(KeyCode::Char('r'));

            // Then
            assert_eq!(action, Action::Refresh);
            assert!(app.refreshing);
        }

        #[test]
        fn it_can_refresh_again_once_the_snapshot_arrived() {
            // Given
            let mut app = app().showing(two_groups());
            app.press(KeyCode::Char('r'));
            app.apply_event(Event::Snapshot(two_groups()));

            // When
            let action = app.press(KeyCode::Char('r'));

            // Then
            assert_eq!(action, Action::Refresh);
        }

        #[test]
        fn it_cannot_refresh_while_a_refresh_is_running() {
            // Given
            let mut app = app().showing(two_groups());
            app.press(KeyCode::Char('r'));

            // When
            let action = app.press(KeyCode::Char('r'));

            // Then
            assert_eq!(action, Action::None);
        }

        #[test]
        fn it_can_toggle_team_requests() {
            // Given
            let mut app = app().showing(two_groups());

            // When
            let action = app.press(KeyCode::Char('t'));

            // Then
            assert_eq!(action, Action::Refresh);
            assert!(app.team_requests);
        }

        #[test]
        fn it_toggles_team_requests_without_refreshing_while_a_refresh_is_running() {
            // Given
            let mut app = app().showing(two_groups());
            app.press(KeyCode::Char('r'));

            // When
            let action = app.press(KeyCode::Char('t'));

            // Then
            assert_eq!(action, Action::None);
            assert!(app.team_requests);
        }

        #[test]
        fn it_refetches_when_team_requests_changed_during_a_failed_fetch() {
            // Given
            let mut app = app().showing(two_groups());
            app.press(KeyCode::Char('r'));
            app.press(KeyCode::Char('t'));

            // When
            let refetch = app.apply_event(offline());

            // Then
            assert!(refetch);
            assert!(app.refreshing);
        }

        #[test]
        fn it_refetches_when_team_requests_changed_during_a_successful_fetch() {
            // Given
            let mut app = app().showing(two_groups());
            app.press(KeyCode::Char('r'));
            app.press(KeyCode::Char('t'));

            // When
            let refetch = app.apply_event(Event::Snapshot(two_groups()));

            // Then
            assert!(refetch);
        }

        #[test]
        fn it_does_not_refetch_when_team_requests_did_not_change() {
            // Given
            let mut app = app().showing(two_groups());
            app.press(KeyCode::Char('r'));

            // When
            let refetch = app.apply_event(Event::Snapshot(two_groups()));

            // Then
            assert!(!refetch);
            assert!(!app.refreshing);
        }
    }

    mod errors {
        use super::*;

        #[test]
        fn it_keeps_the_list_when_a_fetch_fails() {
            // Given
            let mut app = app().showing(two_groups());
            app.start_refresh();

            // When
            app.apply_event(offline());

            // Then
            assert_eq!(urls(&app), vec!["a", "b", "c"]);
            assert!(!app.refreshing);
            assert_eq!(
                app.error.as_deref(),
                Some("Can't reach GitHub (offline). Showing cached data, retrying in 2m.")
            );
        }

        #[test]
        fn it_mentions_the_configured_refresh_interval_in_a_network_error() {
            // Given
            let mut app = app_with(&config().refreshing_every(300));
            app.start_refresh();

            // When
            app.apply_event(offline());

            // Then
            assert_eq!(
                app.error.as_deref(),
                Some("Can't reach GitHub (offline). Retrying in 5m.")
            );
        }

        #[test]
        fn it_clears_the_error_when_the_next_snapshot_arrives() {
            // Given
            let mut app = app().showing(two_groups());
            app.apply_event(offline());

            // When
            app.apply_event(Event::Snapshot(two_groups()));

            // Then
            assert_eq!(app.error, None);
        }

        #[test]
        fn it_shows_an_error_when_background_fetching_stops() {
            // Given
            let mut app = app().showing(two_groups());
            app.start_refresh();

            // When
            app.worker_stopped();

            // Then
            assert!(!app.refreshing);
            assert_eq!(
                app.error.as_deref(),
                Some("Background fetching stopped. Restart GitUppa.")
            );
        }
    }

    mod busy {
        use super::*;

        #[test]
        fn it_is_busy_while_the_first_snapshot_loads() {
            // Given
            let app = app();

            // When
            let busy = app.is_busy();

            // Then
            assert!(busy);
        }

        #[test]
        fn it_is_busy_while_refreshing() {
            // Given
            let mut app = app().showing(two_groups());
            app.press(KeyCode::Char('r'));

            // When
            let busy = app.is_busy();

            // Then
            assert!(busy);
        }

        #[test]
        fn it_is_not_busy_when_idle() {
            // Given
            let app = app().showing(two_groups());

            // When
            let busy = app.is_busy();

            // Then
            assert!(!busy);
        }

        #[test]
        fn it_is_not_busy_after_the_first_fetch_failed() {
            // Given
            let mut app = app();
            app.start_refresh();
            app.apply_event(offline());

            // When
            let busy = app.is_busy();

            // Then
            assert!(!busy);
        }
    }

    mod viewer {
        use super::*;

        #[test]
        fn it_drops_a_cached_snapshot_of_another_account() {
            // Given
            let mut app = app().showing_cached(two_groups());

            // When
            app.apply_event(Event::Viewer("someone-else".into()));

            // Then
            assert!(app.snapshot.is_none());
            assert_eq!(app.list_state.selected(), None);
        }

        #[test]
        fn it_keeps_a_cached_snapshot_of_the_same_account() {
            // Given
            let mut app = app().showing_cached(two_groups());

            // When
            app.apply_event(Event::Viewer("tkok".into()));

            // Then
            assert!(app.snapshot.is_some());
        }

        #[test]
        fn it_keeps_a_live_snapshot_whatever_the_viewer() {
            // Given
            let mut app = app().showing(two_groups());

            // When
            app.apply_event(Event::Viewer("someone-else".into()));

            // Then
            assert!(app.snapshot.is_some());
        }
    }

    mod searching {
        use super::*;

        /// REVIEW holds "web-1" and "api-1"; BUILD holds "api-2".
        fn web_and_api() -> Snapshot {
            snapshot_of(vec![
                pr("web-1").in_repo("acme/web").review_requested(),
                pr("api-1")
                    .in_repo("acme/api")
                    .review_requested()
                    .updated_minutes_ago(2),
                pr("api-2").in_repo("acme/api"),
            ])
        }

        fn listed_urls(app: &App) -> Vec<String> {
            app.rows()
                .into_iter()
                .filter_map(|row| app.pr_at(row).map(|pr| pr.url.clone()))
                .collect()
        }

        fn header_counts(app: &App) -> Vec<(Group, usize)> {
            app.rows()
                .into_iter()
                .filter_map(|row| match row {
                    Row::Header { group, count } => Some((group, count)),
                    _ => None,
                })
                .collect()
        }

        #[test]
        fn it_narrows_the_list_while_typing() {
            // Given
            let mut app = app().showing(web_and_api());

            // When
            app.press(KeyCode::Char('/'));
            app.type_text("web");

            // Then
            assert_eq!(listed_urls(&app), vec!["web-1"]);
        }

        #[test]
        fn it_counts_only_the_matches_in_each_header() {
            // Given
            let mut app = app().showing(web_and_api());

            // When
            app.press(KeyCode::Char('/'));
            app.type_text("api");

            // Then
            assert_eq!(
                header_counts(&app),
                vec![(Group::Review, 1), (Group::Build, 1)]
            );
        }

        #[test]
        fn it_leaves_out_groups_without_matches() {
            // Given
            let mut app = app().showing(web_and_api());

            // When
            app.press(KeyCode::Char('/'));
            app.type_text("web");

            // Then
            assert_eq!(header_counts(&app), vec![(Group::Review, 1)]);
        }

        #[test]
        fn it_types_letters_that_are_keys_in_the_list() {
            // Given
            let mut app = app().showing(web_and_api());
            app.press(KeyCode::Char('/'));

            // When
            let actions: Vec<Action> = "qyr?"
                .chars()
                .map(|character| app.press(KeyCode::Char(character)))
                .collect();

            // Then
            assert_eq!(actions, vec![Action::None; 4]);
            assert_eq!(app.search.text(), "qyr?");
            assert_eq!(app.mode, Mode::Search);
        }

        #[test]
        fn it_types_no_letter_for_ctrl_or_alt_combinations() {
            // Given
            let mut app = app().showing(web_and_api());
            app.press(KeyCode::Char('/'));
            app.type_text("web");

            // When
            app.press_ctrl('w');
            app.handle_key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::ALT));

            // Then
            assert_eq!(app.search.text(), "web");
        }

        #[test]
        fn it_types_capitals_typed_with_shift() {
            // Given
            let mut app = app().showing(web_and_api());
            app.press(KeyCode::Char('/'));

            // When
            app.handle_key(KeyEvent::new(KeyCode::Char('W'), KeyModifiers::SHIFT));

            // Then
            assert_eq!(app.search.text(), "W");
        }

        #[test]
        fn it_removes_the_last_character_with_backspace() {
            // Given
            let mut app = app().showing(web_and_api());
            app.press(KeyCode::Char('/'));
            app.type_text("webx");

            // When
            app.press(KeyCode::Backspace);

            // Then
            assert_eq!(listed_urls(&app), vec!["web-1"]);
        }

        #[test]
        fn it_moves_among_the_matches_while_typing() {
            // Given
            let mut app = app().showing(web_and_api());
            app.press(KeyCode::Char('/'));
            app.type_text("api");

            // When
            app.press(KeyCode::Down);

            // Then
            assert_eq!(app.selected_url(), Some("api-2"));
        }

        #[test]
        fn it_keeps_the_search_and_acts_on_the_matches_after_enter() {
            // Given
            let mut app = app().showing(web_and_api()).searched_for("api");

            // When
            let action = app.press(KeyCode::Char('y'));

            // Then
            assert_eq!(action, Action::Copy("api-1".into()));
            assert_eq!(listed_urls(&app), vec!["api-1", "api-2"]);
        }

        #[test]
        fn it_drops_a_search_of_only_spaces_on_enter() {
            // Given
            let mut app = app().showing(web_and_api());

            // When
            app = app.searched_for("  ");

            // Then
            assert_eq!(app.search.text(), "");
            assert_eq!(app.mode, Mode::List);
        }

        #[test]
        fn it_adds_to_a_kept_search_after_another_slash() {
            // Given
            let mut app = app().showing(web_and_api()).searched_for("api");

            // When
            app.press(KeyCode::Char('/'));
            app.type_text(" 2");

            // Then
            assert_eq!(listed_urls(&app), vec!["api-2"]);
        }

        #[test]
        fn it_clears_the_search_with_esc_while_typing() {
            // Given
            let mut app = app().showing(web_and_api());
            app.press(KeyCode::Char('/'));
            app.type_text("web");

            // When
            let action = app.press(KeyCode::Esc);

            // Then
            assert_eq!(action, Action::None);
            assert_eq!(app.mode, Mode::List);
            assert_eq!(listed_urls(&app), vec!["web-1", "api-1", "api-2"]);
        }

        #[test]
        fn it_clears_a_kept_search_with_esc_before_quitting_with_it() {
            // Given
            let mut app = app().showing(web_and_api()).searched_for("web");

            // When
            let first = app.press(KeyCode::Esc);
            let second = app.press(KeyCode::Esc);

            // Then
            assert_eq!(first, Action::None);
            assert_eq!(listed_urls(&app), vec!["web-1", "api-1", "api-2"]);
            assert_eq!(second, Action::Quit);
        }

        #[test]
        fn it_keeps_the_selected_pr_when_it_still_matches() {
            // Given
            let mut app = app().showing(web_and_api());
            app.press(KeyCode::End);

            // When
            app = app.searched_for("api");

            // Then
            assert_eq!(app.selected_url(), Some("api-2"));
        }

        #[test]
        fn it_selects_a_match_when_the_selected_pr_stops_matching() {
            // Given (web-1 is selected)
            let app = app().showing(web_and_api());

            // When
            let app = app.searched_for("api");

            // Then
            assert_eq!(app.selected_url(), Some("api-1"));
        }

        #[test]
        fn it_selects_nothing_when_nothing_matches() {
            // Given
            let app = app().showing(web_and_api());

            // When
            let mut app = app.searched_for("billing");

            // Then
            assert_eq!(app.selected_url(), None);
            assert_eq!(app.press(KeyCode::Enter), Action::None);
        }

        #[test]
        fn it_keeps_the_search_when_a_new_snapshot_arrives() {
            // Given
            let app = app().showing(web_and_api()).searched_for("web");

            // When
            let app = app.showing(web_and_api());

            // Then
            assert_eq!(listed_urls(&app), vec!["web-1"]);
        }

        #[test]
        fn it_keeps_the_search_in_the_compact_layout() {
            // Given
            let mut app = app().showing(web_and_api()).searched_for("web");

            // When
            app.press(KeyCode::Char('v'));

            // Then
            assert_eq!(listed_urls(&app), vec!["web-1"]);
        }
    }

    mod help_and_quit {
        use super::*;

        #[test]
        fn it_can_open_help() {
            // Given
            let mut app = app().showing(two_groups());

            // When
            app.press(KeyCode::Char('?'));

            // Then
            assert_eq!(app.mode, Mode::Help);
        }

        #[test]
        fn it_closes_help_on_any_other_key_without_acting_on_it() {
            // Given
            let mut app = app().showing(two_groups()).with_help_open();

            // When
            let action = app.press(KeyCode::Enter);

            // Then
            assert_eq!(action, Action::None);
            assert_eq!(app.mode, Mode::List);
        }

        #[test]
        fn it_closes_help_with_esc_before_quitting_with_it() {
            // Given
            let mut app = app().showing(two_groups()).with_help_open();

            // When
            let first = app.press(KeyCode::Esc);
            let second = app.press(KeyCode::Esc);

            // Then
            assert_eq!(first, Action::None);
            assert_eq!(second, Action::Quit);
        }

        #[test]
        fn it_can_quit_with_q_even_when_help_is_open() {
            // Given
            let mut app = app().showing(two_groups()).with_help_open();

            // When
            let action = app.press(KeyCode::Char('q'));

            // Then
            assert_eq!(action, Action::Quit);
        }

        #[test]
        fn it_can_quit_with_ctrl_c_even_when_help_is_open() {
            // Given
            let mut app = app().showing(two_groups()).with_help_open();

            // When
            let action = app.press_ctrl('c');

            // Then
            assert_eq!(action, Action::Quit);
        }

        #[test]
        fn it_ignores_key_releases() {
            // Given (Windows reports both press and release)
            let mut app = app().showing(two_groups());
            let mut release = KeyEvent::new(KeyCode::Down, KeyModifiers::NONE);
            release.kind = KeyEventKind::Release;

            // When
            let action = app.handle_key(release);

            // Then
            assert_eq!(action, Action::None);
            assert_eq!(app.selected_url(), Some("a"));
        }
    }
}

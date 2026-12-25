//! What GitUppa shows outside its own window: the terminal title, a desktop notification
//! (OSC 9) when a PR newly needs you, and inside Rex a program status (OSC 7501).

use std::collections::HashSet;
use std::io::{self, Write};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;

use crate::APP_NAME;
use crate::app::App;
use crate::model::{Entry, Group, Snapshot};

/// Save and restore the terminal's title (xterm title stack).
const PUSH_TITLE: &str = "\x1b[22;0t";
const POP_TITLE: &str = "\x1b[23;0t";

/// The groups that need you, with the word the title and notifications use for each.
const NEEDS_YOU: [(Group, &str); 2] = [(Group::Review, "review"), (Group::Fix, "fix")];

/// The longest notification that stays on one line in Rex.
const NOTIFICATION_WIDTH: usize = 46;

/// Remembers what was last written, so escape codes go out only when something changed.
pub struct TerminalStatus {
    in_rex: bool,
    /// Whether to send desktop notifications.
    notify: bool,
    title: Option<String>,
    status: Option<RexStatus>,
    /// None before the first snapshot, so what is already there at startup notifies nothing.
    baseline: Option<Baseline>,
}

impl TerminalStatus {
    /// A status that has written nothing yet. `in_rex` turns on the Rex status.
    pub fn new(in_rex: bool, notify: bool) -> TerminalStatus {
        TerminalStatus {
            in_rex,
            notify,
            title: None,
            status: None,
            baseline: None,
        }
    }

    /// Saves the terminal's title, for `restore` to bring back.
    pub fn start(&self, writer: &mut impl Write) -> io::Result<()> {
        writer.write_all(PUSH_TITLE.as_bytes())?;
        writer.flush()
    }

    /// Writes the title and, in Rex, the status, when they changed since the last update,
    /// and a notification when a PR newly needs you.
    pub fn update(&mut self, app: &App, writer: &mut impl Write) -> io::Result<()> {
        self.update_title(app, writer)?;
        self.notify_new_prs(app, writer)?;
        if self.in_rex {
            self.update_rex_status(app, writer)?;
        }
        writer.flush()
    }

    fn update_title(&mut self, app: &App, writer: &mut impl Write) -> io::Result<()> {
        let title = title_text(app.snapshot.as_ref());
        if self.title.as_ref() == Some(&title) {
            return Ok(());
        }
        writer.write_all(osc_title(&title).as_bytes())?;
        self.title = Some(title);
        Ok(())
    }

    /// Notifies the PRs that need you and weren't in the baseline, in one notification.
    fn notify_new_prs(&mut self, app: &App, writer: &mut impl Write) -> io::Result<()> {
        let Some(snapshot) = app.snapshot.as_ref() else {
            self.baseline = None;
            return Ok(());
        };
        let entries = needs_you_entries(snapshot);
        let new: Vec<(Group, &Entry)> = match &self.baseline {
            Some(baseline) if baseline.shows_the_same_prs_as(snapshot) => entries
                .iter()
                .filter(|(group, entry)| !baseline.needed_you(entry, *group))
                .copied()
                .collect(),
            _ => Vec::new(),
        };
        self.baseline = Some(Baseline::of(snapshot, &entries));
        if !self.notify || new.is_empty() {
            return Ok(());
        }
        writer.write_all(osc_notification(&notification_text(&new)).as_bytes())
    }

    fn update_rex_status(&mut self, app: &App, writer: &mut impl Write) -> io::Result<()> {
        let status = rex_status(app);
        if self.status.as_ref() == Some(&status) {
            return Ok(());
        }
        writer.write_all(osc_rex_status(&status).as_bytes())?;
        self.status = Some(status);
        Ok(())
    }
}

/// Restores (or clears) the title and, in Rex, reports idle. Also called from the panic hook.
pub fn restore(writer: &mut impl Write, in_rex: bool) -> io::Result<()> {
    // Terminals with a title stack restore the old title on pop; the others keep an
    // empty title instead of a stale GitUppa one.
    writer.write_all(osc_title("").as_bytes())?;
    writer.write_all(POP_TITLE.as_bytes())?;
    if in_rex {
        let idle = RexStatus {
            state: RexState::Idle,
            msg: String::new(),
        };
        writer.write_all(osc_rex_status(&idle).as_bytes())?;
    }
    writer.flush()
}

/// "GitUppa · 2 review · 1 fix", "GitUppa · all clear", or just the name.
///
/// The name alone shows before the first snapshot.
fn title_text(snapshot: Option<&Snapshot>) -> String {
    let Some(snapshot) = snapshot else {
        return APP_NAME.to_string();
    };
    let summary = needs_you_summary(snapshot).unwrap_or_else(|| "all clear".to_string());
    format!("{APP_NAME} · {summary}")
}

/// "2 review · 2 fix", or None when neither group has items.
fn needs_you_summary(snapshot: &Snapshot) -> Option<String> {
    let size = |group: Group| {
        snapshot
            .sections
            .iter()
            .find(|section| section.group == group)
            .map_or(0, |section| section.entries.len())
    };
    let parts: Vec<String> = NEEDS_YOU
        .into_iter()
        .filter(|(group, _)| size(*group) > 0)
        .map(|(group, word)| format!("{} {word}", size(group)))
        .collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// The escape code that sets the terminal title.
fn osc_title(text: &str) -> String {
    format!("\x1b]0;{}\x07", without_control_characters(text))
}

/// The PRs in the groups that need you, with their group.
fn needs_you_entries(snapshot: &Snapshot) -> Vec<(Group, &Entry)> {
    snapshot
        .sections
        .iter()
        .filter(|section| NEEDS_YOU.iter().any(|(group, _)| *group == section.group))
        .flat_map(|section| section.entries.iter().map(|entry| (section.group, entry)))
        .collect()
}

/// The PRs that needed you at the last update, to tell which ones are new.
struct Baseline {
    login: String,
    team_requests: bool,
    /// As (URL, group), so a PR that moves between review and fix counts as new.
    needs_you: HashSet<(String, Group)>,
}

impl Baseline {
    fn of(snapshot: &Snapshot, entries: &[(Group, &Entry)]) -> Baseline {
        Baseline {
            login: snapshot.login.clone(),
            team_requests: snapshot.team_requests,
            needs_you: entries
                .iter()
                .map(|(group, entry)| (entry.pr.url.clone(), *group))
                .collect(),
        }
    }

    /// Another account, or team requests switched on or off, shows other PRs rather than
    /// new ones.
    fn shows_the_same_prs_as(&self, snapshot: &Snapshot) -> bool {
        self.login == snapshot.login && self.team_requests == snapshot.team_requests
    }

    fn needed_you(&self, entry: &Entry, group: Group) -> bool {
        self.needs_you.contains(&(entry.pr.url.clone(), group))
    }
}

/// "Review web#812: Add rate limits" or "Fix api#305: CI failing" for one PR, or
/// "Review 2 PRs, fix 1 PR" for more.
///
/// Starting with what to do keeps the text from starting with a digit, which Windows
/// Terminal reads as a command.
fn notification_text(new: &[(Group, &Entry)]) -> String {
    if let [(group, entry)] = new {
        let pr = &entry.pr;
        let repo_name = pr.repo.rsplit('/').next().unwrap_or(&pr.repo);
        let detail = match group {
            Group::Fix => capitalized(entry.reason.label()),
            _ => pr.title.clone(),
        };
        let text = format!(
            "{} {repo_name}#{}: {detail}",
            capitalized(needs_you_word(*group)),
            pr.number
        );
        return cut_to_one_line(&text);
    }
    let parts: Vec<String> = NEEDS_YOU
        .into_iter()
        .map(|(group, word)| {
            let count = new
                .iter()
                .filter(|(new_group, _)| *new_group == group)
                .count();
            (count, word)
        })
        .filter(|(count, _)| *count > 0)
        .map(|(count, word)| format!("{word} {count} {}", if count == 1 { "PR" } else { "PRs" }))
        .collect();
    capitalized(&parts.join(", "))
}

fn needs_you_word(group: Group) -> &'static str {
    NEEDS_YOU
        .iter()
        .find(|(needs_you, _)| *needs_you == group)
        .map_or("", |(_, word)| word)
}

fn capitalized(text: &str) -> String {
    let mut characters = text.chars();
    match characters.next() {
        Some(first) => first.to_uppercase().chain(characters).collect(),
        None => String::new(),
    }
}

/// Cuts the text with "…" where Rex would wrap a notification to a second line.
fn cut_to_one_line(text: &str) -> String {
    if text.chars().count() <= NOTIFICATION_WIDTH {
        return text.to_string();
    }
    let cut: String = text.chars().take(NOTIFICATION_WIDTH - 1).collect();
    format!("{}…", cut.trim_end())
}

/// The escape code for a desktop notification.
fn osc_notification(text: &str) -> String {
    format!("\x1b]9;{}\x07", without_control_characters(text))
}

/// What needs the user, not what GitUppa is doing, so a refresh leaves it unchanged.
///
/// Never `blocked`: Rex would alert on it, and the desktop notification already does.
fn rex_status(app: &App) -> RexStatus {
    let status = |state, message: &str| RexStatus {
        state,
        msg: message.to_string(),
    };
    if let Some(error) = &app.error {
        return status(RexState::Error, error.lines().next().unwrap_or_default());
    }
    let summary = app.snapshot.as_ref().and_then(needs_you_summary);
    status(RexState::Idle, summary.as_deref().unwrap_or("All clear"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RexStatus {
    state: RexState,
    /// The free-text message. Named `msg`, not `message`, because it mirrors the key in Rex's
    /// protocol.
    msg: String,
}

/// The states GitUppa reports to Rex.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RexState {
    Idle,
    Error,
}

impl RexState {
    fn as_str(self) -> &'static str {
        match self {
            RexState::Idle => "idle",
            RexState::Error => "error",
        }
    }
}

/// Rex's program status protocol: `key=value` pairs separated by colons, with the free-text
/// fields base64-encoded.
fn osc_rex_status(status: &RexStatus) -> String {
    format!(
        "\x1b]7501;state={}:app=gituppa:title={}:msg={}\x1b\\",
        status.state.as_str(),
        BASE64.encode(APP_NAME),
        BASE64.encode(&status.msg)
    )
}

/// Control characters could end an escape code early.
fn without_control_characters(text: &str) -> String {
    text.chars()
        .filter(|character| !character.is_control())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Pr;
    use crate::test_support::{app, pr, section, snapshot, snapshot_of};

    /// An app with `review` PRs in REVIEW, `fix` PRs in FIX, and one PR in WAITING.
    fn app_needing(review: usize, fix: usize) -> App {
        let numbered = |prefix: &str, count: usize, state: fn(Pr) -> Pr| -> Vec<Pr> {
            (0..count)
                .map(|number| state(pr(&format!("{prefix}{number}"))))
                .collect()
        };
        let mut prs = numbered("review", review, Pr::review_requested);
        prs.extend(numbered("fix", fix, Pr::failing_ci));
        prs.extend(numbered("waiting", 1, Pr::pending_ci));
        app().showing(snapshot_of(prs))
    }

    fn written(write: impl FnOnce(&mut Vec<u8>) -> io::Result<()>) -> String {
        let mut buffer = Vec::new();
        write(&mut buffer).unwrap();
        String::from_utf8(buffer).unwrap()
    }

    /// The last terminal title in what was written.
    fn title_in(output: &str) -> Option<String> {
        output
            .split("\x1b]0;")
            .skip(1)
            .last()
            .and_then(|rest| rest.split('\x07').next())
            .map(str::to_string)
    }

    /// The text of the last desktop notification in what was written.
    fn notification_in(output: &str) -> Option<String> {
        output
            .split("\x1b]9;")
            .skip(1)
            .last()
            .and_then(|rest| rest.split('\x07').next())
            .map(str::to_string)
    }

    /// The last Rex status in what was written, as (state, decoded message).
    fn rex_status_in(output: &str) -> Option<(String, String)> {
        let report = output.split("\x1b]7501;").skip(1).last()?;
        let fields = report.split("\x1b\\").next()?;
        let field = |key: &str| {
            fields
                .split(':')
                .find_map(|pair| pair.strip_prefix(&format!("{key}=")))
                .unwrap_or_default()
                .to_string()
        };
        let message = String::from_utf8(BASE64.decode(field("msg")).unwrap()).unwrap();
        Some((field("state"), message))
    }

    fn updated(status: &mut TerminalStatus, app: &App) -> String {
        written(|writer| status.update(app, writer))
    }

    mod title {
        use super::*;

        #[test]
        fn it_shows_how_many_prs_need_review_and_fixing() {
            // Given
            let mut status = TerminalStatus::new(false, true);

            // When
            let output = updated(&mut status, &app_needing(2, 2));

            // Then
            assert_eq!(
                title_in(&output).as_deref(),
                Some("GitUppa · 2 review · 2 fix")
            );
        }

        #[test]
        fn it_leaves_out_a_group_with_nothing_in_it() {
            // Given
            let mut status = TerminalStatus::new(false, true);

            // When
            let output = updated(&mut status, &app_needing(2, 0));

            // Then
            assert_eq!(title_in(&output).as_deref(), Some("GitUppa · 2 review"));
        }

        #[test]
        fn it_says_all_clear_when_nothing_needs_you() {
            // Given
            let mut status = TerminalStatus::new(false, true);

            // When
            let output = updated(&mut status, &app_needing(0, 0));

            // Then
            assert_eq!(title_in(&output).as_deref(), Some("GitUppa · all clear"));
        }

        #[test]
        fn it_shows_only_the_name_before_the_first_snapshot() {
            // Given
            let mut status = TerminalStatus::new(false, true);

            // When
            let output = updated(&mut status, &app());

            // Then
            assert_eq!(title_in(&output).as_deref(), Some("GitUppa"));
        }
    }

    mod notifications {
        use super::*;

        /// A status that has already seen a snapshot where nothing needed you.
        fn seen_all_clear(in_rex: bool, notify: bool) -> TerminalStatus {
            let mut status = TerminalStatus::new(in_rex, notify);
            updated(&mut status, &app_needing(0, 0));
            status
        }

        #[test]
        fn it_notifies_nothing_for_the_first_snapshot() {
            // Given
            let mut status = TerminalStatus::new(true, true);

            // When
            let output = updated(&mut status, &app_needing(1, 1));

            // Then
            assert_eq!(notification_in(&output), None);
        }

        #[test]
        fn it_notifies_a_new_review_with_its_pr() {
            // Given
            let mut status = seen_all_clear(true, true);
            let to_review = pr("u")
                .in_repo("acme/web")
                .numbered(812)
                .titled("Add rate limits")
                .review_requested();

            // When
            let output = updated(&mut status, &app().showing(snapshot_of(vec![to_review])));

            // Then
            assert_eq!(
                notification_in(&output).as_deref(),
                Some("Review web#812: Add rate limits")
            );
        }

        #[test]
        fn it_notifies_a_new_fix_with_its_reason() {
            // Given
            let mut status = seen_all_clear(true, true);
            let to_fix = pr("u").numbered(305).titled("Fix login").failing_ci();

            // When
            let output = updated(&mut status, &app().showing(snapshot_of(vec![to_fix])));

            // Then
            assert_eq!(
                notification_in(&output).as_deref(),
                Some("Fix api#305: CI failing")
            );
        }

        #[test]
        fn it_starts_the_reason_with_a_capital() {
            // Given
            let mut status = seen_all_clear(true, true);
            let to_fix = pr("u").changes_requested();

            // When
            let output = updated(&mut status, &app().showing(snapshot_of(vec![to_fix])));

            // Then
            assert_eq!(
                notification_in(&output).as_deref(),
                Some("Fix api#1: Changes requested")
            );
        }

        #[test]
        fn it_cuts_a_long_title_to_fit_one_line() {
            // Given
            let mut status = seen_all_clear(true, true);
            let to_review = pr("u")
                .numbered(977)
                .titled("Migrate the billing service to the new payments API")
                .review_requested();

            // When
            let output = updated(&mut status, &app().showing(snapshot_of(vec![to_review])));

            // Then
            assert_eq!(
                notification_in(&output).as_deref(),
                Some("Review api#977: Migrate the billing service t…")
            );
        }

        #[test]
        fn it_counts_several_new_prs() {
            // Given
            let mut status = seen_all_clear(true, true);

            // When
            let output = updated(&mut status, &app_needing(2, 1));

            // Then
            assert_eq!(
                notification_in(&output).as_deref(),
                Some("Review 2 PRs, fix 1 PR")
            );
        }

        #[test]
        fn it_leaves_out_a_group_with_nothing_new() {
            // Given
            let mut status = seen_all_clear(true, true);

            // When
            let output = updated(&mut status, &app_needing(2, 0));

            // Then
            assert_eq!(notification_in(&output).as_deref(), Some("Review 2 PRs"));
        }

        #[test]
        fn it_notifies_only_what_is_new() {
            // Given
            let mut status = TerminalStatus::new(true, true);
            updated(&mut status, &app_needing(1, 0));
            let added = pr("added").numbered(7).titled("Add docs").failing_ci();
            let mut prs = vec![pr("review0").review_requested(), added];
            prs.push(pr("waiting0").pending_ci());

            // When
            let output = updated(&mut status, &app().showing(snapshot_of(prs)));

            // Then
            assert_eq!(
                notification_in(&output).as_deref(),
                Some("Fix api#7: CI failing")
            );
        }

        #[test]
        fn it_notifies_nothing_when_nothing_is_new() {
            // Given
            let mut status = TerminalStatus::new(true, true);
            let app = app_needing(2, 1);
            updated(&mut status, &app);

            // When
            let output = updated(&mut status, &app);

            // Then
            assert_eq!(notification_in(&output), None);
        }

        #[test]
        fn it_notifies_a_pr_that_moved_from_review_to_fix() {
            // Given
            let mut status = TerminalStatus::new(true, true);
            let moving = pr("u").titled("Add cache");
            let in_review = section(Group::Review, vec![moving.clone()]);
            updated(&mut status, &app().showing(snapshot(vec![in_review])));
            let to_fix = section(Group::Fix, vec![moving.failing_ci()]);

            // When
            let output = updated(&mut status, &app().showing(snapshot(vec![to_fix])));

            // Then
            assert_eq!(
                notification_in(&output).as_deref(),
                Some("Fix api#1: CI failing")
            );
        }

        #[test]
        fn it_starts_over_after_the_snapshot_is_cleared() {
            // Given (a cached snapshot of another account is dropped)
            let mut status = seen_all_clear(true, true);
            let mut cleared = app_needing(0, 0);
            cleared.snapshot = None;
            updated(&mut status, &cleared);

            // When
            let output = updated(&mut status, &app_needing(1, 1));

            // Then
            assert_eq!(notification_in(&output), None);
        }

        #[test]
        fn it_starts_over_for_another_account() {
            // Given (a cached snapshot of another account, replaced before the next draw)
            let mut status = seen_all_clear(true, true);
            let mut other_account = app_needing(1, 1);
            if let Some(snapshot) = other_account.snapshot.as_mut() {
                snapshot.login = "someone-else".into();
            }

            // When
            let output = updated(&mut status, &other_account);

            // Then
            assert_eq!(notification_in(&output), None);
        }

        #[test]
        fn it_starts_over_when_team_requests_are_toggled() {
            // Given (team review requests are newly shown, not newly asked)
            let mut status = seen_all_clear(true, true);
            let mut with_teams = app_needing(1, 0);
            if let Some(snapshot) = with_teams.snapshot.as_mut() {
                snapshot.team_requests = true;
            }

            // When
            let output = updated(&mut status, &with_teams);

            // Then
            assert_eq!(notification_in(&output), None);
        }

        #[test]
        fn it_notifies_nothing_when_notify_is_off() {
            // Given
            let mut status = seen_all_clear(true, false);

            // When
            let output = updated(&mut status, &app_needing(1, 1));

            // Then
            assert_eq!(notification_in(&output), None);
        }

        #[test]
        fn it_notifies_outside_rex_too() {
            // Given
            let mut status = seen_all_clear(false, true);

            // When
            let output = updated(&mut status, &app_needing(1, 0));

            // Then
            assert!(notification_in(&output).is_some(), "{output:?}");
        }
    }

    mod rex_status {
        use super::*;

        #[test]
        fn it_reports_idle_with_the_counts_when_something_needs_you() {
            // Given
            let mut status = TerminalStatus::new(true, true);

            // When
            let output = updated(&mut status, &app_needing(2, 1));

            // Then
            assert_eq!(
                rex_status_in(&output),
                Some(("idle".into(), "2 review · 1 fix".into()))
            );
        }

        #[test]
        fn it_reports_idle_when_nothing_needs_you() {
            // Given
            let mut status = TerminalStatus::new(true, true);

            // When
            let output = updated(&mut status, &app_needing(0, 0));

            // Then
            assert_eq!(
                rex_status_in(&output),
                Some(("idle".into(), "All clear".into()))
            );
        }

        #[test]
        fn it_reports_an_error_with_its_first_line() {
            // Given
            let mut status = TerminalStatus::new(true, true);
            let mut app = app_needing(2, 0);
            app.apply_error("first line\nsecond line".into());

            // When
            let output = updated(&mut status, &app);

            // Then
            assert_eq!(
                rex_status_in(&output),
                Some(("error".into(), "first line".into()))
            );
        }

        #[test]
        fn it_keeps_the_status_during_a_refresh() {
            // Given
            let mut status = TerminalStatus::new(true, true);
            let mut app = app_needing(2, 0);
            updated(&mut status, &app);
            app.start_refresh();

            // When
            let output = updated(&mut status, &app);

            // Then
            assert_eq!(output, "");
        }

        #[test]
        fn it_does_not_report_a_status_outside_rex() {
            // Given
            let mut status = TerminalStatus::new(false, true);

            // When
            let output = updated(&mut status, &app_needing(2, 2));

            // Then
            assert_eq!(rex_status_in(&output), None);
        }
    }

    mod changes {
        use super::*;

        #[test]
        fn it_does_not_rewrite_an_unchanged_title_or_status() {
            // Given
            let mut status = TerminalStatus::new(true, true);
            let app = app_needing(2, 0);
            updated(&mut status, &app);

            // When
            let output = updated(&mut status, &app);

            // Then
            assert_eq!(output, "");
        }

        #[test]
        fn it_rewrites_only_what_changed() {
            // Given
            let mut status = TerminalStatus::new(true, true);
            let mut app = app_needing(2, 0);
            updated(&mut status, &app);
            app.apply_error("Can't reach GitHub".into());

            // When
            let output = updated(&mut status, &app);

            // Then
            assert_eq!(
                rex_status_in(&output).map(|(state, _)| state).as_deref(),
                Some("error")
            );
            assert_eq!(title_in(&output), None);
        }
    }

    mod lifecycle {
        use super::*;

        #[test]
        fn it_saves_the_current_title_on_start() {
            // Given
            let status = TerminalStatus::new(true, true);

            // When
            let output = written(|writer| status.start(writer));

            // Then
            assert_eq!(output, PUSH_TITLE);
        }

        #[test]
        fn it_clears_the_title_before_restoring_it_on_finish() {
            // Given (terminals without a title stack, such as Rex, keep the cleared title)
            let in_rex = true;

            // When
            let output = written(|writer| restore(writer, in_rex));

            // Then
            let clear = output.find("\x1b]0;\x07").expect("clears the title");
            let restore = output.find(POP_TITLE).expect("restores the title");
            assert!(clear < restore, "{output:?}");
        }

        #[test]
        fn it_reports_idle_on_finish_in_rex() {
            // Given
            let in_rex = true;

            // When
            let output = written(|writer| restore(writer, in_rex));

            // Then
            assert_eq!(
                rex_status_in(&output).map(|(state, _)| state).as_deref(),
                Some("idle")
            );
        }

        #[test]
        fn it_does_not_report_a_status_on_finish_outside_rex() {
            // Given
            let in_rex = false;

            // When
            let output = written(|writer| restore(writer, in_rex));

            // Then
            assert_eq!(rex_status_in(&output), None);
        }
    }

    // Tested directly: the exact bytes are a protocol other programs parse.
    mod wire_format {
        use super::*;

        #[test]
        fn it_strips_control_characters_from_a_title() {
            // Given
            let title = "a\x1bb\x07c";

            // When
            let encoded = osc_title(title);

            // Then
            assert_eq!(encoded, "\x1b]0;abc\x07");
        }
        #[test]
        fn it_strips_control_characters_from_a_notification() {
            // Given
            let text = "a\x1bb\x07c";

            // When
            let encoded = osc_notification(text);

            // Then
            assert_eq!(encoded, "\x1b]9;abc\x07");
        }

        #[test]
        fn it_encodes_a_rex_status_with_base64_text_fields() {
            // Given
            let status = RexStatus {
                state: RexState::Idle,
                msg: "2 review".into(),
            };

            // When
            let encoded = osc_rex_status(&status);

            // Then
            assert_eq!(
                encoded,
                "\x1b]7501;state=idle:app=gituppa:title=R2l0VXBwYQ==:msg=MiByZXZpZXc=\x1b\\"
            );
        }
    }
}

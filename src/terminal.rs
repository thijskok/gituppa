//! What GitUppa shows outside its own window: the terminal title (every terminal) and,
//! inside Rex, a program status (OSC 7501) so a pane can say it needs you.

use std::io::{self, Write};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;

use crate::APP_NAME;
use crate::app::App;
use crate::model::{Group, Snapshot};

/// Save and restore the terminal's title (xterm title stack).
const PUSH_TITLE: &str = "\x1b[22;0t";
const POP_TITLE: &str = "\x1b[23;0t";

/// Remembers what was last written, so escape codes go out only when something changed.
pub struct TerminalStatus {
    in_rex: bool,
    /// When false, never report `blocked`, so Rex has nothing to alert on.
    notify: bool,
    /// The last title written, if any.
    title: Option<String>,
    /// The last Rex status written, if any.
    status: Option<RexStatus>,
}

impl TerminalStatus {
    /// A status that has written nothing yet. `in_rex` turns on the Rex status.
    pub fn new(in_rex: bool, notify: bool) -> TerminalStatus {
        TerminalStatus {
            in_rex,
            notify,
            title: None,
            status: None,
        }
    }

    /// Saves the terminal's title, for `restore` to bring back.
    pub fn start(&self, writer: &mut impl Write) -> io::Result<()> {
        writer.write_all(PUSH_TITLE.as_bytes())?;
        writer.flush()
    }

    /// Writes the title and, in Rex, the status, when they changed since the last update.
    pub fn update(&mut self, app: &App, writer: &mut impl Write) -> io::Result<()> {
        self.update_title(app, writer)?;
        if self.in_rex {
            self.update_rex_status(app, writer)?;
        }
        writer.flush()
    }

    /// Writes the title when it changed.
    fn update_title(&mut self, app: &App, writer: &mut impl Write) -> io::Result<()> {
        let title = title_text(app.snapshot.as_ref());
        if self.title.as_ref() == Some(&title) {
            return Ok(());
        }
        writer.write_all(osc_title(&title).as_bytes())?;
        self.title = Some(title);
        Ok(())
    }

    /// Writes the Rex status when it changed.
    fn update_rex_status(&mut self, app: &App, writer: &mut impl Write) -> io::Result<()> {
        let status = self.apply_notify_setting(rex_status(app));
        if self.status.as_ref() == Some(&status) {
            return Ok(());
        }
        writer.write_all(osc_rex_status(&status).as_bytes())?;
        self.status = Some(status);
        Ok(())
    }

    /// Reports `blocked` as `idle` when notifying is off, so Rex has nothing to alert on.
    fn apply_notify_setting(&self, mut status: RexStatus) -> RexStatus {
        if self.notify || status.state != RexState::Blocked {
            return status;
        }
        status.state = RexState::Idle;
        status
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
    let parts: Vec<String> = [(Group::Review, "review"), (Group::Fix, "fix")]
        .into_iter()
        .filter(|(group, _)| size(*group) > 0)
        .map(|(group, label)| format!("{} {label}", size(group)))
        .collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// The escape code that sets the terminal title. Control characters are dropped, since
/// they could end the code early.
fn osc_title(text: &str) -> String {
    let clean: String = text
        .chars()
        .filter(|character| !character.is_control())
        .collect();
    format!("\x1b]0;{clean}\x07")
}

/// What needs the user, not what GitUppa is doing: Rex alerts when a program becomes
/// blocked, so a refresh must not flip the state away and back.
fn rex_status(app: &App) -> RexStatus {
    let status = |state, message: &str| RexStatus {
        state,
        msg: message.to_string(),
    };
    if let Some(error) = &app.error {
        return status(RexState::Error, error.lines().next().unwrap_or_default());
    }
    match app.snapshot.as_ref().and_then(needs_you_summary) {
        Some(summary) => status(RexState::Blocked, &summary),
        None => status(RexState::Idle, "All clear"),
    }
}

/// A program status as Rex shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RexStatus {
    state: RexState,
    /// The free-text message. Named `msg`, not `message`, because it mirrors the key in Rex's
    /// protocol.
    msg: String,
}

/// The states Rex knows. Rex alerts when a program becomes `Blocked`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RexState {
    Idle,
    Blocked,
    Error,
}

impl RexState {
    /// The state's value in Rex's protocol.
    fn as_str(self) -> &'static str {
        match self {
            RexState::Idle => "idle",
            RexState::Blocked => "blocked",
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Pr;
    use crate::test_support::{app, pr, snapshot_of};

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

    mod rex_status {
        use super::*;

        #[test]
        fn it_reports_blocked_with_the_counts_when_something_needs_you() {
            // Given
            let mut status = TerminalStatus::new(true, true);

            // When
            let output = updated(&mut status, &app_needing(2, 1));

            // Then
            assert_eq!(
                rex_status_in(&output),
                Some(("blocked".into(), "2 review · 1 fix".into()))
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
            // Given (Rex alerts when a program becomes blocked, so a refresh must not flip it)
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
        fn it_does_not_report_blocked_when_notify_is_off() {
            // Given
            let mut status = TerminalStatus::new(true, false);

            // When
            let output = updated(&mut status, &app_needing(2, 1));

            // Then
            assert_eq!(
                rex_status_in(&output),
                Some(("idle".into(), "2 review · 1 fix".into()))
            );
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
        fn it_encodes_a_rex_status_with_base64_text_fields() {
            // Given
            let status = RexStatus {
                state: RexState::Blocked,
                msg: "2 review".into(),
            };

            // When
            let encoded = osc_rex_status(&status);

            // Then
            assert_eq!(
                encoded,
                "\x1b]7501;state=blocked:app=gituppa:title=R2l0VXBwYQ==:msg=MiByZXZpZXc=\x1b\\"
            );
        }

        #[test]
        fn it_strips_control_characters_from_a_title() {
            // Given
            let title = "a\x1bb\x07c";

            // When
            let encoded = osc_title(title);

            // Then
            assert_eq!(encoded, "\x1b]0;abc\x07");
        }
    }
}

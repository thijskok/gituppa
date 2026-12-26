use ratatui::Frame;
use ratatui::layout::{Constraint, Flex, Layout, Rect};
use ratatui::text::Line;
use ratatui::widgets::{Block, BorderType, Clear, Padding, Paragraph, Wrap};

use super::theme;
use crate::APP_NAME;
use crate::app::App;
use crate::model::{Group, Reason};

/// The help popup over the list: keys, what each group means, and every notice in full.
pub(super) fn draw(frame: &mut Frame, app: &App) {
    let lines = help_lines(app);
    let longest_line = lines.iter().map(Line::width).max().unwrap_or(0) as u16;
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .padding(Padding::uniform(PADDING))
        .title_top(format!(" {APP_NAME} help "))
        .title_top(Line::from(format!(" v{} ", env!("CARGO_PKG_VERSION"))).right_aligned());
    let paragraph = Paragraph::new(lines)
        .block(block)
        .wrap(Wrap { trim: false });
    let popup = popup_area(frame.area(), longest_line, &paragraph);

    frame.render_widget(Clear, popup);
    frame.render_widget(paragraph, popup);
}

/// Space between the popup's border and its text, on every side.
const PADDING: u16 = 1;

/// The popup's text: the keys, the groups, then the notices when there are any.
fn help_lines(app: &App) -> Vec<Line<'static>> {
    let mut lines = vec![
        Line::styled("Keys", theme::HEADING),
        Line::from("  ↑ ↓  j k       Move"),
        Line::from("  PgUp PgDn      Jump a page"),
        Line::from("  Home End       First / last"),
        Line::from("  Enter          Open in browser"),
        Line::from("  y              Copy the link"),
        Line::from("  /              Search by repo, title or author"),
        Line::from("  Esc            Clear the search"),
        Line::from("  r              Refresh now"),
        Line::from("  t              Toggle team review requests"),
        Line::from("  v              Toggle the compact layout"),
        Line::from("  ?              Close this help"),
        Line::from("  q  Esc         Quit"),
        Line::from(""),
        Line::styled("Groups", theme::HEADING),
    ];
    lines.extend(group_lines());
    lines.extend(notice_section(app));
    lines
}

/// One line per group: its title and the reasons that put a PR there.
fn group_lines() -> Vec<Line<'static>> {
    use Reason::*;
    let groups: [(Group, &[Reason]); 5] = [
        (Group::Merge, &[Ready]),
        (Group::Review, &[ReviewRequested, NewCommits]),
        (Group::Fix, &[CiFailing, ChangesRequested, Conflicts]),
        (Group::Build, &[Draft, NoReviewer, Commented]),
        (
            Group::Waiting,
            &[
                CiRunning,
                ReviewPending,
                ReReviewPending,
                MergeCheck,
                Reviewed,
            ],
        ),
    ];
    groups
        .iter()
        .map(|(group, reasons)| {
            let reasons: Vec<&str> = reasons.iter().map(|reason| reason.label()).collect();
            Line::from(format!("  {:<22}{}", group.title(), reasons.join(", ")))
        })
        .collect()
}

/// The error and every warning in full, since the main screen may cut them short. Empty
/// when there are none.
fn notice_section(app: &App) -> Vec<Line<'static>> {
    let mut notices: Vec<String> = app
        .error
        .iter()
        .chain(&app.token_warning)
        .cloned()
        .collect();
    if let Some(snapshot) = &app.snapshot {
        notices.extend(snapshot.warnings.iter().cloned());
    }
    if notices.is_empty() {
        return Vec::new();
    }
    let mut lines = vec![Line::from(""), Line::styled("Notices", theme::HEADING)];
    lines.extend(
        notices
            .into_iter()
            .map(|notice| Line::from(format!("  {notice}"))),
    );
    lines
}

/// Centered, as wide as the longest line (within the screen), as tall as the wrapped text.
fn popup_area(area: Rect, longest_line: u16, paragraph: &Paragraph) -> Rect {
    const FRAME: u16 = 2 * (1 + PADDING);
    const SCREEN_MARGIN: u16 = 4;
    let width = (longest_line + FRAME).min(area.width.saturating_sub(SCREEN_MARGIN));
    // line_count adds the top and bottom frame but wraps at the width it's given, so it
    // needs the width inside the side borders and padding.
    let inner_width = width.saturating_sub(FRAME);
    let height = (paragraph.line_count(inner_width) as u16).min(area.height);
    let [popup] = Layout::horizontal([Constraint::Length(width)])
        .flex(Flex::Center)
        .areas(area);
    let [popup] = Layout::vertical([Constraint::Length(height)])
        .flex(Flex::Center)
        .areas(popup);
    popup
}

#[cfg(test)]
mod tests {
    use crate::test_support::{app, render, review_and_draft_app, snapshot};

    #[test]
    fn it_opens_a_popup_named_after_the_app() {
        // Given
        let mut app = review_and_draft_app().with_help_open();

        // When
        let screen = render(&mut app, 100, 40);

        // Then
        assert!(screen.text().contains("GitUppa help"), "{}", screen.text());
    }

    #[test]
    fn it_shows_the_version_on_the_popup_border() {
        // Given
        let mut app = review_and_draft_app().with_help_open();

        // When
        let screen = render(&mut app, 100, 40);

        // Then
        let version = format!(" v{} ╮", env!("CARGO_PKG_VERSION"));
        let popup_top = screen.row_containing("GitUppa help");
        assert!(popup_top.contains(&version), "{popup_top}");
    }

    #[test]
    fn it_keeps_its_text_off_the_border() {
        // Given
        let mut app = review_and_draft_app().with_help_open();

        // When
        let screen = render(&mut app, 100, 40);

        // Then
        let text = screen.text();
        let rows: Vec<&str> = text.lines().collect();
        let keys_row = rows.iter().position(|row| row.contains("Keys")).unwrap();
        assert!(rows[keys_row].contains("│ Keys"), "{text}");
        assert!(rows[keys_row - 1].contains("│ "), "{text}");
        assert!(!rows[keys_row - 1].contains("GitUppa help"), "{text}");
    }

    #[test]
    fn it_lists_the_keys() {
        // Given
        let mut app = review_and_draft_app().with_help_open();

        // When
        let screen = render(&mut app, 100, 40);

        // Then
        assert!(
            screen.text().contains("Toggle team review requests"),
            "{}",
            screen.text()
        );
        assert!(
            screen.text().contains("Open in browser"),
            "{}",
            screen.text()
        );
    }

    #[test]
    fn it_explains_each_group_with_its_reasons() {
        // Given
        let mut app = review_and_draft_app().with_help_open();

        // When
        let screen = render(&mut app, 120, 40);

        // Then
        let text = screen.text();
        assert!(
            text.contains("AWAITING YOUR REVIEW  first review, new commits"),
            "{text}"
        );
        assert!(
            text.contains("NEEDS FIXING          CI failing, changes requested, conflicts"),
            "{text}"
        );
    }

    #[test]
    fn it_lists_every_notice_in_full() {
        // Given (the main screen collapses notices beyond three lines)
        let mut app = app()
            .showing(snapshot(vec![]).with_warnings(&["w1", "w2", "w3", "w4"]))
            .with_help_open();

        // When
        let screen = render(&mut app, 100, 40);

        // Then
        assert!(screen.text().contains("w4"), "{}", screen.text());
    }

    #[test]
    fn it_shows_its_last_line_when_text_wraps() {
        // Given (2 spaces + 74 characters fill the 76-column popup but wrap inside its frame)
        let long_notice = "x".repeat(74);
        let mut app = app()
            .showing(snapshot(vec![]).with_warnings(&[&long_notice, "last notice"]))
            .with_help_open();

        // When
        let screen = render(&mut app, 80, 50);

        // Then (inside the popup: its border, the padding, then two spaces)
        assert!(
            screen.text().contains("│   last notice"),
            "{}",
            screen.text()
        );
    }
}

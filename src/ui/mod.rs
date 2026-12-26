mod animation;
mod format;
mod help;
mod list;
mod theme;

use chrono::{DateTime, Utc};
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Flex, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Padding, Paragraph, Wrap};
use unicode_width::UnicodeWidthStr;

use crate::APP_NAME;
use crate::app::{App, Mode, SnapshotOrigin};
use crate::model::Snapshot;
use format::{relative_age, truncate};

const REFRESHING: &str = "refreshing";

/// Columns kept for the freshness, so the status beside it never moves: "✻ refreshing".
const FRESHNESS_WIDTH: usize = 2 + REFRESHING.len();

/// The top border's status text and the border columns that follow it.
struct Status {
    text: String,
    filler: usize,
}

/// Draws the whole screen: the border with the status, notices, the list or an empty
/// state, the key hints and, when open, the help popup.
pub fn draw(frame: &mut Frame, app: &mut App, now: DateTime<Utc>) {
    let app_name_title = format!(" {APP_NAME} ");
    let status_room = status_room(frame.area().width, &app_name_title);
    let status = status(app, now, status_room);
    let frame_block = Block::bordered()
        .border_type(BorderType::Rounded)
        .padding(Padding::horizontal(1))
        .title_top(Line::styled(app_name_title, theme::APP_NAME).left_aligned())
        .title_top(status_line(status, app.refreshing, now).right_aligned());
    let inner = frame_block.inner(frame.area());
    frame.render_widget(frame_block, frame.area());

    let notices = Paragraph::new(notice_lines(app)).wrap(Wrap { trim: false });
    // Wrapped notices may take several rows each, but never more than half the screen.
    let notice_height = (notices.line_count(inner.width) as u16).min(inner.height / 2);
    let [notice_area, _blank, body_area, footer_area] = Layout::vertical([
        Constraint::Length(notice_height),
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(1),
    ])
    .areas(inner);

    app.page_height = body_area.height as usize;

    frame.render_widget(notices, notice_area);
    draw_body(frame, app, body_area, now);
    draw_footer(frame, app, footer_area);

    if app.mode == Mode::Help {
        help::draw(frame, app);
    }
}

/// Columns the right-hand title may use: what the left-hand app name and the corners leave.
fn status_room(frame_width: u16, app_name_title: &str) -> usize {
    const CORNERS: usize = 2;
    const SPACES_AROUND_STATUS: usize = 2;
    const GAP_BETWEEN_TITLES: usize = 1;
    let taken = CORNERS + app_name_title.width() + SPACES_AROUND_STATUS + GAP_BETWEEN_TITLES;
    (frame_width as usize).saturating_sub(taken)
}

/// Login (with the server on GitHub Enterprise), org count, token source and freshness for
/// the top border.
///
/// Drops parts (token source first, the server last) until it fits in `max_width` columns.
/// A freshness narrower than `FRESHNESS_WIDTH` leaves border filler, so a refresh shifts
/// nothing.
fn status(app: &App, now: DateTime<Utc>, max_width: usize) -> Status {
    let via = format!("via {}", app.token_source);
    let Some(snapshot) = &app.snapshot else {
        let with_host = app
            .enterprise_host
            .as_ref()
            .map(|host| format!("{host} · {via}"));
        let text = [with_host, Some(via)]
            .into_iter()
            .flatten()
            .find(|text| text.width() <= max_width)
            .unwrap_or_default();
        return Status { text, filler: 0 };
    };
    let freshness = freshness(app, snapshot, now);
    let filler = FRESHNESS_WIDTH.saturating_sub(freshness.width());
    let login = snapshot.login.as_str();
    let account = match &app.enterprise_host {
        Some(host) => format!("{login}@{host}"),
        None => login.to_string(),
    };
    let orgs = org_count_label(app, snapshot.org_count);
    // From most to least informative; freshness always stays.
    let candidates = [
        vec![
            account.as_str(),
            orgs.as_str(),
            via.as_str(),
            freshness.as_str(),
        ],
        vec![account.as_str(), orgs.as_str(), freshness.as_str()],
        vec![account.as_str(), freshness.as_str()],
        vec![login, freshness.as_str()],
        vec![freshness.as_str()],
    ];
    let text = candidates
        .iter()
        .map(|parts| parts.join(" · "))
        .find(|text| text.width() + filler <= max_width)
        .unwrap_or_default();
    let filler = if text.is_empty() { 0 } else { filler };
    Status { text, filler }
}

/// "✻ refreshing", "↻ 5m ago" or "cached · just now": how current the shown PRs are.
fn freshness(app: &App, snapshot: &Snapshot, now: DateTime<Utc>) -> String {
    if app.refreshing {
        return format!("{} {REFRESHING}", animation::spinner(now));
    }
    let age = match relative_age(snapshot.fetched_at, now).as_str() {
        "now" => "just now".to_string(),
        age => format!("{age} ago"),
    };
    match app.origin {
        SnapshotOrigin::Cache => format!("cached · {age}"),
        SnapshotOrigin::Live => format!("↻ {age}"),
    }
}

/// "1 org" or "4 orgs": the configured filter when there is one, else every org searched.
fn org_count_label(app: &App, searched: usize) -> String {
    let count = if app.orgs.is_empty() {
        searched
    } else {
        app.orgs.len()
    };
    if count == 1 {
        "1 org".to_string()
    } else {
        format!("{count} orgs")
    }
}

/// The top border's status, then its filler. While refreshing, the "refreshing" label
/// at its end shimmers.
fn status_line(status: Status, refreshing: bool, now: DateTime<Utc>) -> Line<'static> {
    let filler = Span::raw(format!(" {}", "─".repeat(status.filler)));
    let Some(before_label) = status.text.strip_suffix(REFRESHING).filter(|_| refreshing) else {
        return Line::from(vec![Span::raw(format!(" {}", status.text)), filler]);
    };
    let mut spans = vec![Span::raw(format!(" {before_label}"))];
    spans.extend(animation::shimmer(REFRESHING, now));
    spans.push(filler);
    Line::from(spans)
}

/// Errors and warnings above the list.
///
/// When there are too many to show, the last ones collapse into a "+N more" line.
fn notice_lines(app: &App) -> Vec<Line<'static>> {
    const MAX_NOTICE_LINES: usize = 3;
    let mut lines: Vec<(String, Style)> = Vec::new();
    if let Some(error) = &app.error {
        lines.push((error.clone(), theme::ERROR));
    }
    if let Some(warning) = &app.token_warning {
        lines.push((warning.clone(), theme::WARNING));
    }
    if let Some(snapshot) = &app.snapshot {
        lines.extend(
            snapshot
                .warnings
                .iter()
                .map(|warning| (warning.clone(), theme::WARNING)),
        );
    }

    if lines.len() > MAX_NOTICE_LINES {
        let hidden = lines.len() - (MAX_NOTICE_LINES - 1);
        lines.truncate(MAX_NOTICE_LINES - 1);
        lines.push((
            format!("+{hidden} more, press ? for details"),
            theme::WARNING,
        ));
    }
    lines
        .into_iter()
        .map(|(text, style)| Line::styled(text, style))
        .collect()
}

/// The PR list, or a centered message when there is no list to show.
///
/// That is while loading, after an error, or when nothing needs you.
fn draw_body(frame: &mut Frame, app: &mut App, area: Rect, now: DateTime<Utc>) {
    let Some(snapshot) = &app.snapshot else {
        let message = match &app.error {
            Some(error) => Line::from(error.clone()),
            None => busy_line("Loading pull requests…", now),
        };
        draw_centered(frame, area, vec![message]);
        return;
    };
    if snapshot.sections.is_empty() {
        draw_centered(frame, area, empty_state_lines(app, snapshot));
        return;
    }
    if app.rows().is_empty() {
        draw_centered(frame, area, no_match_lines(app));
        return;
    }
    list::draw(frame, app, area, now);
}

/// A pulsing star followed by `text` with a moving shimmer.
fn busy_line(text: &str, now: DateTime<Utc>) -> Line<'static> {
    let mut spans = vec![Span::styled(
        format!("{} ", animation::spinner(now)),
        theme::SPINNER,
    )];
    spans.extend(animation::shimmer(text, now));
    Line::from(spans)
}

fn draw_centered(frame: &mut Frame, area: Rect, lines: Vec<Line<'static>>) {
    let paragraph = Paragraph::new(lines)
        .alignment(Alignment::Center)
        .wrap(Wrap { trim: true });
    let height = paragraph.line_count(area.width) as u16;
    let [middle] = Layout::vertical([Constraint::Length(height)])
        .flex(Flex::Center)
        .areas(area);
    frame.render_widget(paragraph, middle);
}

/// "Nothing needs you", and what was searched.
///
/// The search details tell an empty list apart from a search that looked in the wrong
/// place.
fn empty_state_lines(app: &App, snapshot: &Snapshot) -> Vec<Line<'static>> {
    let teams = if snapshot.team_requests { "on" } else { "off" };
    vec![
        Line::styled("Nothing needs you right now.", theme::HEADING),
        Line::from(format!(
            "Searched as {} {}, token via {} ({}). Team requests: {teams}.",
            snapshot.login,
            search_scope(app, snapshot),
            app.token_source,
            app.token_kind.label()
        )),
    ]
}

/// The search hides every PR: say so, and how to get them back.
fn no_match_lines(app: &App) -> Vec<Line<'static>> {
    vec![
        Line::styled(
            format!("No pull requests match \"{}\".", app.search.text().trim()),
            theme::HEADING,
        ),
        Line::from("Press Esc to clear the search."),
    ]
}

/// "across 4 orgs" or "in acme, globex": the orgs the search covered.
fn search_scope(app: &App, snapshot: &Snapshot) -> String {
    if app.orgs.is_empty() {
        return format!("across {}", org_count_label(app, snapshot.org_count));
    }
    format!("in {}", app.orgs.join(", "))
}

/// A local notice, such as "Copied …", until the next key press. Otherwise the search on
/// the left, when there is one, and the keys on the right.
fn draw_footer(frame: &mut Frame, app: &App, area: Rect) {
    if let Some(notice) = &app.notice {
        let notice = Line::styled(truncate(notice, area.width as usize), theme::WARNING);
        frame.render_widget(Paragraph::new(notice).alignment(Alignment::Right), area);
        return;
    }
    let search = search_line(app);
    let search_width = (search.width() as u16).min(area.width);
    let [search_area, hints_area] =
        Layout::horizontal([Constraint::Length(search_width), Constraint::Fill(1)]).areas(area);
    frame.render_widget(Paragraph::new(search), search_area);
    if app.mode == Mode::Search {
        let cursor_column = search_area.right().saturating_sub(1);
        frame.set_cursor_position((cursor_column, search_area.y));
    }
    frame.render_widget(
        Paragraph::new(key_hints(app, hints_area.width)).alignment(Alignment::Right),
        hints_area,
    );
}

/// "/ rate limit" and a space for the cursor, while typing or while a search is on.
fn search_line(app: &App) -> Line<'static> {
    if app.mode != Mode::Search && app.search.is_empty() {
        return Line::default();
    }
    Line::from(vec![
        Span::styled("/ ", theme::KEY),
        Span::raw(format!("{} ", app.search.text())),
    ])
}

/// The keys that work right now, with labels when they fit and just the keys when they don't.
fn key_hints(app: &App, width: u16) -> Line<'static> {
    let keys = footer_keys(app);
    let labeled = hints_line(&keys, true);
    if labeled.width() <= width as usize {
        return labeled;
    }
    hints_line(&keys, false)
}

/// The search's keys come first, so they stay in place while typing.
fn footer_keys(app: &App) -> Vec<(&'static str, &'static str)> {
    if app.mode == Mode::Search {
        return vec![("⏎", "done"), ("esc", "clear")];
    }
    let mut keys = Vec::new();
    if !app.search.is_empty() {
        keys.push(("esc", "clear"));
    }
    keys.extend([("↑↓", "move"), ("⏎", "open"), ("y", "copy")]);
    if app.search.is_empty() {
        keys.push(("/", "search"));
    }
    keys.extend([("r", "refresh"), ("?", "help"), ("q", "quit")]);
    keys
}

/// "[r] refresh  [q] quit", or "[r] [q]" without labels.
fn hints_line(keys: &[(&str, &str)], with_labels: bool) -> Line<'static> {
    let separator = if with_labels { "  " } else { " " };
    let mut spans = Vec::new();
    for (position, (key, label)) in keys.iter().enumerate() {
        if position > 0 {
            spans.push(Span::raw(separator));
        }
        spans.push(Span::styled(format!("[{key}]"), theme::KEY));
        if with_labels {
            spans.push(Span::raw(format!(" {label}")));
        }
    }
    Line::from(spans)
}

#[cfg(test)]
mod tests {
    use crate::test_support::{
        app, app_with, config, enterprise_app, render, review_and_draft_app, snapshot,
    };
    use ratatui::crossterm::event::KeyCode;
    use ratatui::style::Color;

    const LONG_ERROR: &str =
        "GitHub rejected the token from GITHUB_TOKEN. Check or unset the variable.";

    mod frame {
        use super::*;

        #[test]
        fn it_draws_a_rounded_frame_named_after_the_app() {
            // Given
            let mut app = review_and_draft_app();

            // When
            let screen = render(&mut app, 100, 20);

            // Then
            assert!(
                screen.top_border().starts_with("╭ GitUppa "),
                "{}",
                screen.text()
            );
        }

        #[test]
        fn it_gives_the_list_the_rows_left_inside_the_frame() {
            // Given (2 border rows, 1 blank row and the footer leave 16 of 20)
            let mut app = review_and_draft_app();

            // When
            render(&mut app, 100, 20);

            // Then
            assert_eq!(app.page_height, 16);
        }
    }

    mod top_border {
        use super::*;

        #[test]
        fn it_shows_the_login_org_count_token_source_and_freshness() {
            // Given
            let mut app = review_and_draft_app();

            // When
            let screen = render(&mut app, 100, 20);

            // Then
            assert!(
                screen
                    .top_border()
                    .contains("tkok · 4 orgs · via gh · ↻ just now"),
                "{}",
                screen.text()
            );
        }

        #[test]
        fn it_names_the_enterprise_server_after_the_login() {
            // Given
            let mut app = enterprise_app().showing(snapshot(vec![]));

            // When
            let screen = render(&mut app, 100, 20);

            // Then
            assert!(
                screen
                    .top_border()
                    .contains("tkok@github.acme.com · 4 orgs · via gh · ↻ just now"),
                "{}",
                screen.text()
            );
        }

        #[test]
        fn it_names_the_enterprise_server_before_the_first_fetch() {
            // Given
            let mut app = enterprise_app();

            // When
            let screen = render(&mut app, 100, 20);

            // Then
            assert!(
                screen.top_border().contains("github.acme.com · via gh"),
                "{}",
                screen.text()
            );
        }

        #[test]
        fn it_drops_the_server_before_the_login_when_space_runs_out() {
            // Given
            let mut app = enterprise_app().showing(snapshot(vec![]));

            // When
            let screen = render(&mut app, 40, 10);

            // Then
            assert!(
                screen.top_border().contains("tkok · ↻ just now"),
                "{}",
                screen.text()
            );
        }

        #[test]
        fn it_says_just_now_for_a_snapshot_fetched_seconds_ago() {
            // Given
            let mut app = app().showing(snapshot(vec![]).fetched_seconds_ago(10));

            // When
            let screen = render(&mut app, 100, 10);

            // Then
            assert!(
                screen.top_border().contains("↻ just now"),
                "{}",
                screen.text()
            );
        }

        #[test]
        fn it_shows_how_old_a_live_snapshot_is() {
            // Given
            let mut app = app().showing(snapshot(vec![]).fetched_hours_ago(2));

            // When
            let screen = render(&mut app, 100, 10);

            // Then
            assert!(
                screen.top_border().contains("↻ 2h ago"),
                "{}",
                screen.text()
            );
        }

        #[test]
        fn it_marks_a_cached_snapshot() {
            // Given
            let mut app = app().showing_cached(snapshot(vec![]).fetched_hours_ago(2));

            // When
            let screen = render(&mut app, 100, 10);

            // Then
            assert!(
                screen.top_border().contains("cached · 2h ago"),
                "{}",
                screen.text()
            );
        }

        #[test]
        fn it_shows_a_refresh_in_progress() {
            // Given
            let mut app = review_and_draft_app();
            app.start_refresh();

            // When
            let screen = render(&mut app, 100, 10);

            // Then
            assert!(
                screen.top_border().contains("· refreshing"),
                "{}",
                screen.text()
            );
        }

        #[test]
        fn it_shimmers_the_refreshing_label_in_the_top_border() {
            // Given
            let mut app = review_and_draft_app();
            app.start_refresh();

            // When
            let screen = render(&mut app, 100, 10);

            // Then
            assert_eq!(
                screen.cell_at_in_row("GitUppa", "refreshing").fg,
                Color::Magenta
            );
        }

        #[test]
        fn it_counts_only_the_filtered_orgs() {
            // Given
            let mut app = app_with(&config().with_orgs(&["acme"])).showing(snapshot(vec![]));

            // When
            let screen = render(&mut app, 120, 20);

            // Then
            assert!(
                screen.top_border().contains("tkok · 1 org ·"),
                "{}",
                screen.text()
            );
        }

        #[test]
        fn it_drops_the_token_source_first_when_the_window_is_narrow() {
            // Given
            let mut app = review_and_draft_app();

            // When
            let screen = render(&mut app, 45, 12);

            // Then
            assert!(
                screen.top_border().contains("tkok · 4 orgs · ↻ just now"),
                "{}",
                screen.text()
            );
        }

        #[test]
        fn it_drops_the_org_count_next() {
            // Given
            let mut app = review_and_draft_app();

            // When
            let screen = render(&mut app, 35, 12);

            // Then
            assert!(
                screen.top_border().contains("tkok · ↻ just now"),
                "{}",
                screen.text()
            );
        }

        #[test]
        fn it_keeps_only_the_freshness_when_space_is_tight() {
            // Given
            let mut app = review_and_draft_app();

            // When
            let screen = render(&mut app, 30, 12);

            // Then
            let top = screen.top_border();
            assert!(top.contains("↻ just now") && !top.contains("tkok"), "{top}");
        }

        #[test]
        fn it_leaves_out_the_status_when_even_the_freshness_does_not_fit() {
            // Given
            let mut app = review_and_draft_app();

            // When
            let screen = render(&mut app, 23, 12);

            // Then
            let top = screen.top_border();
            assert!(
                top.contains(" GitUppa ") && !top.contains("just now"),
                "{top}"
            );
        }

        #[test]
        fn it_never_overlaps_the_app_name() {
            // Given
            let mut app = review_and_draft_app();

            // When
            let top_borders: Vec<String> = [30, 40, 50, 60]
                .iter()
                .map(|width| render(&mut app, *width, 12).top_border())
                .collect();

            // Then
            for top_border in top_borders {
                assert!(
                    top_border.contains(" GitUppa ") && top_border.contains("just now"),
                    "{top_border}"
                );
            }
        }

        #[test]
        fn it_keeps_the_status_in_place_when_a_refresh_starts() {
            // Given
            let mut app = review_and_draft_app();
            let before = render(&mut app, 100, 10).top_border();

            // When
            app.start_refresh();
            let during = render(&mut app, 100, 10).top_border();

            // Then
            assert_eq!(column_of("tkok", &before), column_of("tkok", &during));
        }

        #[test]
        fn it_fills_the_room_a_short_freshness_leaves_with_border() {
            // Given
            let mut app = review_and_draft_app();

            // When
            let screen = render(&mut app, 100, 10);

            // Then
            assert!(
                screen.top_border().ends_with("↻ just now ──╮"),
                "{}",
                screen.top_border()
            );
        }

        fn column_of(needle: &str, line: &str) -> usize {
            let before_needle = line.split(needle).next().unwrap_or_default();
            before_needle.chars().count()
        }
    }

    mod notices {
        use super::*;

        #[test]
        fn it_shows_a_fetch_error_above_the_list() {
            // Given
            let mut app = review_and_draft_app();
            app.apply_error("Can't reach GitHub. Showing cached data, retrying in 2m.".into());

            // When
            let screen = render(&mut app, 100, 12);

            // Then
            assert!(
                screen
                    .text()
                    .contains("Can't reach GitHub. Showing cached data"),
                "{}",
                screen.text()
            );
            assert!(screen.text().contains("#812"), "{}", screen.text());
        }

        #[test]
        fn it_collapses_notices_beyond_three_lines() {
            // Given
            let mut app = app().showing(snapshot(vec![]).with_warnings(&["w1", "w2", "w3"]));
            app.token_warning = Some("fine-grained token: may only see one org".into());

            // When
            let screen = render(&mut app, 100, 20);

            // Then
            let text = screen.text();
            assert!(
                text.contains("fine-grained token: may only see one org"),
                "{text}"
            );
            assert!(text.contains("w1"), "{text}");
            assert!(!text.contains("w2"), "{text}");
            assert!(text.contains("+2 more, press ? for details"), "{text}");
        }

        #[test]
        fn it_wraps_a_long_notice() {
            // Given
            let mut app = review_and_draft_app();
            app.apply_error(LONG_ERROR.into());

            // When
            let screen = render(&mut app, 50, 14);

            // Then
            assert!(screen.text().contains("variable."), "{}", screen.text());
            assert!(screen.text().contains("#812"), "{}", screen.text());
        }
    }

    mod body {
        use super::*;

        #[test]
        fn it_shows_a_loading_message_before_the_first_snapshot() {
            // Given
            let mut app = app();

            // When
            let screen = render(&mut app, 80, 10);

            // Then
            assert!(
                screen.text().contains("Loading pull requests…"),
                "{}",
                screen.text()
            );
            assert!(screen.top_border().contains("via gh"), "{}", screen.text());
        }

        #[test]
        fn it_shows_a_star_before_the_loading_message() {
            // Given (the spinner's first frame is a dot)
            let mut app = app();

            // When
            let screen = render(&mut app, 80, 10);

            // Then
            assert!(
                screen.text().contains("· Loading pull requests…"),
                "{}",
                screen.text()
            );
        }

        #[test]
        fn it_draws_the_loading_message_in_shimmering_magenta() {
            // Given
            let mut app = app();

            // When
            let screen = render(&mut app, 80, 10);

            // Then
            assert_eq!(screen.cell_at("Loading").fg, Color::Magenta);
        }

        #[test]
        fn it_shows_the_error_instead_of_loading_when_the_first_fetch_fails() {
            // Given
            let mut app = app();
            app.apply_error("Can't reach GitHub. Retrying in 2m.".into());

            // When
            let screen = render(&mut app, 80, 10);

            // Then
            assert!(
                screen
                    .text()
                    .contains("Can't reach GitHub. Retrying in 2m."),
                "{}",
                screen.text()
            );
            assert!(!screen.text().contains("Loading"), "{}", screen.text());
        }

        #[test]
        fn it_explains_what_was_searched_when_nothing_needs_you() {
            // Given
            let mut app = app().showing(snapshot(vec![]));

            // When
            let screen = render(&mut app, 120, 12);

            // Then
            let text = screen.text();
            assert!(text.contains("Nothing needs you right now."), "{text}");
            assert!(
                text.contains(
                    "Searched as tkok across 4 orgs, token via gh (OAuth). Team requests: off."
                ),
                "{text}"
            );
        }

        #[test]
        fn it_reports_the_team_setting_that_was_searched_not_the_current_one() {
            // Given
            let mut app = app().showing(snapshot(vec![]));
            app.team_requests = true;

            // When
            let screen = render(&mut app, 120, 12);

            // Then
            assert!(
                screen.text().contains("Team requests: off."),
                "{}",
                screen.text()
            );
        }

        #[test]
        fn it_names_the_org_filter_when_nothing_needs_you() {
            // Given
            let mut app =
                app_with(&config().with_orgs(&["acme", "globex"])).showing(snapshot(vec![]));

            // When
            let screen = render(&mut app, 140, 12);

            // Then
            assert!(
                screen
                    .text()
                    .contains("Searched as tkok in acme, globex, token via gh"),
                "{}",
                screen.text()
            );
            assert!(!screen.text().contains("across"), "{}", screen.text());
        }

        #[test]
        fn it_wraps_the_empty_state_explanation_on_a_narrow_screen() {
            // Given
            let mut app = app().showing(snapshot(vec![]));

            // When
            let screen = render(&mut app, 40, 12);

            // Then
            assert!(screen.text().contains("off."), "{}", screen.text());
        }

        #[test]
        fn it_wraps_a_long_message_instead_of_cutting_it_off() {
            // Given
            let mut app = app();
            app.apply_error(LONG_ERROR.into());

            // When
            let screen = render(&mut app, 40, 12);

            // Then
            assert!(screen.text().contains("variable."), "{}", screen.text());
        }
    }

    mod body_while_searching {
        use super::*;

        #[test]
        fn it_says_when_nothing_matches_the_search() {
            // Given
            let mut app = review_and_draft_app().searched_for("billing");

            // When
            let screen = render(&mut app, 100, 20);

            // Then
            assert!(
                screen
                    .text()
                    .contains("No pull requests match \"billing\"."),
                "{}",
                screen.text()
            );
            assert!(
                screen.text().contains("Press Esc to clear the search."),
                "{}",
                screen.text()
            );
            assert!(
                !screen.text().contains("Nothing needs you"),
                "{}",
                screen.text()
            );
        }

        #[test]
        fn it_lists_only_the_matches() {
            // Given
            let mut app = review_and_draft_app().searched_for("rate");

            // When
            let screen = render(&mut app, 100, 20);

            // Then
            assert!(screen.text().contains("rate limit"), "{}", screen.text());
            assert!(!screen.text().contains("IN PROGRESS"), "{}", screen.text());
        }
    }

    mod footer {
        use super::*;

        #[test]
        fn it_shows_the_keys_with_their_labels() {
            // Given
            let mut app = review_and_draft_app();

            // When
            let screen = render(&mut app, 100, 20);

            // Then
            assert!(
                screen.footer().contains(
                    "[↑↓] move  [⏎] open  [y] copy  [/] search  [r] refresh  [?] help  [q] quit"
                ),
                "{}",
                screen.text()
            );
        }

        #[test]
        fn it_shows_the_search_and_how_to_finish_or_clear_it_while_typing() {
            // Given
            let mut app = review_and_draft_app();
            app.press(KeyCode::Char('/'));
            app.type_text("rate");

            // When
            let screen = render(&mut app, 100, 20);

            // Then
            assert!(screen.footer().contains("/ rate"), "{}", screen.text());
            assert!(
                screen.footer().contains("[⏎] done  [esc] clear"),
                "{}",
                screen.text()
            );
            assert!(!screen.footer().contains("[q]"), "{}", screen.text());
        }

        #[test]
        fn it_keeps_the_keys_in_place_while_typing() {
            // Given
            let mut app = review_and_draft_app();
            app.press(KeyCode::Char('/'));
            app.type_text("r");
            let before = render(&mut app, 100, 20).footer();

            // When
            app.type_text("ate");
            let after = render(&mut app, 100, 20).footer();

            // Then
            assert_eq!(before.find("[⏎] done"), after.find("[⏎] done"), "{after}");
        }

        #[test]
        fn it_shows_a_kept_search_and_how_to_clear_it() {
            // Given
            let mut app = review_and_draft_app().searched_for("rate");

            // When
            let screen = render(&mut app, 100, 20);

            // Then
            assert!(screen.footer().contains("/ rate"), "{}", screen.text());
            assert!(
                screen.footer().contains(
                    "[esc] clear  [↑↓] move  [⏎] open  [y] copy  [r] refresh  [?] help  [q] quit"
                ),
                "{}",
                screen.text()
            );
            assert!(!screen.footer().contains("[/]"), "{}", screen.text());
        }

        #[test]
        fn it_shows_a_local_notice_in_place_of_the_keys() {
            // Given
            let mut app = review_and_draft_app();
            app.open_failed();

            // When
            let screen = render(&mut app, 100, 20);

            // Then
            assert!(
                screen
                    .footer()
                    .contains("Couldn't open browser. Press y to copy the link."),
                "{}",
                screen.text()
            );
            assert!(!screen.footer().contains("[q]"), "{}", screen.text());
        }

        #[test]
        fn it_keeps_the_list_in_place_while_a_notice_shows() {
            // Given
            let mut app = review_and_draft_app();
            let before = render(&mut app, 100, 20).text();

            // When
            app.open_failed();
            let after = render(&mut app, 100, 20).text();

            // Then
            let list = |screen: &str| -> Vec<String> {
                screen.lines().skip(1).take(14).map(String::from).collect()
            };
            assert_eq!(list(&before), list(&after), "{after}");
        }

        #[test]
        fn it_cuts_a_long_notice_to_fit() {
            // Given
            let mut app = review_and_draft_app();
            app.notice = Some(format!("Copied https://x/{}", "a".repeat(100)));

            // When
            let screen = render(&mut app, 50, 12);

            // Then
            assert!(
                screen.footer().contains("Copied https://x/aaa"),
                "{}",
                screen.text()
            );
            assert!(screen.footer().contains('…'), "{}", screen.text());
        }

        #[test]
        fn it_shows_only_the_keys_when_the_labels_do_not_fit() {
            // Given
            let mut app = review_and_draft_app();

            // When
            let screen = render(&mut app, 50, 12);

            // Then
            assert!(screen.footer().contains("[q]"), "{}", screen.text());
            assert!(!screen.footer().contains("quit"), "{}", screen.text());
        }
    }

    mod robustness {
        use super::*;

        #[test]
        fn it_does_not_panic_on_a_tiny_terminal() {
            // Given
            let sizes = [(40, 10), (20, 5), (1, 1), (100, 2)];

            // When
            for (width, height) in sizes {
                render(&mut review_and_draft_app(), width, height);
                render(&mut review_and_draft_app().with_help_open(), width, height);
                render(
                    &mut review_and_draft_app().searched_for("rate"),
                    width,
                    height,
                );
                render(
                    &mut review_and_draft_app().searched_for("billing"),
                    width,
                    height,
                );
            }

            // Then (reaching this point means nothing panicked)
        }

        #[test]
        fn it_uses_only_named_terminal_colors() {
            // Given (named colors follow the user's theme; RGB or palette indexes would not)
            let mut app = review_and_draft_app();
            app.apply_error("boom".into());

            // When
            let screens = [
                render(&mut app, 100, 30),
                render(&mut review_and_draft_app().with_help_open(), 100, 30),
            ];

            // Then
            for screen in &screens {
                for cell in screen.cells() {
                    for color in [cell.fg, cell.bg] {
                        assert!(
                            !matches!(color, Color::Rgb(..) | Color::Indexed(_)),
                            "{color:?}"
                        );
                    }
                }
            }
        }
    }
}

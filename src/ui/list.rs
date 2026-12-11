use chrono::{DateTime, Utc};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{List, ListItem};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use super::format::{ci_text, relative_age};
use super::theme;
use crate::app::{App, Row};
use crate::model::{Entry, Group};

const HIGHLIGHT: &str = "▶ ";
/// Spaces between adjacent columns, and the tighter spacing used when room runs out.
const GAP: usize = 3;
const NARROW_GAP: usize = 2;
const MIN_TITLE_WIDTH: usize = 20;
const MIN_REPO_WIDTH: usize = 12;
const MIN_STATUS_WIDTH: usize = 8;
const MAX_REPO_WIDTH: usize = 24;
const MAX_AUTHOR_WIDTH: usize = 14;
/// The CI column is at least this wide, so the label fits.
const CI_WIDTH: usize = 2;
const AGE_WIDTH: usize = 4;
const REPO_LABEL: &str = "REPO";
const PR_LABEL: &str = "PR";
const AUTHOR_LABEL: &str = "AUTHOR";
const STATUS_LABEL: &str = "STATUS";
const LABELS: [&str; 7] = [
    REPO_LABEL,
    PR_LABEL,
    "TITLE",
    AUTHOR_LABEL,
    "CI",
    "AGE",
    STATUS_LABEL,
];

/// Renders the grouped PR list. The caller has already handled the empty states.
pub(super) fn draw(frame: &mut Frame, app: &mut App, area: Rect, now: DateTime<Utc>) {
    let Some(snapshot) = &app.snapshot else {
        return;
    };
    let row_width = (area.width as usize).saturating_sub(HIGHLIGHT.width());
    let columns = Columns::for_entries(
        snapshot
            .sections
            .iter()
            .flat_map(|section| section.entries.iter()),
        row_width,
    );
    let items: Vec<ListItem> = app
        .rows()
        .into_iter()
        .map(|row| match row {
            Row::Header { group, count } => header_item(group, count),
            Row::Rule { group } => ListItem::new(Line::styled(
                "─".repeat(row_width),
                theme::group_rule(group),
            )),
            Row::Labels => {
                ListItem::new(columns.line(LABELS.map(|label| (label.to_string(), theme::LABELS))))
            }
            Row::Spacer => ListItem::new(""),
            Row::Pr { section, index } => {
                let section = &snapshot.sections[section];
                pr_item(&section.entries[index], section.group, &columns, now)
            }
        })
        .collect();

    keep_group_heading_visible(app);
    let list = List::new(items)
        .highlight_symbol(HIGHLIGHT)
        .highlight_style(theme::SELECTED);
    frame.render_stateful_widget(list, area, &mut app.list_state);
}

/// Column widths shared by the label row and every PR row, so they line up.
struct Columns {
    repo: usize,
    number: usize,
    title: usize,
    /// None when the column was dropped to make room for the title.
    author: Option<usize>,
    /// Wider than the symbol while CI runs, to fit a check count.
    ci: usize,
    /// None when the column was dropped to make room for the title.
    age: Option<usize>,
    status: usize,
    /// Spaces between adjacent columns.
    gap: usize,
}

impl Columns {
    /// Widths that fit `entries` in `width` columns, giving the title whatever is left.
    fn for_entries<'a>(entries: impl Iterator<Item = &'a Entry>, width: usize) -> Columns {
        let mut columns = Columns::measure(entries);
        columns.make_room_for_title(width);
        columns.cut_overflow(width);
        columns.title = width.saturating_sub(columns.fixed_width());
        columns
    }

    /// Lays out one row's cells, each fitted to its column.
    ///
    /// The cells are repo, PR, title, author, CI, age and status. Cells of dropped columns
    /// are skipped.
    fn line(&self, cells: [(String, Style); 7]) -> Line<'static> {
        let [repo, number, title, author, ci, age, status] = cells;
        let mut placed = vec![
            (repo, self.repo),
            (number, self.number),
            (title, self.title),
        ];
        if let Some(width) = self.author {
            placed.push((author, width));
        }
        placed.push((ci, self.ci));
        if let Some(width) = self.age {
            placed.push((age, width));
        }
        placed.push((status, self.status));

        let mut spans = Vec::new();
        for (position, ((text, style), width)) in placed.into_iter().enumerate() {
            if position > 0 {
                spans.push(Span::raw(" ".repeat(self.gap)));
            }
            spans.push(Span::styled(fit(&text, width), style));
        }
        Line::from(spans)
    }

    /// The widest value of each column (at least its label), within the column maximums.
    /// The title width is still unknown.
    fn measure<'a>(entries: impl Iterator<Item = &'a Entry>) -> Columns {
        let mut repo = REPO_LABEL.width();
        let mut number = PR_LABEL.width();
        let mut author = AUTHOR_LABEL.width();
        let mut status = STATUS_LABEL.width();
        let mut ci = CI_WIDTH;
        for Entry { pr, reason } in entries {
            ci = ci.max(ci_text(pr.ci, pr.checks).width());
            repo = repo.max(pr.repo.width());
            number = number.max(format!("#{}", pr.number).width());
            author = author.max(pr.author.width());
            status = status.max(reason.label().width());
        }
        Columns {
            repo: repo.min(MAX_REPO_WIDTH),
            number,
            title: 0,
            author: Some(author.min(MAX_AUTHOR_WIDTH)),
            ci,
            age: Some(AGE_WIDTH),
            status,
            gap: GAP,
        }
    }

    /// Narrows or drops other columns, one step at a time, while the title is too narrow.
    ///
    /// The title matters most, and STATUS is the only place the reason shows, so those two
    /// give up room last.
    fn make_room_for_title(&mut self, width: usize) {
        if self.title_shortfall(width) > 0 {
            self.author = None;
        }
        if self.title_shortfall(width) > 0 {
            self.gap = NARROW_GAP;
        }
        if self.title_shortfall(width) > 0 {
            self.repo = shrink(self.repo, self.title_shortfall(width), MIN_REPO_WIDTH);
        }
        if self.title_shortfall(width) > 0 {
            self.age = None;
        }
        if self.title_shortfall(width) > 0 {
            self.status = shrink(self.status, self.title_shortfall(width), MIN_STATUS_WIDTH);
        }
    }

    /// How many columns the title is short of its minimum width.
    fn title_shortfall(&self, width: usize) -> usize {
        (MIN_TITLE_WIDTH + self.fixed_width()).saturating_sub(width)
    }

    /// Width of every column except the title, plus all gaps.
    fn fixed_width(&self) -> usize {
        let others = [
            Some(self.repo),
            Some(self.number),
            self.author,
            Some(self.ci),
            self.age,
            Some(self.status),
        ];
        let present: Vec<usize> = others.into_iter().flatten().collect();
        let gaps = self.gap * present.len(); // one gap per column, counting the title
        present.iter().sum::<usize>() + gaps
    }

    /// Still too wide for the terminal: cut repo, then status, so rows never overflow.
    fn cut_overflow(&mut self, width: usize) {
        self.repo = shrink(self.repo, self.overflow(width), 0);
        self.status = shrink(self.status, self.overflow(width), 0);
    }

    /// How many columns the row is wider than `width`, with an empty title.
    fn overflow(&self, width: usize) -> usize {
        self.fixed_width().saturating_sub(width)
    }
}

/// Reduces `width` by up to `by`, but not below `min` (or its current value, if smaller).
fn shrink(width: usize, by: usize, min: usize) -> usize {
    width.saturating_sub(by).max(min.min(width))
}

/// Truncates and pads to exactly `width` display columns.
fn fit(text: &str, width: usize) -> String {
    let truncated = truncate(text, width);
    let padding = width.saturating_sub(truncated.width());
    format!("{truncated}{}", " ".repeat(padding))
}

/// Truncates to `width` display columns, ending with an ellipsis when cut.
fn truncate(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.to_string();
    }
    if width == 0 {
        return String::new();
    }
    let mut truncated = String::new();
    let mut used = 0;
    for grapheme in text.graphemes(true) {
        let grapheme_width = grapheme.width();
        if used + grapheme_width > width - 1 {
            break;
        }
        truncated.push_str(grapheme);
        used += grapheme_width;
    }
    truncated.push('…');
    truncated
}

/// A group's header row: its title and how many PRs it holds.
fn header_item(group: Group, count: usize) -> ListItem<'static> {
    ListItem::new(Line::from(vec![
        Span::styled(group.title(), theme::group_heading(group)),
        Span::raw(format!(" ({count})")),
    ]))
}

/// One PR's row, dimmed when it's a draft.
fn pr_item(
    entry: &Entry,
    group: Group,
    columns: &Columns,
    now: DateTime<Utc>,
) -> ListItem<'static> {
    let pr = &entry.pr;
    let line = columns.line([
        (pr.repo.clone(), theme::REPO),
        (format!("#{}", pr.number), theme::NUMBER),
        (pr.title.clone(), theme::TITLE),
        (pr.author.clone(), theme::AUTHOR),
        (ci_text(pr.ci, pr.checks), theme::ci_style(pr.ci)),
        (
            format!("{:>3}", relative_age(pr.updated_at, now)),
            Style::new(),
        ),
        (entry.reason.label().to_string(), theme::group_text(group)),
    ]);
    let item = ListItem::new(line);
    if pr.is_draft {
        item.style(theme::DRAFT)
    } else {
        item
    }
}

/// The list only scrolls far enough to show the selected row. When that is the first PR of
/// a group, scroll a little further so the group's header, rule and labels show too, and for
/// the first group everything above it, such as the compact layout's labels.
fn keep_group_heading_visible(app: &mut App) {
    let Some(selected) = app.list_state.selected() else {
        return;
    };
    let rows = app.rows();
    let Some(Row::Pr { index: 0, .. }) = rows.get(selected).copied() else {
        return;
    };
    let heading_rows = rows[..selected]
        .iter()
        .rev()
        .take_while(|row| matches!(row, Row::Header { .. } | Row::Rule { .. } | Row::Labels))
        .count();
    let first_group = !rows[..selected]
        .iter()
        .any(|row| matches!(row, Row::Pr { .. }));
    let heading = if first_group {
        0
    } else {
        selected - heading_rows
    };
    let offset = app.list_state.offset_mut();
    *offset = (*offset).min(heading);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::model::Pr;
    use crate::test_support::{
        app, app_with, config, pr, render, review_and_draft_app, section, snapshot,
    };
    use ratatui::crossterm::event::KeyCode;
    use ratatui::style::{Color, Modifier};

    fn app_with_one(group: Group, pr: Pr) -> App {
        app().showing(snapshot(vec![section(group, vec![pr])]))
    }

    mod groups {
        use super::*;

        #[test]
        fn it_shows_each_group_with_its_title_and_count() {
            // Given
            let mut app = review_and_draft_app();

            // When
            let screen = render(&mut app, 100, 20);

            // Then
            assert!(
                screen.text().contains("AWAITING YOUR REVIEW (1)"),
                "{}",
                screen.text()
            );
            assert!(
                screen.text().contains("IN PROGRESS (1)"),
                "{}",
                screen.text()
            );
        }

        #[test]
        fn it_draws_a_rule_and_column_labels_under_each_heading() {
            // Given
            let mut app = review_and_draft_app();

            // When
            let screen = render(&mut app, 100, 20);

            // Then
            let text = screen.text();
            let lines: Vec<&str> = text.lines().collect();
            let heading = lines
                .iter()
                .position(|line| line.contains("AWAITING YOUR REVIEW (1)"))
                .unwrap();
            assert!(lines[heading + 1].contains("──────────"), "{text}");
            let labels = screen.row_containing("REPO");
            for label in ["PR", "TITLE", "AUTHOR", "CI", "AGE", "STATUS"] {
                assert!(labels.contains(label), "{labels}");
            }
        }

        #[test]
        fn it_does_not_show_emoji_in_headings() {
            // Given
            let mut app = review_and_draft_app();

            // When
            let screen = render(&mut app, 100, 20);

            // Then
            for emoji in ["👀", "🔧", "🚀", "📝", "⏳"] {
                assert!(!screen.text().contains(emoji), "{}", screen.text());
            }
        }

        #[test]
        fn it_brings_back_the_heading_when_scrolling_up_to_a_groups_first_pr() {
            // Given
            let many = |prefix: &str| -> Vec<Pr> {
                (0..10)
                    .map(|number| pr(&format!("https://x/{prefix}{number}")).numbered(number))
                    .collect()
            };
            let mut app = app().showing(snapshot(vec![
                section(Group::Review, many("r")),
                section(Group::Build, many("b")),
            ]));
            render(&mut app, 80, 14);
            app.press(KeyCode::End);
            render(&mut app, 80, 14);

            // When
            app.press(KeyCode::Home);
            let screen = render(&mut app, 80, 14);

            // Then
            assert!(
                screen.text().contains("AWAITING YOUR REVIEW (10)"),
                "{}",
                screen.text()
            );
            assert!(screen.text().contains("STATUS"), "{}", screen.text());
        }

        #[test]
        fn it_brings_back_the_labels_on_top_when_scrolling_up_in_the_compact_layout() {
            // Given
            let many = |prefix: &str| -> Vec<Pr> {
                (0..10)
                    .map(|number| pr(&format!("https://x/{prefix}{number}")).numbered(number))
                    .collect()
            };
            let mut app = app_with(&config().compact()).showing(snapshot(vec![
                section(Group::Review, many("r")),
                section(Group::Build, many("b")),
            ]));
            render(&mut app, 80, 14);
            app.press(KeyCode::End);
            render(&mut app, 80, 14);

            // When
            app.press(KeyCode::Home);
            let screen = render(&mut app, 80, 14);

            // Then
            assert!(screen.text().contains("STATUS"), "{}", screen.text());
            assert!(
                screen.text().contains("AWAITING YOUR REVIEW (10)"),
                "{}",
                screen.text()
            );
        }
    }

    mod rows {
        use super::*;

        #[test]
        fn it_shows_the_repo_number_title_ci_and_age_of_each_pr() {
            // Given
            let mut app = review_and_draft_app();

            // When
            let screen = render(&mut app, 100, 20);

            // Then
            let row = screen.row_containing("#812");
            assert!(row.contains("▶ "), "the selected row is marked: {row}");
            for part in ["acme/api", "Add rate limiter", "jdoe", "✓", "2h"] {
                assert!(row.contains(part), "{row}");
            }
        }

        #[test]
        fn it_widens_the_ci_column_to_fit_a_check_count() {
            // Given
            let mut app = app().showing(snapshot(vec![section(
                Group::Waiting,
                vec![
                    pr("https://x/1").numbered(1),
                    pr("https://x/2").numbered(2).running_checks(12, 15),
                ],
            )]));

            // When
            let screen = render(&mut app, 120, 12);

            // Then
            let column = |line: String, marker: &str| {
                let start = line.find(marker).expect(marker);
                line[..start].chars().count()
            };
            let ages = column(screen.row_containing("AGE"), "AGE");
            let count_end = column(screen.row_containing("12/15"), "12/15") + "12/15".len();
            assert!(count_end < ages, "{}", screen.text());
            assert_eq!(
                column(screen.row_containing("#1"), "1m"),
                column(screen.row_containing("#2"), "1m"),
                "ages line up:\n{}",
                screen.text()
            );
        }

        #[test]
        fn it_keeps_the_ci_column_narrow_while_nothing_runs() {
            // Given
            let mut app = app_with_one(Group::Waiting, pr("https://x/1").numbered(1));

            // When
            let screen = render(&mut app, 120, 12);

            // Then
            let labels = screen.row_containing("AGE");
            assert!(labels.contains("CI   AGE"), "{labels}");
        }

        #[test]
        fn it_shows_why_a_pr_is_in_its_group() {
            // Given
            let mut app = app_with_one(Group::Fix, pr("https://x/40").numbered(40).failing_ci());

            // When
            let screen = render(&mut app, 100, 12);

            // Then
            assert!(
                screen.row_containing("#40").contains("CI failing"),
                "{}",
                screen.text()
            );
        }

        #[test]
        fn it_dims_a_draft() {
            // Given
            let mut app = review_and_draft_app();

            // When
            let screen = render(&mut app, 100, 20);

            // Then
            assert!(
                screen
                    .cell_at("Blog layout")
                    .modifier
                    .contains(Modifier::DIM)
            );
        }

        #[test]
        fn it_marks_the_selected_row_with_a_soft_background() {
            // Given
            let mut app = review_and_draft_app();

            // When
            let screen = render(&mut app, 100, 20);

            // Then
            let title = screen.cell_at("Add rate limiter");
            assert_eq!(title.bg, Color::DarkGray);
            assert!(title.modifier.contains(Modifier::BOLD));
            assert!(!title.modifier.contains(Modifier::REVERSED));
        }

        #[test]
        fn it_draws_titles_in_the_terminal_default_color_so_light_themes_can_read_them() {
            // Given
            let mut app = review_and_draft_app();

            // When
            let screen = render(&mut app, 100, 20);

            // Then
            assert_eq!(screen.cell_at("Blog layout").fg, Color::Reset);
        }

        #[test]
        fn it_keeps_the_no_checks_dot_visible_on_the_selected_row() {
            // Given
            let mut app = app_with_one(Group::Build, pr("https://x/9").numbered(9).without_ci());

            // When
            let screen = render(&mut app, 100, 12);

            // Then
            let dot = screen.cell_at_in_row("#9", "·");
            assert_eq!(dot.fg, Color::Gray);
            assert_ne!(dot.fg, dot.bg);
        }
    }

    mod narrow_windows {
        use super::*;

        #[test]
        fn it_drops_the_author_first() {
            // Given
            let mut app = review_and_draft_app();

            // When
            let screen = render(&mut app, 50, 10);

            // Then
            assert!(!screen.text().contains("jdoe"), "{}", screen.text());
            assert!(screen.text().contains("#812"), "{}", screen.text());
        }

        #[test]
        fn it_keeps_the_title_readable_at_72_columns() {
            // Given (a 72-column pane once squeezed titles to 3 characters)
            let reviewed = pr("https://x/7445")
                .in_repo("globex/globex-storefront-v2")
                .numbered(7445)
                .titled("Improve the importer for large projects")
                .by("Wilhelmina")
                .reviewed_by_me()
                .with_new_commits_since_my_review();
            let mut app = app_with_one(Group::Waiting, reviewed);

            // When
            let screen = render(&mut app, 72, 10);

            // Then (MIN_TITLE_WIDTH: 19 characters and an ellipsis)
            assert!(
                screen.text().contains("Improve the importe"),
                "{}",
                screen.text()
            );
        }

        #[test]
        fn it_shortens_a_long_reason_instead_of_hiding_it() {
            // Given
            let re_review = pr("https://x/7")
                .numbered(7)
                .changes_requested()
                .awaiting_review();

            // When
            let rows: Vec<String> = [40, 50, 60]
                .iter()
                .map(|width| {
                    let mut app = app_with_one(Group::Waiting, re_review.clone());
                    render(&mut app, *width, 12).row_containing("#7")
                })
                .collect();

            // Then
            for row in rows {
                assert!(row.contains('✓'), "{row}");
                assert!(row.contains("in re-r"), "{row}");
            }
        }

        #[test]
        fn it_truncates_a_wide_title_by_display_width() {
            // Given
            let wide = pr("https://x/1")
                .titled("修正 🚀 ログイン リダイレクト の 問題 を 修正 する 長い タイトル");
            let mut app = app_with_one(Group::Build, wide);

            // When
            let screen = render(&mut app, 60, 10);

            // Then
            assert!(screen.text().contains('…'), "{}", screen.text());
        }

        #[test]
        fn it_keeps_an_emoji_title_within_the_row() {
            // Given
            let gitmoji = pr("https://x/1")
                .titled("♻️ ⚡️ ✏️ 🏗️ refactor the importer pipeline")
                .updated_minutes_ago(5);
            let mut app = app_with_one(Group::Build, gitmoji);

            // When
            let screen = render(&mut app, 72, 10);

            // Then
            let row = screen.row_containing("#1");
            assert!(row.contains('✓') && row.contains("5m"), "{}", screen.text());
        }
    }

    // Tested directly: once ratatui clips a row, an overflow can't be seen on screen.
    mod column_widths {
        use super::*;
        use crate::model::Entry;

        fn entries() -> Vec<Entry> {
            let long = pr("a")
                .in_repo("globex/globex-storefront-v2")
                .numbered(7471)
                .by("Wilhelmina")
                .changes_requested()
                .awaiting_review();
            section(Group::Waiting, vec![long, pr("b")]).entries
        }

        fn row_width(columns: &Columns) -> usize {
            let wide_cells = LABELS.map(|label| (label.repeat(10), Style::new()));
            columns.line(wide_cells).width()
        }

        #[test]
        fn it_does_not_overflow_a_row_at_any_width() {
            // Given (below about 20 columns the PR number and CI symbol alone don't fit)
            let widths = 24..140;

            // When
            let overflows: Vec<(usize, usize)> = widths
                .map(|width| {
                    (
                        width,
                        row_width(&Columns::for_entries(entries().iter(), width)),
                    )
                })
                .filter(|(width, used)| used > width)
                .collect();

            // Then
            assert!(overflows.is_empty(), "{overflows:?}");
        }

        #[test]
        fn it_keeps_the_title_and_the_full_reason_in_a_72_column_pane() {
            // Given (a 72-column pane leaves 66 columns for a row)
            let width = 66;

            // When
            let columns = Columns::for_entries(entries().iter(), width);

            // Then
            assert!(columns.title >= MIN_TITLE_WIDTH, "title {}", columns.title);
            assert!(
                columns.status >= "in re-review".len(),
                "status {}",
                columns.status
            );
        }

        #[test]
        fn it_cuts_the_repo_before_the_reason_when_space_runs_out() {
            // Given
            let widths = 30..140;

            // When
            let narrowest_status = widths
                .map(|width| Columns::for_entries(entries().iter(), width).status)
                .min()
                .unwrap();

            // Then
            assert!(
                narrowest_status >= MIN_STATUS_WIDTH,
                "status {narrowest_status}"
            );
        }
    }

    // Tested directly: grapheme edge cases are unreadable through a rendered screen.
    mod truncation {
        use super::*;

        #[test]
        fn it_keeps_text_that_fits() {
            // Given
            let text = "abc";

            // When
            let truncated = truncate(text, 3);

            // Then
            assert_eq!(truncated, "abc");
        }

        #[test]
        fn it_ends_cut_text_with_an_ellipsis() {
            // Given
            let text = "abcd";

            // When
            let truncated = truncate(text, 3);

            // Then
            assert_eq!(truncated, "ab…");
        }

        #[test]
        fn it_counts_wide_characters_as_two_columns() {
            // Given
            let text = "ab🚀cd";

            // When
            let truncated = truncate(text, 4);

            // Then
            assert_eq!(truncated, "ab…");
        }

        #[test]
        fn it_keeps_emoji_with_modifiers_whole() {
            // Given (✔️ is U+2714 + U+FE0F: one grapheme, two columns)
            let checkmark = "✔️ done";
            let family = "👨‍👩‍👧 family";

            // When
            let truncated = [truncate(checkmark, 3), truncate(family, 4)];

            // Then
            assert_eq!(truncated, ["✔️…".to_string(), "👨‍👩‍👧 …".to_string()]);
        }

        #[test]
        fn it_returns_nothing_for_zero_width() {
            // Given
            let text = "abc";

            // When
            let truncated = truncate(text, 0);

            // Then
            assert_eq!(truncated, "");
        }
    }
}

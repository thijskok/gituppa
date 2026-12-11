//! Every color and text style the UI uses. Only named ANSI colors, so the user's terminal
//! theme decides the actual shades.

use ratatui::style::{Color, Modifier, Style};

use crate::model::{Ci, Group};

pub const APP_NAME: Style = Style::new().add_modifier(Modifier::BOLD);
pub const HEADING: Style = Style::new().add_modifier(Modifier::BOLD);
pub const REPO: Style = Style::new().fg(Color::Cyan);
pub const NUMBER: Style = Style::new().fg(Color::Blue).add_modifier(Modifier::BOLD);
/// The terminal's own text color, so titles read on light and dark themes alike.
pub const TITLE: Style = Style::new().fg(Color::Reset);
pub const AUTHOR: Style = Style::new().fg(Color::Magenta);
pub const LABELS: Style = Style::new().add_modifier(Modifier::DIM);
pub const SELECTED: Style = Style::new()
    .bg(Color::DarkGray)
    .add_modifier(Modifier::BOLD);
pub const DRAFT: Style = Style::new().add_modifier(Modifier::DIM);
pub const KEY: Style = Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD);
pub const ERROR: Style = Style::new().fg(Color::Red);
pub const WARNING: Style = Style::new().fg(Color::Yellow);
pub const SPINNER: Style = Style::new().fg(Color::Magenta);

/// The color that marks a group throughout the list.
pub fn group_color(group: Group) -> Color {
    match group {
        Group::Review => Color::Yellow,
        Group::Fix => Color::Red,
        Group::Merge => Color::Green,
        Group::Build => Color::Blue,
        Group::Waiting => Color::Magenta,
    }
}

/// A group's header.
pub fn group_heading(group: Group) -> Style {
    Style::new()
        .fg(group_color(group))
        .add_modifier(Modifier::BOLD)
}

/// The rule under a group's header.
pub fn group_rule(group: Group) -> Style {
    Style::new()
        .fg(group_color(group))
        .add_modifier(Modifier::DIM)
}

/// Text in a group's color, such as the STATUS column.
pub fn group_text(group: Group) -> Style {
    Style::new().fg(group_color(group))
}

/// The CI symbol, colored by result.
pub fn ci_style(ci: Ci) -> Style {
    let color = match ci {
        Ci::Success => Color::Green,
        Ci::Failure => Color::Red,
        Ci::Pending => Color::Yellow,
        Ci::None => Color::Gray,
    };
    Style::new().fg(color)
}

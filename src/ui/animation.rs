//! The busy indicators: a pulsing star and a color shimmer sweeping across text. Frames
//! come from the clock, so a redraw shows the next one and tests can pin them.

use chrono::{DateTime, Timelike, Utc};
use ratatui::style::{Color, Style};
use ratatui::text::Span;
use unicode_segmentation::UnicodeSegmentation;

/// The star for this moment: it pulses from a dot to a full star and back.
pub fn spinner(now: DateTime<Utc>) -> &'static str {
    const FRAMES: [&str; 10] = ["·", "✢", "✳", "✶", "✻", "✽", "✻", "✶", "✳", "✢"];
    const FRAME_MILLISECONDS: u64 = 100;
    let frame = milliseconds_into_minute(now) / FRAME_MILLISECONDS;
    FRAMES[frame as usize % FRAMES.len()]
}

/// `text` as magenta spans, with a light band (light magenta, white, light magenta) at the
/// position for this moment. The band enters from the left, crosses, and starts over.
pub fn shimmer(text: &str, now: DateTime<Utc>) -> Vec<Span<'static>> {
    const STEP_MILLISECONDS: u64 = 80;
    // The band starts three steps before the text and leaves just after it.
    const LEAD_IN: i64 = 3;
    let characters: Vec<&str> = text.graphemes(true).collect();
    let steps_per_sweep = characters.len() as u64 + LEAD_IN as u64 + 1;
    let step = milliseconds_into_minute(now) / STEP_MILLISECONDS % steps_per_sweep;
    let band_center = step as i64 - LEAD_IN;
    characters
        .iter()
        .enumerate()
        .map(|(index, character)| {
            let distance = (index as i64 - band_center).abs();
            Span::styled(character.to_string(), Style::new().fg(band_color(distance)))
        })
        .collect()
}

/// White at the band's center, light magenta next to it, magenta elsewhere.
fn band_color(distance_from_center: i64) -> Color {
    match distance_from_center {
        0 => Color::White,
        1 => Color::LightMagenta,
        _ => Color::Magenta,
    }
}

/// Milliseconds since the start of the current minute: a clock that starts at zero on a
/// whole minute, so frames line up with test time. The shimmer may skip a step once a minute.
fn milliseconds_into_minute(now: DateTime<Utc>) -> u64 {
    u64::from(now.second()) * 1000 + u64::from(now.timestamp_subsec_millis())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::now;
    use chrono::Duration;
    use ratatui::style::Color;

    fn after(milliseconds: i64) -> DateTime<Utc> {
        now() + Duration::milliseconds(milliseconds)
    }

    fn colors(spans: &[Span]) -> Vec<Option<Color>> {
        spans.iter().map(|span| span.style.fg).collect()
    }

    mod spinner {
        use super::*;

        #[test]
        fn it_pulses_through_the_stars_and_back() {
            // Given
            let moments: Vec<DateTime<Utc>> = (0..10).map(|frame| after(frame * 100)).collect();

            // When
            let frames: Vec<&str> = moments.into_iter().map(spinner).collect();

            // Then
            assert_eq!(frames, ["·", "✢", "✳", "✶", "✻", "✽", "✻", "✶", "✳", "✢"]);
        }

        #[test]
        fn it_shows_the_next_star_after_a_tenth_of_a_second() {
            // Given
            let first = after(0);

            // When
            let next = after(100);

            // Then
            assert_ne!(spinner(first), spinner(next));
        }

        #[test]
        fn it_starts_over_every_second() {
            // Given
            let first = after(0);

            // When
            let a_second_later = after(1000);

            // Then
            assert_eq!(spinner(first), spinner(a_second_later));
        }
    }

    mod shimmer {
        use super::*;

        #[test]
        fn it_keeps_the_text_as_it_is() {
            // Given
            let text = "Loading pull requests…";

            // When
            let spans = shimmer(text, after(0));

            // Then
            let joined: String = spans.iter().map(|span| span.content.as_ref()).collect();
            assert_eq!(joined, text);
        }

        #[test]
        fn it_draws_a_bright_band_over_magenta_text() {
            // Given (at 400 ms the band's center is on the third character)
            let moment = after(400);

            // When
            let spans = shimmer("abcdefg", moment);

            // Then
            assert_eq!(
                colors(&spans),
                [
                    Some(Color::Magenta),
                    Some(Color::LightMagenta),
                    Some(Color::White),
                    Some(Color::LightMagenta),
                    Some(Color::Magenta),
                    Some(Color::Magenta),
                    Some(Color::Magenta),
                ]
            );
        }

        #[test]
        fn it_moves_the_band_one_character_at_a_time() {
            // Given
            let earlier = shimmer("abcdefg", after(400));

            // When
            let later = shimmer("abcdefg", after(480));

            // Then
            assert_eq!(earlier[2].style.fg, Some(Color::White));
            assert_eq!(later[3].style.fg, Some(Color::White));
        }

        #[test]
        fn it_shows_plain_magenta_text_while_the_band_is_off_screen() {
            // Given (the band enters from the left, two steps before the first character)
            let moment = after(0);

            // When
            let spans = shimmer("abc", moment);

            // Then
            assert!(
                colors(&spans)
                    .iter()
                    .all(|color| *color == Some(Color::Magenta))
            );
        }
    }
}

//! Copying text to the clipboard: with the system's own tool when there is one, and through
//! the terminal (OSC 52) for SSH sessions, where that tool would fill the wrong machine's
//! clipboard.

use std::io::{self, Write};
use std::process::{Command, Stdio};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;

/// Puts `text` on the clipboard both ways. Neither reports whether it worked: a missing tool
/// is normal on a server, and terminals ignore OSC 52 they don't support.
pub fn copy(text: &str) {
    let _ = copy_with_system_tool(text);
    let _ = copy_through_terminal(&mut io::stdout(), text);
}

/// Pipes `text` into the first clipboard tool that runs.
fn copy_with_system_tool(text: &str) -> io::Result<()> {
    let mut last_error = io::Error::from(io::ErrorKind::NotFound);
    for (program, args) in system_tools() {
        match pipe_into(program, args, text) {
            Ok(()) => return Ok(()),
            Err(error) => last_error = error,
        }
    }
    Err(last_error)
}

/// The clipboard tools to try on this platform, in order.
fn system_tools() -> &'static [(&'static str, &'static [&'static str])] {
    if cfg!(target_os = "macos") {
        &[("pbcopy", &[])]
    } else if cfg!(windows) {
        &[("clip", &[])]
    } else {
        &[
            ("wl-copy", &[]),
            ("xclip", &["-selection", "clipboard"]),
            ("xsel", &["--clipboard", "--input"]),
        ]
    }
}

/// Runs `program` with `text` on its standard input and waits for it to succeed.
fn pipe_into(program: &str, args: &[&str], text: &str) -> io::Result<()> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(text.as_bytes())?;
    }
    if child.wait()?.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("{program} failed")))
    }
}

/// Asks the terminal to put `text` on the clipboard (OSC 52).
fn copy_through_terminal(writer: &mut impl Write, text: &str) -> io::Result<()> {
    write!(writer, "\x1b]52;c;{}\x1b\\", BASE64.encode(text))?;
    writer.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_asks_the_terminal_with_base64_text() {
        // Given
        let mut output = Vec::new();

        // When
        copy_through_terminal(&mut output, "https://x/1").unwrap();

        // Then
        assert_eq!(
            String::from_utf8(output).unwrap(),
            "\x1b]52;c;aHR0cHM6Ly94LzE=\x1b\\"
        );
    }
}

mod app;
mod auth;
mod cache;
mod clipboard;
mod config;
mod demo;
mod github;
mod grouping;
mod model;
mod terminal;
#[cfg(test)]
mod test_support;
mod ui;
mod worker;

use std::io::{self, IsTerminal};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};

use chrono::Utc;
use clap::Parser;
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event as TermEvent};

use app::{Action, App, SnapshotOrigin};
use config::Config;
use terminal::TerminalStatus;
use worker::{Event, Request};

/// The name the app shows in titles and messages.
pub const APP_NAME: &str = "GitUppa";

/// The open GitHub PRs that involve you, grouped, in your terminal.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Include review requests sent to teams you are in
    #[arg(long)]
    team_requests: bool,
    /// Show made-up PRs instead of yours: no token, cache or config needed
    #[arg(long)]
    demo: bool,
}

/// Checks the terminal, config and token, then runs the UI until the user quits.
fn main() -> ExitCode {
    let args = Args::parse();

    if !io::stdout().is_terminal() {
        eprintln!("gituppa needs an interactive terminal.");
        return ExitCode::FAILURE;
    }
    if args.demo {
        let config = Config {
            team_requests: args.team_requests,
            ..Config::default()
        };
        let mut app = App::new(&demo::token(), &config);
        let (requests, events) = demo::spawn();
        return run_terminal(&mut app, config.notify, false, &requests, &events);
    }

    let mut config = match load_config() {
        Ok(config) => config,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::FAILURE;
        }
    };
    config.team_requests |= args.team_requests;

    let Some(token) = auth::resolve_from_system() else {
        eprintln!("No GitHub credentials found.\nRun `gh auth login`, or set GITHUB_TOKEN.");
        return ExitCode::FAILURE;
    };

    let cache_path = cache::default_path();
    let mut app = App::new(&token, &config);
    if let Some(snapshot) = cache_path.as_deref().and_then(cache::load) {
        app.apply_snapshot(snapshot, SnapshotOrigin::Cache);
    }

    let (requests, events) = worker::spawn(token.clone(), cache_path);
    let in_rex = std::env::var_os("REX_BLOCK").is_some_and(|value| !value.is_empty());
    run_terminal(&mut app, config.notify, in_rex, &requests, &events)
}

/// Loads `~/.config/gituppa/config.toml`, with defaults when there's no home directory.
fn load_config() -> Result<Config, String> {
    let Some(path) = config::path() else {
        return Ok(Config::default());
    };
    config::load(&path).map_err(|detail| format!("Config error in {}: {detail}", path.display()))
}

/// Takes over the terminal, runs the UI until the user quits, and gives the terminal back.
///
/// `in_rex` turns on Rex's program status; demo mode leaves it off so it never alerts.
fn run_terminal(
    app: &mut App,
    notify: bool,
    in_rex: bool,
    requests: &Sender<Request>,
    events: &Receiver<Event>,
) -> ExitCode {
    let mut status = TerminalStatus::new(in_rex, notify);
    let stop = quit_on_signals();
    let mut terminal = ratatui::init();
    restore_title_on_panic(in_rex);
    // Title and status writes are best effort: a terminal that ignores them is fine.
    let _ = status.start(&mut io::stdout());
    let result = run(&mut terminal, app, &mut status, requests, events, &stop);
    let _ = terminal::restore(&mut io::stdout(), in_rex);
    ratatui::restore();

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("gituppa: {error}");
            ExitCode::FAILURE
        }
    }
}

/// A flag set by SIGTERM (`kill`) or SIGHUP (closed terminal).
///
/// The app then quits through its normal exit path and leaves the terminal usable. Unix
/// only; elsewhere it stays unset.
fn quit_on_signals() -> Arc<AtomicBool> {
    let stop = Arc::new(AtomicBool::new(false));
    #[cfg(unix)]
    for signal in [signal_hook::consts::SIGTERM, signal_hook::consts::SIGHUP] {
        // If registering fails, the default (abrupt) handling is what we'd have anyway.
        let _ = signal_hook::flag::register(signal, Arc::clone(&stop));
    }
    stop
}

/// Makes a crash restore the terminal title and clear the Rex status.
///
/// Chains onto ratatui's panic hook, which restores the screen.
fn restore_title_on_panic(in_rex: bool) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = terminal::restore(&mut io::stdout(), in_rex);
        previous(info);
    }));
}

/// The main loop: draws, handles a key, applies worker events and starts automatic
/// refreshes, until the user quits or a signal asks to stop.
fn run(
    terminal: &mut DefaultTerminal,
    app: &mut App,
    status: &mut TerminalStatus,
    requests: &Sender<Request>,
    events: &Receiver<Event>,
    stop: &AtomicBool,
) -> io::Result<()> {
    let mut timer = RefreshTimer::new(Instant::now(), app.refresh_interval);
    app.start_refresh();
    send_refresh(requests, app, &mut timer);

    loop {
        if stop.load(Ordering::Relaxed) {
            return Ok(()); // Leave through the normal path, which restores the terminal.
        }
        terminal.draw(|frame| ui::draw(frame, app, Utc::now()))?;
        let _ = status.update(app, &mut io::stdout());

        let action = next_action(app)?;
        if action == Action::Quit {
            return Ok(());
        }
        perform(action, app, requests, &mut timer);
        drain_events(events, app, requests, &mut timer);

        if timer.due(Instant::now()) && app.start_refresh() {
            send_refresh(requests, app, &mut timer);
        }
    }
}

/// Decides when the next automatic refresh is due.
struct RefreshTimer {
    /// When the last refresh was sent.
    last: Instant,
    interval: Duration,
}

impl RefreshTimer {
    /// A timer that counts from `now`.
    fn new(now: Instant, interval: Duration) -> Self {
        RefreshTimer {
            last: now,
            interval,
        }
    }

    /// Whether a full interval has passed since the last refresh.
    fn due(&self, now: Instant) -> bool {
        now.duration_since(self.last) >= self.interval
    }

    /// Starts counting again from `now`.
    fn reset(&mut self, now: Instant) {
        self.last = now;
    }
}

/// Asks the worker for a refresh with the current team setting, and restarts the timer.
fn send_refresh(requests: &Sender<Request>, app: &mut App, timer: &mut RefreshTimer) {
    let request = Request::Refresh {
        team_requests: app.team_requests,
    };
    // A closed channel means the worker thread is gone; the app says so.
    if requests.send(request).is_err() {
        app.worker_stopped();
    }
    timer.reset(Instant::now());
}

/// Waits a short tick for a key press and returns what it asks for.
///
/// Returns `Action::None` when nothing was pressed, so the loop keeps redrawing and polling
/// the worker.
fn next_action(app: &mut App) -> io::Result<Action> {
    if !event::poll(redraw_interval(app))? {
        return Ok(Action::None);
    }
    let TermEvent::Key(key) = event::read()? else {
        return Ok(Action::None);
    };
    Ok(app.handle_key(key))
}

/// How long to wait for a key before redrawing: often enough to animate while busy,
/// and calmer when idle.
fn redraw_interval(app: &App) -> Duration {
    let milliseconds = if app.is_busy() { 100 } else { 250 };
    Duration::from_millis(milliseconds)
}

/// Carries out a key's action. Quitting is the caller's job, since it ends the loop.
fn perform(action: Action, app: &mut App, requests: &Sender<Request>, timer: &mut RefreshTimer) {
    match action {
        Action::Open(url) => {
            if webbrowser::open(&url).is_err() {
                app.open_failed(&url);
            }
        }
        Action::Copy(text) => clipboard::copy(&text),
        Action::Refresh => send_refresh(requests, app, timer),
        Action::Quit | Action::None => {}
    }
}

/// Applies everything the worker reported since the last frame, without waiting for more.
fn drain_events(
    events: &Receiver<Event>,
    app: &mut App,
    requests: &Sender<Request>,
    timer: &mut RefreshTimer,
) {
    loop {
        let event = match events.try_recv() {
            Ok(event) => event,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                // Only a fetch in flight is waiting on the worker. When idle, the next
                // send_refresh notices the closed channel instead.
                if app.refreshing {
                    app.worker_stopped();
                }
                return;
            }
        };
        if app.apply_event(event) {
            send_refresh(requests, app, timer);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO_MINUTES: Duration = Duration::from_secs(120);

    mod refresh_timer {
        use super::*;

        #[test]
        fn it_is_not_due_before_the_interval_passed() {
            // Given
            let started = Instant::now();
            let timer = RefreshTimer::new(started, TWO_MINUTES);

            // When
            let due = timer.due(started + Duration::from_secs(119));

            // Then
            assert!(!due);
        }

        #[test]
        fn it_is_due_once_the_interval_passed() {
            // Given
            let started = Instant::now();
            let timer = RefreshTimer::new(started, TWO_MINUTES);

            // When
            let due = timer.due(started + TWO_MINUTES);

            // Then
            assert!(due);
        }

        #[test]
        fn it_starts_counting_again_after_a_reset() {
            // Given
            let started = Instant::now();
            let mut timer = RefreshTimer::new(started, TWO_MINUTES);
            timer.reset(started + TWO_MINUTES);

            // When
            let due = timer.due(started + TWO_MINUTES + Duration::from_secs(1));

            // Then
            assert!(!due);
        }

        #[test]
        fn it_uses_the_configured_interval() {
            // Given
            let started = Instant::now();
            let timer = RefreshTimer::new(started, Duration::from_secs(300));

            // When
            let due_early = timer.due(started + Duration::from_secs(299));
            let due_on_time = timer.due(started + Duration::from_secs(300));

            // Then
            assert!(!due_early);
            assert!(due_on_time);
        }
    }

    mod redraw_interval {
        use super::*;

        #[test]
        fn it_redraws_faster_while_busy() {
            // Given (the first snapshot is still loading)
            let app = crate::test_support::app();

            // When
            let interval = redraw_interval(&app);

            // Then
            assert_eq!(interval, Duration::from_millis(100));
        }

        #[test]
        fn it_redraws_at_the_normal_pace_when_idle() {
            // Given
            let app = crate::test_support::review_and_draft_app();

            // When
            let interval = redraw_interval(&app);

            // Then
            assert_eq!(interval, Duration::from_millis(250));
        }
    }
}

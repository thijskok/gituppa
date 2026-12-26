# GitUppa

[![CI](https://github.com/thijskok/gituppa/actions/workflows/ci.yml/badge.svg)](https://github.com/thijskok/gituppa/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/gituppa.svg)](https://crates.io/crates/gituppa)
[![Downloads](https://img.shields.io/crates/d/gituppa.svg)](https://crates.io/crates/gituppa)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

GitUppa is a fast terminal client for GitHub. It shows the open pull requests that involve you, grouped by what to do next, with their CI and review status.
It is built using [Rust](https://www.rust-lang.org/), together with [Ratatui](https://ratatui.rs/), and inspired by [Needle](https://github.com/cesarferreira/needle).

![GitUppa in demo mode](https://raw.githubusercontent.com/thijskok/gituppa/main/docs/demo.gif)

## Table of Contents

- [Getting Started](#getting-started)
  * [Prerequisites](#prerequisites)
  * [Installing](#installing)
  * [Logging In](#logging-in)
  * [GitHub Enterprise](#github-enterprise)
- [Usage](#usage)
  * [Groups](#groups)
  * [Keys](#keys)
- [Configuration](#configuration)
- [Terminal Title and Notifications](#terminal-title-and-notifications)
- [Troubleshooting](#troubleshooting)
- [Built With](#built-with)
- [Versioning](#versioning)
- [Authors](#authors)
- [License](#license)

## Getting Started

These instructions will get GitUppa installed and showing your pull requests in a few minutes.

### Prerequisites

All you need is a GitHub account. The [GitHub CLI](https://cli.github.com) (`gh`) is not required, but makes logging in effortless.

> Just want to look around first? Run `gituppa --demo` after installing. It shows made-up pull requests and needs no login.

### Installing

With [Homebrew](https://brew.sh), on macOS or Linux:

```bash
brew install thijskok/tap/gituppa
```

With the install script, on macOS or Linux:

```bash
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/thijskok/gituppa/releases/latest/download/gituppa-installer.sh | sh
```

On Windows, in PowerShell:

```powershell
powershell -ExecutionPolicy Bypass -c "irm https://github.com/thijskok/gituppa/releases/latest/download/gituppa-installer.ps1 | iex"
```

With Cargo, if you have Rust 1.88 or later:

```bash
cargo install gituppa
```

You can also download a binary from the [latest release](https://github.com/thijskok/gituppa/releases/latest). To update, run the same command again (`brew upgrade gituppa` for Homebrew, `cargo install gituppa --force` for Cargo).

### Logging In

GitUppa uses the first token it finds:

| Order | Source | Notes |
|---|---|---|
| 1 | `GITHUB_TOKEN` | Explicit tokens win, as with `gh` |
| 2 | `GH_TOKEN` | |
| 3 | `gh auth token` | Needs `gh`, installed and logged in |

The GitHub CLI is the easiest option. Run `gh auth login` once and there is nothing else to set up. Its token works across every org you belong to.

Personal access tokens work too. A classic token (`ghp_...`) needs the `repo` and `read:org` scopes, and GitUppa warns when one is missing. A fine-grained token (`github_pat_...`) only covers a single owner, and GitHub quietly returns fewer results instead of an error. GitUppa shows a warning when it detects one. If `gh` is also available, unset the variable to use your `gh` login instead.

That's it! Run `gituppa` and you are good to go. The top border shows which source is in use, for example `via gh`.

### GitHub Enterprise

Set `GH_HOST` to your server, as you would for `gh`:

```bash
GH_HOST=github.example.com gituppa
```

On GitHub Enterprise Server, GitUppa reads `GH_ENTERPRISE_TOKEN`, then `GITHUB_ENTERPRISE_TOKEN`, then `gh auth token --hostname`. GHE.com hosts (`*.ghe.com`) use the regular `GITHUB_TOKEN` and `GH_TOKEN`. Each server keeps its own cache.

## Usage

```bash
gituppa                  # run it
gituppa --team-requests  # also show review requests sent to your teams
gituppa --demo           # made-up PRs: no login needed, good for screenshots
```

The list loads from a local cache straight away, then refreshes in the background every 2 minutes by default.

### Groups

Pull requests are grouped by what you do next. Each one appears once, and the STATUS column says why it is in its group.

| Group | Status reasons |
|---|---|
| READY TO MERGE | ready |
| AWAITING YOUR REVIEW | first review, new commits |
| NEEDS FIXING | CI failing, changes requested, conflicts |
| IN PROGRESS | draft, no reviewer yet, commented |
| WAITING ON OTHERS | CI running, in review, in re-review, merge check, you reviewed |

"Your PR" means you opened it or it is assigned to you. Empty groups are hidden. While a review is pending, STATUS names who it waits on instead, such as `mira, jonas` or `re-review: anika`.

The CI column shows `✓` for passing, `✗` for failing and `·` for no checks. While CI runs, it shows how many checks have finished, such as `4/7`, or `⟳` when GitHub gives no count. Colors come from your terminal theme.

### Keys

| Key | Action |
|---|---|
| `↑` `↓` / `k` `j` | Move |
| `PgUp` `PgDn`, `Home` `End` | Jump |
| `Enter` | Open the PR in your browser: for a review its "Files changed" page, for failing CI its "Checks" page |
| `y` | Copy the PR's link, also over SSH where the terminal supports it |
| `/` | Search by repo, title or author: every word you type must match. `Enter` returns to the list with the search on, `Esc` clears it |
| `r` | Refresh now |
| `t` | Toggle team review requests |
| `v` | Toggle the compact layout |
| `?` | Help |
| `q`, `Esc`, `Ctrl+C` | Quit. With a search on, `Esc` clears it first |

## Configuration

GitUppa reads `~/.config/gituppa/config.toml` and writes a commented one on first run. Every setting is optional:

```toml
# Only show PRs from repositories owned by these organisations or users.
orgs = ["my-company", "my-username"]

# Start with review requests sent to your teams included (toggle with t).
team_requests = false

# Refresh automatically every this many seconds (at least 30).
refresh_secs = 120

# Start in the compact layout: column labels once on top, no rule under each group
# (toggle with v).
compact = false

# Notify you when a pull request newly needs you, in terminals that support it.
notify = true
```

`--team-requests` turns team requests on regardless of the file. A typo in a setting name stops GitUppa with a message naming it, rather than being ignored.

> Each search reads up to 200 PRs, the most recently updated first, and GitUppa warns when it leaves any out. The `orgs` filter is applied after fetching, so PRs from other orgs count toward that limit.

## Terminal Title and Notifications

GitUppa keeps the terminal title up to date, for example `GitUppa · 2 review · 2 fix` or `GitUppa · all clear`, so a tab shows what needs you while you work elsewhere. This works in any terminal that supports title changes, such as iTerm2, Terminal.app, kitty, WezTerm, Ghostty, Windows Terminal, Alacritty and tmux (with `set-titles on`). On exit the previous title comes back, or is cleared where the terminal can't restore it.

When a pull request newly needs your review or a fix, GitUppa sends a desktop notification, such as `Review web#812: Add rate limits` or `Review 2 PRs, fix 1 PR`. Rex, iTerm2, Ghostty, WezTerm and kitty show it, and Rex and Ghostty only while you are in another app. Set `notify = false` to turn it off.

In Rex, GitUppa also shows what needs you as the pane's status.

## Troubleshooting

- **The list is empty.** The empty screen tells you which account, how many orgs and which token were searched. If the org count looks too low, your token can't see those orgs. Use `gh auth login` instead of a fine-grained token.
- **"SSO not authorized for ..."** An org uses SAML single sign-on and your token isn't authorized for it. Follow the link in the message.
- **"Rate limited by GitHub"** GitUppa keeps showing cached data until the limit resets.
- **"gituppa needs an interactive terminal."** Run it directly in a terminal, not through a pipe.

## Built With

* [Ratatui](https://ratatui.rs/)
* [reqwest](https://github.com/seanmonstar/reqwest)
* [clap](https://github.com/clap-rs/clap)
* [Serde](https://serde.rs/)
* [chrono](https://github.com/chronotope/chrono)

## Versioning

GitUppa follows [SemVer](https://semver.org/). For the versions available, see the [tags](https://github.com/thijskok/gituppa/tags)
and the [releases](https://github.com/thijskok/gituppa/releases) on this repository.

## Authors

* **Thijs Kok** - *Developer* - [thijskok](https://github.com/thijskok)

GitUppa is built with [Claude](https://claude.ai). Claude wrote most of the code; I decided what to build, shaped how it looks and behaves, and tested every feature by hand before it went in.

## License

GitUppa is open-source software licensed under the [MIT license](LICENSE).

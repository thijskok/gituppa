# GitUppa

[![CI](https://github.com/thijskok/gituppa/actions/workflows/ci.yml/badge.svg)](https://github.com/thijskok/gituppa/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/gituppa.svg)](https://crates.io/crates/gituppa)
[![Downloads](https://img.shields.io/crates/d/gituppa.svg)](https://crates.io/crates/gituppa)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

A fast terminal client for GitHub. It shows the open pull requests that involve you, grouped by what to do next, with their CI and review status.

Inspired by [Needle](https://github.com/cesarferreira/needle).

![GitUppa in demo mode](https://raw.githubusercontent.com/thijskok/gituppa/main/screenshot.png)

- [Install](#install)
- [Login](#login)
- [Usage](#usage)
- [Groups](#groups)
- [Keys](#keys)
- [Configuration](#configuration)
- [Terminal title and status](#terminal-title-and-status)
- [Troubleshooting](#troubleshooting)

## Install

```bash
cargo install gituppa
```

## Login

GitUppa uses the first token it finds:

| Order | Source | Notes |
|---|---|---|
| 1 | `GITHUB_TOKEN` | Explicit tokens win, as with `gh` |
| 2 | `GH_TOKEN` | |
| 3 | `gh auth token` | Needs [gh](https://cli.github.com), installed and logged in |

**Recommended: the GitHub CLI.** Run `gh auth login` once and there is nothing else to set up. Its token works across every org you belong to.

**Personal access tokens** work too. A classic token (`ghp_...`) needs the `repo` and `read:org` scopes; GitUppa warns when one is missing. A fine-grained token (`github_pat_...`) only covers a single owner, and GitHub quietly returns fewer results instead of an error. GitUppa shows a warning when it detects one. If `gh` is also available, unset the variable to use your `gh` login instead.

The top border shows which source is in use, for example `via gh`.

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

## Groups

PRs are grouped by what you do next. Each PR appears once, and the STATUS column says why it is in its group.

| Group | Status reasons |
|---|---|
| READY TO MERGE | ready |
| AWAITING YOUR REVIEW | first review, new commits |
| NEEDS FIXING | CI failing, changes requested, conflicts |
| IN PROGRESS | draft, no reviewer yet, commented |
| WAITING ON OTHERS | CI running, in review, in re-review, merge check, you reviewed |

"Your PR" means you opened it or it is assigned to you. Empty groups are hidden.

CI: `✓` passing, `✗` failing, `·` no checks. While CI runs it shows how many checks have finished, such as `4/7`, or `⟳` when GitHub gives no count. Colors come from your terminal theme.

## Keys

| Key | Action |
|---|---|
| `↑` `↓` / `k` `j` | Move |
| `PgUp` `PgDn`, `Home` `End` | Jump |
| `Enter` | Open the PR in your browser: for a review its "Files changed" page, for failing CI its "Checks" page |
| `y` | Copy the PR's link, also over SSH where the terminal supports it |
| `r` | Refresh now |
| `t` | Toggle team review requests |
| `v` | Toggle the compact layout |
| `?` | Help |
| `q`, `Esc`, `Ctrl+C` | Quit |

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

# In Rex, let the pane alert you when something needs you.
notify = true
```

`--team-requests` turns team requests on regardless of the file. A typo in a setting name stops GitUppa with a message naming it, rather than being ignored.

The `orgs` filter is applied after fetching, so each search still returns at most 50 PRs before filtering.

## Terminal title and status

GitUppa keeps the terminal title up to date, for example `GitUppa · 2 review · 2 fix` or `GitUppa · all clear`, so a tab shows what needs you while you work elsewhere. This works in any terminal that supports title changes, such as iTerm2, Terminal.app, kitty, WezTerm, Ghostty, Windows Terminal, Alacritty and tmux (with `set-titles on`). On exit the previous title comes back, or is cleared where the terminal can't restore it.

In Rex, GitUppa also reports a program status, so the pane can alert you when a review or fix comes in.

## Troubleshooting

- **The list is empty.** The empty screen tells you which account, how many orgs and which token were searched. If the org count looks too low, your token can't see those orgs. Use `gh auth login` instead of a fine-grained token.
- **"SSO not authorized for ..."** An org uses SAML single sign-on and your token isn't authorized for it. Follow the link in the message.
- **"Rate limited by GitHub"** GitUppa keeps showing cached data until the limit resets.
- **"gituppa needs an interactive terminal."** Run it directly in a terminal, not through a pipe.

## License

MIT

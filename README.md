# GitUppa

A fast terminal client for GitHub. It shows the open pull requests that involve you, grouped, with their CI and review status.

```
╭ GitUppa ─────────────────────────────── tkok · 2 orgs · via gh · ↻ just now ╮
│                                                                             │
│   MERGE (1)                                                                 │
│   ───────────────────────────────────────────────────────────────────────── │
│   REPO              PR     TITLE                     CI   AGE    STATUS     │
│ ▶ acme/web          #455   Fix login redirect        ✓     1d    ready      │
│                                                                             │
│   FIX (1)                                                                   │
│   ───────────────────────────────────────────────────────────────────────── │
│   REPO              PR     TITLE                     CI   AGE    STATUS     │
│   acme/api          #812   Add rate limiter          ✗     2h    CI failing │
│                                                                             │
│           [↑↓] move  [⏎] open  [r] refresh  [t] teams  [?] help  [q] quit   │
╰─────────────────────────────────────────────────────────────────────────────╯
```

## Install

```bash
cargo install gituppa
```

## Login

There is nothing to set up if you use the GitHub CLI. gituppa looks for a token in this order:

1. `GITHUB_TOKEN`, then `GH_TOKEN`
2. `gh auth token`, if [gh](https://cli.github.com) is installed and logged in

The `gh` login works across every org you belong to, so it is the recommended option.

Fine-grained personal access tokens (`github_pat_...`) only cover a single owner. With one of those, GitHub quietly returns fewer results instead of an error. gituppa shows a warning when it detects one. If `gh` is also available, unset the variable to use your `gh` login instead.

## Usage

```bash
gituppa                  # run it
gituppa --team-requests  # also show review requests sent to your teams
gituppa --demo           # made-up PRs: no login needed, good for screenshots
```

The list loads from a local cache straight away, then refreshes in the background every 2 minutes by default.

## Configuration

GitUppa reads `~/.config/gituppa/config.toml` and writes a commented one on first run. Every setting is optional:

```toml
# Only show PRs from repositories owned by these organisations or users.
orgs = ["my-company", "my-username"]

# Start with review requests sent to your teams included (toggle with t).
team_requests = false

# Refresh automatically every this many seconds (at least 30).
refresh_secs = 120

# In Rex, let the pane alert (beep) when something needs you.
beep = true
```

`--team-requests` turns team requests on regardless of the file. A typo in a setting name stops GitUppa with a message naming it, rather than being ignored.

The `orgs` filter is applied after fetching, so each search still returns at most 50 PRs before filtering.

## Terminal title and Rex

GitUppa keeps the terminal title up to date, for example `GitUppa · 2 review · 2 fix` or `GitUppa · all clear`, so a tab or pane shows what needs you while you work elsewhere. This works in any terminal that supports title changes (iTerm2, Terminal.app, kitty, WezTerm, Ghostty, Windows Terminal, Alacritty, tmux with `set-titles on`). On exit the previous title comes back, or is cleared where the terminal can't restore it.

In Rex, GitUppa also reports a program status: `blocked` when REVIEW or FIX has items, `error` when a fetch fails, and `idle` otherwise. It changes only when what needs you changes, so Rex doesn't alert on every refresh.

## Groups

PRs are grouped by what you do next. Each PR appears once, and the STATUS column says why it is in its group.

| Group | Meaning | Status reasons |
|---|---|---|
| MERGE | Your PR is ready to merge | ready |
| REVIEW | Someone is waiting for your review | review requested, new commits |
| FIX | Your PR has a problem to fix | CI failing, changes requested, conflicts |
| BUILD | Your PR is not handed off yet | draft, no reviewer yet, feedback |
| WAITING | The ball is with someone else | CI running, review pending, re-review pending, approved, reviewed |

"Your PR" means you opened it or it is assigned to you. Empty groups are hidden.

CI: `✓` passing, `✗` failing, `⟳` running, `·` no checks. Colors come from your terminal theme.

## Keys

| Key | Action |
|---|---|
| `↑` `↓` / `k` `j` | Move |
| `PgUp` `PgDn`, `Home` `End` | Jump |
| `Enter` | Open the PR in your browser; for REVIEW, its "Files changed" page |
| `r` | Refresh now |
| `t` | Toggle team review requests |
| `?` | Help |
| `q`, `Esc`, `Ctrl+C` | Quit |

## Troubleshooting

- **The list is empty.** The empty screen tells you which account, how many orgs and which token were searched. If the org count looks too low, your token can't see those orgs. Use `gh auth login` instead of a fine-grained token.
- **"SSO not authorized for ..."** An org uses SAML single sign-on and your token isn't authorized for it. Follow the link in the message.
- **"Rate limited by GitHub"** gituppa keeps showing cached data until the limit resets.
- **"gituppa needs an interactive terminal."** Run it directly in a terminal, not through a pipe.

## License

MIT

# 0029. x8ai is renamed alike

**Status:** Accepted (2026-12-10).

## Context

The workspace shipped as x8ai: the `x8ai` command, "x8ai Workspace" in full,
the repository `aashirvad08/x8ai-workspace` and the Homebrew formula
`aashirvad08/tap/x8ai`. Its owner renamed it alike.

The name was in more places than the ones people see. The desktop app's bundle
identifier names the data folder and the Keychain services; `~/.x8ai` holds the
background process, MCP sockets and agents' worktrees; LazyVim's configuration
has a folder of its own; and agents are told the name, as Codex's provider id
and as the MCP server that starts workers.

## Decision

**The name is alike, in lowercase, also at the start of a sentence, as x8ai
was.** Nothing follows it: the README is titled alike, the desktop app is
alike.app, and the help begins "alike: a workspace for coding with AI agents,
in your terminal."

**Everything that carried the name carries the new one.**

| Was | Is |
| --- | --- |
| The `x8ai` command and crate, the `x8ai-*` crates | `alike`, `alike-*` |
| The repository `aashirvad08/x8ai-workspace` | `aashirvad08/alike` |
| The formula `aashirvad08/tap/x8ai` | `aashirvad08/tap/alike` |
| The bundle identifier and data folder `com.x8ai.workspace` | `com.alike.workspace` |
| The Keychain services `com.x8ai.workspace.providers` and `.mcp` | `com.alike.workspace.providers` and `.mcp` |
| `~/.x8ai/`: the background process, MCP sockets, worktrees | `~/.alike/` |
| LazyVim's folder `~/.config/x8ai-lazyvim/` | `~/.config/alike-lazyvim/` |
| The `X8AI_*` variables | `ALIKE_*` |
| `TERM_PROGRAM=x8ai-workspace` in its terminals | `TERM_PROGRAM=alike` |
| Codex's provider id and the MCP server name `x8ai`, the workers' server `x8ai--workers` | `alike`, `alike--workers` |

**What x8ai saved moves to the new names the first time alike starts:** the
data folder, the Keychain items, LazyVim's folders and the worktrees, with
Git's records of the worktrees repaired. Nothing moves while x8ai runs in the
background: alike says so and stops, and `alike --stop` stops x8ai too. Where
alike has something of its own already, as when the new desktop app ran
first, alike keeps its own, leaves x8ai's where it was, and says so once. The
tools Mason installed for LazyVim are removed rather than moved, as they fail
once moved; LazyVim installs them again. Otherwise nothing is lost, and none
of it keeps x8ai's name.

**Records 0001 to 0028 keep the name they were written with**, as a record is
never rewritten. Read x8ai there as alike.

## Consequences

- People type `alike`. The formula is renamed in the tap, so `brew upgrade`
  replaces x8ai with alike, and the `x8ai` command goes away.
- An approval that named x8ai no longer matches, and is asked again once: Codex
  with a model chosen in alike, whose provider id is one of its arguments, and
  the workers' server that `w` gives an agent.
- The desktop app has a new bundle identifier, so macOS sees a new app: its
  window and the webview's storage (the Welcome's name, the layout) start
  afresh, and macOS keeps x8ai's until they are deleted. The desktop app moves
  nothing itself: run `alike` in a terminal before opening it, or it starts
  without what x8ai saved.
- Releases up to 0.7.1 keep their names (`x8ai-0.7.1-macos.tar.gz`). GitHub
  redirects the old repository's address, downloads included, so their
  formula still installs.

## Alternatives considered

- **Keep the names things are stored under.** Only what people see and type
  would change, and nothing would move. But every new install would make
  `~/.x8ai` and `com.x8ai.workspace`, and the docs would explain the old name
  for good.
- **Read the old places as long as they exist.** Nothing would move, but two
  sets of places would stay in the code and the docs.
- **The repository `alike-workspace`.** `alike` matches the command and the
  formula.
- **"Alike", or "alike Workspace".** The owner chose alike alone, in lowercase,
  like the command.

## How it is built

1. The new name everywhere, and this record.
2. Moving what x8ai saved, the first time alike starts.
3. Version 0.8.0, and the formula renamed in the tap.

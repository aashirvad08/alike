# Working on alike

Notes for Claude Code. The README's "For contributors" section has the commands
and ground rules, and `docs/decisions/` has the reasoning. This file holds what
they don't say. The repo is public, so keep secrets and personal details out.

## How to work here

- Work goes through pull requests, pushed as `aashirvad08` only; never push to
  `main` directly. The user reviews, approves and merges them.
- On a multi-step plan, open a pull request for each finished step, say plainly
  that it is up, and carry on with the next step without waiting for the merge.
  A step whose predecessor isn't merged yet branches off it, so the pull
  requests stack; more commits can go to an open one.
- Commits look like `feat(tui): …`, `test(tui): …` and `docs: …`, with code and
  docs in separate commits.

## Where things stand

- The five-step plan to ship alike as a terminal program through Homebrew is
  done (ADRs 0020 to 0024). v0.6.0 gave it the desktop app's look (ADR 0025).
- v0.7.1 added an orchestrator, where an agent starts agents in panes (ADR 0026),
  and context between agents and settings between spaces (ADR 0027).
- It was called x8ai up to 0.7.1, and is renamed alike from 0.8.0 (ADR 0029):
  the command, crates, data paths, formula and repository, now
  `github.com/aashirvad08/alike`. Records up to 0028 still say x8ai. In the
  code, x8ai's names are left only where alike's first start moves what x8ai
  saved (`crates/tui/src/migrate.rs`, with its caller in `client.rs` and the
  keys in `services.rs`) and where `alike --stop` stops x8ai (`server.rs`).
- v0.8.0 also lists an agent's workers under it in the Agents panel, and `w`
  can put them in a tab of their own (ADR 0028).
- ADR 0030: `g` in the Agents panel sets Git up in a plain folder, so that workers
  run there without GitHub.
- The Tauri desktop app still works and shares alike's data. It may be removed
  later; that is undecided. The README is written for the terminal version.

## Not released yet

On `main` since v0.8.0. The user is holding the next release to add more features
first (said 2026-12-16): don't bump the version or tag until they ask for it. Add
each user-visible change here when it merges, use the list for the release's notes
and tag message, and empty it once the release is out. New features make the next
one 0.9.0, unless the user says otherwise.

- Git set up from the Agents panel with **g**, or when launching an agent with
  workers or a second agent, in a folder that has none. Local only, no GitHub needed (ADR 0030).
- The MIT license, and a simpler opening for the README.

## Releasing

Only when the user asks (see "Not released yet").

1. Bump `version` in `crates/tui/Cargo.toml` (alike has its own version, not the
   workspace's), and run `cargo build -p alike` to update `Cargo.lock`.
2. Open a pull request for it. Once it is merged, wait for CI on `main` to pass
   before tagging, because a release can't be cleanly taken back. CI takes 15
   to 20 minutes.
3. Make an annotated tag, `git tag -a v<version> -m "alike <version>: <summary>"`,
   and push only that tag. The release workflow fails if it doesn't match the
   crate's version.
4. Check whether the workflow's "Update the tap" step ran. It was skipped through
   v0.7.0 because the `HOMEBREW_TAP_TOKEN` secret isn't set. If skipped, update
   Homebrew by hand:
   - Take the checksum from the release's `.sha256` file.
   - Run `scripts/release/homebrew-formula.sh <version> <sha256> aashirvad08` and
     write the output to `Formula/alike.rb` in
     `github.com/aashirvad08/homebrew-tap`.
   - The diff should be three lines: `url`, `version` and `sha256`. Commit it as
     `alike <version>` and push.
5. Check it with `brew fetch --formula aashirvad08/tap/alike`, which downloads the
   package and verifies its checksum without installing it.

## Testing alike

Prefer the Rust PTY harness in `crates/tui/tests/common`, which reads the screen
through a terminal emulator:

- `Alike` stops the test's background server on drop; `hang_up()` closes the
  terminal but keeps the server.
- Wait for a space with `wait_for_space`, because the Welcome's status bar names
  the space too.
- The debug-only `ALIKE_TEST_SECRETS` and `ALIKE_TEST_MCP_SOCKETS` keep tests
  away from the Keychain.

### Running the real program by hand

Set `HOME` and `ALIKE_DATA_DIR` to a `mktemp -d` folder so the real data stays
untouched, keeping the real `CARGO_HOME` and `RUSTUP_HOME` if going through cargo.
The server's socket path has to fit macOS's 104-byte limit, so avoid long
temporary paths. Afterwards, check that no `alike --server` is left running.

The Welcome behaves differently from a space:

- Inside a project folder it reads "Enter opens <folder>, or type a command…".
  "Type a command" appears only with no folder to offer.
- Ctrl-g is a prefix only inside a space. On the Welcome, `q` lands in the command
  line; quit with `/quit`, or Ctrl-c on an empty line.

### Pitfalls with `expect`

These once made a broken smoke test report success, so make every step fail
loudly, with `timeout` and `eof` branches:

- Write `expect { ... }` blocks over several lines. On one line, the whole braced
  text is a single literal pattern: nothing matches, it waits out the timeout, and
  it carries on as if all were fine.
- Set `set stty_init "rows 30 columns 100"` before `spawn`, or the terminal is 0x0
  and alike draws nothing.
- Tcl reads `\x07f` as hex 7f. Write Ctrl-g followed by a hex letter as `\007f`.
- Match single words. ratatui writes only the cells that changed, so words
  separated by spaces aren't contiguous in the raw output.
- With `log_user 0`, `log_file` records nothing unless given `-a`.
- An exact, tiny environment (no `USER` or `TMPDIR`) can make zsh misbehave. Pass
  the real variables when checking real agents.

### Reading results

A pipeline's exit status is its last command's, so a job ending in `| tail`
reports 0 even when the checks failed. Read each step's exit status from its log.

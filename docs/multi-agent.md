# Multi-agent workspaces

Several agents can work in one project at the same time without touching the
user's working tree, or each other's work. In a Git repository each agent session
gets a linked worktree of its own on a new branch. The user reviews what an agent
changed and decides what happens to it; nothing is merged automatically.

Built in Phase 5, on the agent runtime (docs/agent-runtime.md). Decisions:
ADR 0013 (worktree isolation), ADR 0012 (runtime and approval), ADR 0010 (trust).

## Session model

An **agent session** is where an agent works and the agent running there. It
outlives the agent's process: stopping or restarting the agent keeps the session
and its worktree.

| Field | Meaning |
| --- | --- |
| `id` | `AgentSessionId`, native, for the app's lifetime |
| `agent` | The agent definition's id (`claude-code`) |
| `workspace` | The workspace root the session belongs to, and was approved for |
| `cwd` | Where the agent runs: its worktree (the same subfolder as the workspace, if the workspace is a subfolder of the repository), or the workspace itself |
| `worktree` | Branch, base commit and path; `None` when not isolated |
| `model` | Provider and model chosen at launch; `None` for the agent's own configuration (Phase 6, docs/models.md) |
| `configuration` | Where its model configuration comes from, with variable names only |
| `mcp` | The MCP servers attached when it was created, and what each is doing (Phase 7, docs/mcp.md); never grows |
| `skills` | The skills attached when it was created: id, name, version, and whether each is still exactly that (Phase 8, docs/catalog.md). A removed or changed skill stops the session running; start a new one. |
| `startedAt` | When the session was created |
| `state` | `notRunning`, `running`, `exited` (with exit code or signal), `failed` (with the reason) |
| `terminal` | The PTY session while the agent runs |

Native: `crates/agents/src/runtime.rs` (`AgentRuntime`: `create`, `run`, `stop`,
`forget`, `adopt`), `crates/agents/src/isolation.rs` (worktrees),
`crates/git` (the user's `git`). IPC: `src-tauri/src/agents.rs`.

| Command | Does |
| --- | --- |
| `agent_create_session(agent, model, mcp, skills)` | Checks trust and approval (for the provider, if a model is chosen, and each MCP server it gets), then makes a worktree (or claims the folder) and a session that keeps the model, its MCP servers and its skills (by id, version and fingerprint). Runs nothing. |
| `agent_run(session, size, events)` | Checks trust and approval again, then runs the agent on a new PTY in the session's directory. Restart is the same call. |
| `agent_sessions()` | The open workspace's sessions, including worktrees from earlier runs |
| `agent_stop(session)` | Hangs up the agent; the session and worktree stay |
| `agent_changes(session)` | Files changed, commits, and the diff since the session's base |
| `agent_read_file(session, path)` | A file in the agent's worktree, read-only |
| `agent_remove(session, discard)` | Removes a stopped session and its worktree (below) |

The webview names sessions and agents by id only. It never supplies a path, a
branch name or a revision.

## Worktree model

```
user's project (primary workspace)            app-controlled worktree root
~/code/project/                               ~/.alike/worktrees/
  .git/                                         project-3b93f05788ee/
    worktrees/                                    claude-code-20260929-061527-35d38f/    ← a worktree
      claude-code-20260929-061527-35d38f/  ←─┐    claude-code-20260929-061527-35d38f.json
      opencode-20260929-061530-a1b2c3/        │    opencode-20260929-061530-a1b2c3/
  src/ …                                       └── Git's bookkeeping for each worktree
```

- **Where:** `~/.alike/worktrees/<repository folder>-<hash>/<agent>-<token>`.
  The hash (FNV-1a of the repository's Git directory) tells apart repositories
  with the same folder name. Git's own records for each worktree stay in the
  repository's `.git/worktrees/`, as for any worktree. The path has no spaces
  (tools break on them) and is not inside `.git` (some agents, such as Codex, make
  `.git` read-only in their sandbox, and the primary workspace's watcher would
  see every change).
- **Branch:** `agent/<agent>/<token>`, token `YYYYMMDD-HHMMSS-xxxxxx` (UTC and a
  random suffix), made natively and checked (`check_branch`). A collision with an
  existing branch or directory picks another token.
- **Base:** the commit checked out in the user's working tree when the session is
  created. The user's uncommitted changes are not in the agent's worktree; the
  Agents view says so.
- **Metadata:** `<name>.json` next to each worktree: agent, token, base commit,
  creation time, the session's provider and model ids if one was chosen, its
  MCP server ids, and its skills by id, version and fingerprint (never a key, a
  server's configuration or a skill's text). It is how sessions are found again
  after the app restarts. Only entries whose name, agent id, token, commit and
  skill fingerprints are exactly what the app makes, and that Git lists as
  worktrees of this repository, are used.
- **What changes in the repository:** a branch per session and Git's worktree
  records. The user's working tree, index and checked-out branch are never
  touched.

## Git requirements

- The user's `git` (found on their login `PATH`, or `/usr/bin/git`).
- The workspace must be inside a Git repository with at least one commit. A
  repository without commits is refused with a message: commit first.
- The app's own Git commands run with hooks and the filesystem monitor disabled,
  no inherited `GIT_*` variables, no prompts, and a timeout. Agents themselves use
  Git as they normally would inside their worktree.

## Non-Git workspaces

No fake isolation, and Git is never initialized unless the user asks for it:

- The Agents view says the folder is not a Git repository and that agents are not
  isolated there.
- One agent at a time runs directly in the folder, as in Phase 4. Creating or
  running a second while one runs is refused (`SharedBusy`), with that reason.
- Such a session has no changes view (there is no separate workspace to compare);
  its effects are in the user's folder.
- In `alike`, `g` in the Agents panel sets Git up in the folder, after a question:
  `git init` and one commit of every file not ignored, with no remote (ADR 0030).
  Launching an agent with `w` there asks for it, since workers need worktrees, and
  so does launching a second agent while one runs in the folder. It
  is refused around the home folder, for a folder that holds repositories, and
  over 20,000 files or 500 MB. One that fails leaves the folder as it was.

## Lifecycle

```
Launch ─▶ trust? ─▶ approval? ─▶ Git repo with a commit? ─yes─▶ new worktree + branch ─┐
                                        │no                                            ▼
                                        └─▶ the folder itself (if no agent runs there) ─▶ session (notRunning)
session ─▶ agent_run ─▶ running ─exit─▶ exited / failed ─Enter or Restart─▶ running …
running ─Stop / close terminal (asks) ─▶ exited      (the worktree stays)
not running ─Remove (asks)─▶ worktree removed; branch deleted if it has no commits
```

| Event | Agent process | Session and worktree |
| --- | --- | --- |
| Agent exits or crashes | Gone; exit reported | Stay; restartable |
| Stop, or its terminal closes (asks first) | SIGHUP, SIGKILL after 2 s | Stay |
| Another folder opens (asks first) | Stopped | Forgotten by the app for now; found again when the folder reopens |
| Folder loses trust | Stopped | Stay; running needs trust again |
| App quits (asks first) or crashes | Stopped (hangup; the kernel on a crash) | Stay on disk; found again next time |
| Remove | Must be stopped | Worktree deleted; see below |

**Removing** a session's worktree is always the user's explicit action, after a
dialog that says what goes:

- uncommitted changes are discarded only if the user confirms (`discard`);
  otherwise removal is refused. So are Git submodules checked out in it: their
  repositories are in the worktree's Git directory, and commits made inside them
  go with it;
- if the agent committed anything, its branch is kept with those commits and the
  dialog names it; only a branch with no commits beyond the base is deleted.

What counts is what is on the branch, whether or not the worktree's folder is
still there or its HEAD is on that branch. Commits made on a detached HEAD, which
no branch has, are given one (`<branch>-detached`); a branch the agent made itself
stays as it is.

Nothing the agent committed is ever deleted by the app.

**One agent per worktree, whichever process runs it.** The app and `alike` find
each other's worktrees, so a running agent's worktree is locked
(`<worktree>.lock`, `flock`). The other one refuses to run an agent in it, or to
remove it, until the agent ends.

## Review model

For a session with a worktree, **Changes** shows, read-only:

- the branch and the number of commits the agent made;
- every changed file (added, modified, deleted, renamed, untracked), clickable;
- a unified diff of everything since the base, committed or not, new files
  included (`git diff <base>` plus new files), capped at 8 MB.

Files and the diff open as read-only editor tabs, marked as the agent's
(`/agent/<session>/…` keys, which no workspace path can have). They are read from
the worktree through a `cap-std` handle on it, with the same path checks as
workspace files. The primary workspace, its explorer and its editor tabs are
never switched to a worktree.

## Handing context between sessions

When the user moves work from one agent to another (Claude Code did the
parser; Codex should write its tests), the new agent should not have to look
through every file to learn what happened. The context composer hands it over:

- **Open it** with `/get [agent]` or `/give [agent]` on the Welcome screen, with
  **Get context…** or **Give context…** on a session card, or from the command
  palette. `get` is for a session to receive: the other sessions give. `give` is
  for a session to give: to a running session by default. Without an agent
  named, the focused agent's session is meant.
- **Choose** the sessions it comes from, the one that receives it, and what of
  each: **What changed** (the branch, the files with lines added and removed,
  the number of commits, from Git, as `agent_changes` reports them), **The
  diff** (cut at 40 KB, and said so), **Recent terminal output** (the last 150
  lines its terminal shows, as text), and a note.
- **Read it** first: the composer shows the exact text, which the user can edit
  (choosing again composes it anew), its size, and that all of it goes to the
  receiving agent and its model provider.
- **Send** puts it into the receiving agent's input as a bracketed paste, and
  focuses it. Nothing is submitted until the user presses Enter there. A stopped
  agent is started first if the user agrees, through its approval as always;
  the text waits until it takes a bracketed paste and has drawn its prompt.

What it never does: read an agent's own transcripts or files (`~/.claude`,
`~/.codex`), send anything by itself, or paste into a program that has not
turned on bracketed paste (a shell would run each line). The text has every
escape character removed, so nothing in it can end the paste early, and no
trailing newline. Pure functions in `src/agents/context.ts` compose and clean
it; the terminal's text is read through `TerminalReader`
(`src/terminal/terminals.ts`), so only `src/terminal/` touches the emulator.

**In `alike`** (ADR 0027) the text is the same, word for word
(`crates/tui/src/context.rs`, tested against the app's output). It is composed
in boxes: `x` on a session in the Agents panel gives it context from the
space's other sessions (all ticked), `X` gives its context to a running session
chosen next, and `/get [agent]` and `/give [agent]` on the Welcome do the same
for that agent's session in the open space (by name, id or part of the branch;
without one, the focused agent's, or the only session). Then the parts, then a
note; a last question shows the receiver, the size and the text's first lines,
and `y` pastes it and shows the receiver. Two differences from the app: the
text is not edited before it is sent (it can be, in the agent's input, before
Enter), and a receiver that is not running is not started for it.

## Workers: an agent starts agents (ADR 0026)

In `alike`, an agent launched with `w` in the Agents panel can start other
agents, its workers, each in a pane beside it that the user watches. It does
so through `alike`'s own MCP server (docs/mcp.md). Built in roadmap step T7.

- **A worker is an ordinary session**, made exactly as Enter on its agent's row
  would make it: that row's model, MCP servers and skills, in a worktree of its
  own on a new branch from the commit the user has checked out. It is listed in
  the Agents panel under its orchestrator, by number (ADR 0028), reviewed with
  `c` and removed only by the user. It never
  gets `alike`'s own server, so workers do not start workers.
- **Only what is allowed already:** a trusted Git repository, an agent that is
  installed and allowed in the folder with its launch choices, and its MCP
  servers allowed too. Anything else is refused with the reason, and no
  question box opens: one that opened while the user typed elsewhere could be
  answered by accident.
- **Its task is its first prompt**, one argument before every other the app
  adds: `claude "<task>"`, `codex "<task>"`. It holds a space and does not
  begin with `-`, so it is never read as one of the agent's commands or
  options, and it has no control characters but newlines and tabs (at most
  16 KiB). OpenCode documents no way to give its full-screen interface a first
  prompt, and a bare argument is a project folder to it, so it is refused as
  a worker.
- **Where it goes:** the first worker splits the orchestrator's pane side by
  side, and each next one goes below the last worker still there, so they
  share one column. When that would leave a pane under 20 columns or 5 rows,
  it goes to a new tab behind the others, and the next below it there. With
  `w` pressed twice, the first goes to that tab at once and the orchestrator
  keeps its whole width (ADR 0028). The keys stay where they are.
- **Limits:** 6 workers running at a time per orchestrator, 20 started while
  `alike` runs.
- **Watching them:** `list_agents` and `wait_for_agents` give each worker's
  state. A running worker is `working` while its screen changes and `waiting`
  once it has been still for 10 s: it finished, or it is asking the user
  something (agents keep redrawing while they work). This is a guess from the
  screen; `read_agent` gives the last lines of its screen and scrollback to
  tell. `wait_for_agents` returns when one of the workers stops working, or
  after at most 50 s, under the time agents wait for a tool.
- **Reviewing and stopping them:** `agent_changes` gives a worker's branch,
  commits, files and diff (cut at 40 KB, without escape characters), as `c`
  shows them; `stop_agent` stops it as `s` does. The orchestrator reaches only
  its own workers, never another pane, cannot type into a worker, and cannot
  remove one: that is the user's. To use a worker's work, it merges or
  cherry-picks the worker's branch with Git in its own worktree.

## Security boundaries

| Rule | How |
| --- | --- |
| Trust and approval before anything | `agent_create_session` checks both before touching Git; `agent_run` checks both again on every run |
| A session runs only in its own workspace | `agent_run` refuses a session that belongs to another workspace, or a launch for another agent (`Mismatch`) |
| No paths from the webview | Commands take ids; worktree paths, branch names and revisions are made natively and validated (`check_branch`, `check_commit`) |
| Worktrees stay in the controlled root | Names from the agent id and a generated token; the directory must not be a symlink; the created path is checked to be exactly the intended one |
| Metadata cannot redirect anything | Only well-formed entries that Git confirms as worktrees of this repository are used; paths are derived from the name, never read from the file |
| The primary working tree is untouched | Worktree creation and review only read it; tests assert it stays clean on the same commit |
| No repository code runs from the app's Git calls | Hooks and fsmonitor disabled; `GIT_*` stripped |
| Agent file reads stay in the worktree | `cap-std` handle on the worktree root |

**Honest limit:** isolation is by working directory. An agent runs as the user and
can still `cd` elsewhere or write to the primary checkout if it decides to; the
worktree prevents *accidental* interference through normal work, not a hostile
agent. The agents' own permission systems remain the control inside them, and OS
sandboxing is future work (roadmap Phase 12).

## Future merge workflow

Phase 5 stops at review. The information for the next step is already there: the
branch, its base, its commits and the diff.

```
Agent ─▶ worktree ─▶ changes ─▶ review (today) ─▶ user decision ─▶ merge / cherry-pick / discard (future)
```

A future phase adds the decision step, always an explicit user action: merge or
rebase the agent's branch into the user's branch, pick commits, or discard. The
app never applies an agent's changes to the user's branch on its own.

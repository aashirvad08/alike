# 0026. An agent starts agents in panes

**Status:** Accepted (2026-12-02). Amends [0017](0017-platform-managed-mcp.md)
for `x8ai`: it answers one MCP server itself. Amended by
[0028](0028-workers-in-a-tab-of-their-own.md): workers can go in a tab of their
own, and are listed under their agent.

## Context

The user wants to give one agent a large task and have it hand parts of it to
other agents, then watch those agents work, each in a pane of its own, as if
the user had split the screen with Ctrl-g `|` and `-` and started each one.

What exists already:

- Claude Code can start subagents of its own (its Agent tool), but they run
  inside the one `claude` process. They have no terminal, so there is nothing
  for `x8ai` to show in a pane. Only Claude Code's transcripts record them, and
  `x8ai` never reads an agent's own files (docs/multi-agent.md).
- Claude Code's experimental agent teams can put each teammate in a pane of
  its own, but only in tmux or iTerm2, outside `x8ai`, and only for Claude.
- `x8ai` has split panes and tabs (ADR 0021), agent sessions each in a
  worktree of its own (ADR 0022), and a way to give a session's agent tools: its
  MCP servers, reached through the bridge on a private socket that only that
  agent may connect to (ADR 0017, ADR 0023).

The questions:

1. How does an agent ask `x8ai` to start another one?
2. Which agents may be started, and who agrees to it?
3. Where do they appear?
4. What can the agent that started them see and do to them?
5. How does it know when one has finished?

## Decision

**`x8ai` gives the orchestrating agent tools, as a built-in MCP server.** A
session can be launched with one more MCP server, `x8ai`, which is not in the
registry and runs no program. Its socket is made with the session's other
sockets, in the same run, and the same checks apply: only the session's agent,
or a process it started, may connect, one connection at a time, and it ends
with the agent. When the agent connects, the background `x8ai` answers on that
socket itself. A tool call becomes a message to the app's loop, which has the
panes and sessions, and the answer goes back on the socket. The socket tells
`x8ai` which session is asking, so no tool takes a session, a path or a pane
from the agent.

It speaks MCP's JSON-RPC over stdio, one message per line: `initialize`
(answering the version the agent asks for when `x8ai` knows it, otherwise its
own latest, with short instructions on what the tools are for), `ping`,
`tools/list` and `tools/call`. Notifications are read and ignored; any other
method is answered "method not found". A line longer than 1 MiB closes the
connection. It is written by hand on `serde_json`, a few hundred lines: the MCP
SDK for Rust would bring an async runtime `x8ai` does not use.

**The tools.** Workers are numbered from 1 for each orchestrator, as their panes
are titled.

| Tool | Does |
| --- | --- |
| `list_agents` | The agents it may start here, and its workers with their state (below), branch and pane |
| `spawn_agent(agent, task, label?)` | Starts a worker (below) and returns its number |
| `wait_for_agents(workers?, seconds?)` | Returns when one of them has exited or is waiting, or after `seconds` (at most 50) |
| `read_agent(worker, lines?)` | The last lines of that worker's screen and scrollback as text (at most 200) |
| `agent_changes(worker)` | Its branch, commits, changed files and diff (cut at 40 KB, and said so), as `c` in the Agents panel shows them |
| `stop_agent(worker)` | Stops it as `s` does; its worktree stays |

`wait_for_agents` stops at 50 s because agents give up on a tool call after a
while (Codex's default is 60 s); the orchestrator calls it again.

**It is turned on per launch, and approved.** `w` on an agent's row in the
Agents panel turns "starts workers" on for its next launch, shown with the
other choices (`→ claude-opus · 1 MCP · workers`). The approval question lists
it as it lists each MCP server: "x8ai (built in): may start agents allowed in
this folder, up to 6 at a time, in panes of its tab, and read their screens and
changes". Only `y` agrees. The session records it, and running the session
again gives it the tools again, checked again. An agent can orchestrate only if
its adapter gives it MCP servers for one session: Claude Code and OpenCode, not
Codex (its adapter knows no documented way). Any of the three can be a worker.

**A worker is an ordinary agent session, started only as the user could.**
`spawn_agent` starts exactly what Enter on that agent's row would: its next
launch's model, MCP servers and skills, in a worktree of its own on a new
branch, based on the commit checked out in the user's working tree. It starts
only when:

- the folder is trusted and is a Git repository (workers need worktrees; in a
  folder without Git the one agent already there is the only one);
- that agent is installed and its launch is already allowed in this folder,
  authorized again just before it runs, as every run is;
- the orchestrator has fewer than 6 workers running, and has started fewer
  than 20 since `x8ai` started.

Otherwise the tool answers with an error that says why and what the user can
do ("codex isn't allowed in this folder: allow it in the Agents panel,
Ctrl-g a"). No question box appears: a box that opens while the user types in
another pane could be answered by a `y` in the middle of a word. The user
allows agents in the Agents panel, where the exact program is shown.

A worker never gets the `x8ai` server itself, even if its row has `w` on:
workers do not start workers.

**Its task is its first prompt, given as an argument.** Each adapter learns
how its agent takes a first prompt in interactive mode: `claude "<task>"`,
`codex "<task>"`, OpenCode's `--prompt` (to be checked against its `--help`
when this is built). The task is one argument, never typed into the terminal.
It is at most 16 KiB, without control characters other than newlines and tabs.
It must contain a space and must not begin with `-`, so it can never be read as
one of the agent's subcommands (`claude update`, `codex login`) or options. The
label (at most 40 characters) is only for the pane's title.

**Workers appear beside the orchestrator.** The first worker splits the
orchestrator's pane side by side (`|`); each next one splits the last worker
below it (`-`), so the workers share one column evenly, as splits along one
axis already do. When no split fits (a pane is never made narrower than 20
columns or shorter than 5 rows, ADR 0021), the rest go to
a new tab in the same space, titled "workers", stacked the same way. A worker's
pane is titled `<n> · <agent> · <label>`. Focus stays wherever the user is: a
worker's pane never takes the keyboard. The user can click into it, type in it,
stop it, or close it (which asks, as for any agent).

**The orchestrator sees only its own workers.** `read_agent`,
`agent_changes`, `wait_for_agents` and `stop_agent` take a worker's number, and
reach no other pane: a shell's screen could show anything. There is no tool to
remove a worker's worktree; removing is always the user's.

**Nothing is typed into a worker by the orchestrator, for now.** A tool that
sends text to a worker could answer the worker's own permission question
("Allow this command? 1. Yes"), and the worker's permissions are the user's
control inside it. A worker gets its task when it starts; to give it more, the
user types, or the orchestrator starts another. Sending would need a decision
of its own.

**"Finished" is read from the screen being still.** An interactive agent stays
open after it is done. While it works, Claude Code and Codex keep redrawing (a
spinner, a timer); when they wait for someone, nothing changes. So a worker is:

| State | When |
| --- | --- |
| `working` | Its terminal printed something in the last 10 s |
| `waiting` | Its agent runs, and nothing was printed for 10 s: it finished, or it is asking the user something |
| `exited` | Its agent ended, with the exit code or signal |

The orchestrator reads the screen to tell which kind of waiting it is, and asks
the user when a worker needs them.

**Merging is the orchestrator's work, in its own worktree.** A worker's branch
is in the same repository, so the orchestrator can merge or cherry-pick it with
Git in its own worktree. `x8ai` never merges, and the user's branch is not
touched (docs/multi-agent.md).

**When the orchestrator ends**, its tools end with it. Its workers keep
running: they are the user's sessions, in the Agents panel like any other, and
stopping them would lose work in progress.

**Only `x8ai`.** The desktop app does not offer the tools. A session recorded
with "starts workers" runs there without them, as it does in an `x8ai` from
before this decision, which ignores the record.

## Consequences

- ADR 0017's "the app does not speak MCP" no longer holds for `x8ai`: it
  answers one server itself. It starts no program for it and contacts nothing,
  and its JSON-RPC is `x8ai`'s to keep up with MCP's revisions.
- An agent with the tools can start up to 6 agents at a time, each using the
  user's provider account; the approval says so before anything runs.
- Workers are ordinary sessions: listed in the Agents panel, reviewed with
  `c`, removed only by the user, found again after `x8ai` restarts. Which
  orchestrator started them is known only while `x8ai` runs.
- `waiting` is a guess from the screen. An agent that is silent while it works,
  or one that keeps redrawing while it waits, is misread; the orchestrator can
  read the screen to check.
- A worker's task is in its process's arguments, as a session's skills already
  are (ADR 0023), so `ps` shows it.

## Alternatives considered

- **Showing Claude Code's own subagents.** They have no terminal, and `x8ai`
  would have to read Claude Code's transcripts, which it never does.
- **Claude Code's agent teams in panes, by offering a `tmux` of our own.**
  Claude Code drives tmux through commands that are not a documented interface
  and change with its releases; only Claude would work.
- **A separate program, `x8ai --orchestrator`, as an ordinary registry
  server** that talks to the background `x8ai`'s main socket. That socket would
  need a second kind of connection and its own way of telling which agent is
  asking. The session's own socket already knows.
- **Workers in non-interactive mode** (`claude -p`). Each would exit when done,
  so "finished" would be exact, but its pane would show only the final answer,
  and the user could not step in.
- **Asking the user when an agent that isn't allowed is requested.** A box
  that opens while the user types elsewhere can be answered by accident.
- **A tool to type into workers.** It could answer a worker's permission
  questions; left for a decision of its own.
- **The MCP SDK for Rust.** It brings an async runtime; the four methods
  `x8ai` needs are a small amount of code.

## How it is built

One step at a time, each pushed and approved before the next (roadmap, step
T7):

1. This record.
2. The built-in server with `list_agents` only: the socket, the JSON-RPC, the
   `w` choice and the approval, tested through the bridge with the stand-in
   agent.
3. `spawn_agent`: the first prompt in each adapter, the panes, and the rules
   above.
4. `wait_for_agents`, `read_agent`, `agent_changes` and `stop_agent`.

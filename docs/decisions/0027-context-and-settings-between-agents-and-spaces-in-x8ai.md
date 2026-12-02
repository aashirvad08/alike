# 0027. Context between agents, and settings between spaces, in `x8ai`

**Status:** Accepted (2026-12-02)

## Context

Two things the user does often, and `x8ai` cannot do yet:

1. **Hand one agent's work to another.** Claude Code wrote the parser; Codex
   should write its tests. The desktop app has a context composer for this
   (docs/multi-agent.md, "Handing context between sessions"): `/get` and
   `/give`, which put what one session did into another agent's input. In
   `x8ai`, `/get` and `/give` only say "use the app".
2. **Set up a new space like an old one.** `/share <space>` gives another space
   this one's add-ons (ADR 0019), and nothing else. The agents' launch choices
   (`m`, `u`, `l`, `w`), and the MCP servers and skills that belong to one
   folder, have to be set up again by hand.

The questions:

1. What does the context say, and where does it go?
2. How is it composed at a keyboard, without the app's dialog?
3. What else can be given to another space, and what never?
4. Copied, or shared?

## Decision

**The same context as the app's.** `x8ai` composes exactly the text the app
does (`src/agents/context.ts`, ported to Rust in `crates/tui/src/context.rs`),
from the same parts, with the same limits:

- **What changed** (on by default): the branch, the files with lines added and
  removed, the commits, as Git reports them.
- **The diff,** at most 40,000 characters a session.
- **Recent terminal output** (on by default): the last 150 lines its pane
  shows, scrollback included, as text.
- **A note** from the user.

All of it at most 120,000 characters. It never reads an agent's own files or
transcripts (`~/.claude`, `~/.codex`): only Git and what a pane shows. Since it
is only text, it goes between any agents: Claude Code to Claude Code, Claude
Code to Codex, OpenCode to either.

**It is pasted, never submitted.** It goes into the receiving agent's input as
a bracketed paste, with every escape character removed (so nothing in it can
end the paste early) and no trailing newline, as the app does. Nothing runs
until the user presses Enter there, so the user can still edit it there. Only a
program that has turned bracketed paste on gets it: a shell would run each line.
The receiver must be running; `x8ai` says to start it first (Enter on its row),
where the app offers to start it.

**Composed in boxes, from the Agents panel or the Welcome.**

- `x` on a session in the Agents panel: context **for** that session. A list of
  the space's other sessions to take it from (space ticks), then the parts,
  then the note.
- `/get [agent]` on the Welcome: the same, for the named agent's session in the
  open space. `/give [agent]`: context **from** it, then a list of the running
  sessions to give it to. A name that matches several sessions asks which.
- Last, a question shows the receiver, the size, and the text's first lines;
  `y` pastes it, and shows the receiver's pane. Nothing is sent before that `y`.

**`/share` gives more, and asks what.** `/share <space>` and `s` in Add-ons
first list what this space has to give, all ticked; space unticks:

- **Add-ons,** as before.
- **Launch choices:** each agent's model, session MCP servers, session skills
  and `w`, replacing the other space's. They are kept while `x8ai` runs, as
  launch choices are (ADR 0023).
- **This folder's MCP servers:** each copied as a new server of the other
  folder, with the same command, arguments or URL, and variables. The secrets
  saved for it are copied to the copy's Keychain items; their values are never
  shown.
- **This folder's skills:** each copied as a new skill of the other folder.

A question then lists exactly what goes: each server with its transport and
its command or URL, and the names of the secrets copied. Only `y` agrees.
MCP servers and skills need a space with a folder on both sides.

**Copies, not links.** A copied server or skill is the other folder's own, with
an id of its own (`github` becomes `github-2`); changing or removing one leaves
the other as it is. A link (one server for several folders) would change the
registry's format, which the app and older versions of `x8ai` read.

**Never given to another space:** trust, agent and MCP approvals, sessions and
worktrees. A copied server is not approved in the other folder: its first
launch there asks, as any server's does (ADR 0017). Trusting one folder never
trusts another.

## Consequences

- Context moves between agents in `x8ai` as in the app, in the same words, so
  an agent reads it the same way whichever program sent it.
- Unlike the app, the text is not edited before it is sent, and the receiver
  is not started for it. The paste is not submitted, so it can be edited in the
  agent's input.
- A new space is set up from an old one in one step, except for what must be
  allowed in each folder.
- Copying a server's secrets reads them from the Keychain, which may ask
  whether `x8ai` may, as running the server does.
- Copies drift apart once either is changed; that is what a copy is.

## Alternatives considered

- **Reading an agent's transcript** for richer context: `x8ai` never reads an
  agent's own files (docs/multi-agent.md).
- **Editing the text in `$EDITOR` before sending:** a second tab and a hand-off
  back to the composer, for what the agent's own input already allows.
- **Starting a stopped receiver and pasting once it is ready,** as the app
  does: waiting for its prompt needs the app's readiness checks; left for later.
- **Making a folder's servers and skills global** instead of copying them: it
  would change what every other folder gets.
- **Copying approvals:** each folder is allowed on its own (ADR 0010, 0013).

## How it is built

One step at a time, each a pull request (roadmap, step T8):

1. This record.
2. The context composer: `x`, `/get`, `/give`, and the paste.
3. `/share` with launch choices, folder MCP servers and folder skills.

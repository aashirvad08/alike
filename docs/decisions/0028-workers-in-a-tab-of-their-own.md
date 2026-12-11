# 0028. Workers in a tab of their own, listed under their agent

**Status:** Accepted (2026-12-02). Amends [0026](0026-an-agent-starts-agents-in-panes.md):
where workers appear.

## Context

ADR 0026 puts an orchestrator's workers beside it: the first splits its pane
side by side, the rest go below the last, and once no pane fits they go to a
tab behind the others. Using it showed two problems:

- With two or more workers the orchestrator's pane is half the width or less,
  and the user mostly reads the orchestrator. They wanted the workers out of
  the way, seen by name only, and opened when needed.
- The Agents panel listed every session alike (`Claude Code  running ·
  10:09 UTC`), so nothing said which was the orchestrator and which were its
  workers, or which worker was which.

## Decision

**The Agents panel lists each orchestrator's workers under it.** In the order
it started them, indented, by number and label as their panes are titled, with
their state: `1 · Claude Code · parser  running`. The orchestrator's row says
how many are listed under it (`2 workers`). Enter on a worker shows its pane,
in whichever tab it is. A worker whose orchestrator was removed keeps its place
and its number. Which orchestrator started a worker is known only while `x8ai`
runs (ADR 0026), so after a restart the sessions are listed as before.

**`w` goes round three choices.** On an agent's row, `w` once lets its next
session start agents beside it, as in ADR 0026 (`→ workers`); `w` again puts
them in a tab of their own (`→ workers in a tab`); `w` a third time turns
workers off. The approval is the same for both: what the agent may do does not
change, only where its workers appear.

**In a tab of their own, workers stack as they do once no room is left.** The
first worker opens a tab behind the open one; the next go below the last
worker still there, and when no pane fits in that tab, in a tab behind it. The
orchestrator keeps its tab's whole width. The keys stay where they are. The
tab is named by its focused pane, as every tab is.

**The choice belongs to the orchestrator's session while `x8ai` runs.** It is
kept with its crew, so the session run again places its workers the same way.
It is a launch choice like the others, so `/share` gives it (ADR 0027).

## Consequences

- An orchestrator's workers can be watched in full, beside it, or kept out of
  the way and opened one at a time from the Agents panel.
- A tab of workers is one tab, not one per worker, so up to six workers add one
  tab to the tab bar while they fit.
- The choice is not saved: after `x8ai` restarts, a session run again places
  its workers beside it.

## Alternatives considered

- **A strip of names to the right of the orchestrator.** Panes hold terminals;
  a list among them would be a new kind of pane, and it would repeat the Agents
  panel.
- **Panes folded to their title row.** A pane is never shorter than 5 rows
  (ADR 0021); folding would need a state of its own for every pane.
- **One tab per worker.** Six workers would add six tabs and crowd the tab bar.
- **A setting for every agent and folder.** Launch choices are per agent and
  folder already, chosen with a key in the Agents panel; one more key there
  keeps it where the user chooses the rest.

## How it is built

1. Tests for ADR 0026's limits and the tab its workers go to once no room is
   left, which had none.
2. The Agents panel lists workers under their orchestrator.
3. `w` again: workers in a tab of their own; this record.

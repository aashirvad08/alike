# 0030. Git is set up in a plain folder when the user asks

**Status:** Accepted (2026-12-16). Amends
[0013](0013-agent-worktree-isolation.md): Git is never initialized for the
user, except by their own answer to a question in `alike`.

## Context

Every agent session in a Git repository gets a worktree, and workers (ADR 0026)
exist only there. In a plain folder one agent works directly in the files, and
an agent launched with `w` could start nothing: it was told "each worker needs a
Git worktree of its own, and this folder is not a Git repository".

People who tried workers on a plain folder read that as "you need GitHub". Some
keep confidential files there and want nothing uploaded, so they stopped. Git
itself needs no account and no network; they only had to run three commands they
did not know.

ADR 0013 leaves Git to the user because making a repository changes their
folder. That still holds for doing it silently.

## Decision

**The Agents panel offers it, and only the user's `y` does it.** In a plain
folder the panel says `no Git here: g sets it up`. `g` asks first, in `alike`'s
own box, as for trust: what Git is for here, that all of it stays on this Mac
with no GitHub and no account, that a hidden `.git` is added with a first
version of every file but those a `.gitignore` lists, and that this version goes
along if the folder is put on GitHub one day. Launching an agent with `w` there
asks the same before the approval, since it could start no worker. So does
launching a second agent while one works in the folder itself, where only one at
a time can: the first goes on as it is, and the second gets a copy. Nothing else
asks it: an agent that calls a worker tool is told what the user can press.

`g` goes to the top of the list everywhere else in the panel, and Home does in
both.

**What it does is `git init`, `git add .` and one commit.** In `alike-git`
(`Git::set_up`), through the user's `git` like everything else, with hooks off.
No remote is added and nothing is fetched or pushed. The commit has the user's
name if Git knows one, else `alike <alike@localhost>`, and is never signed,
which could wait for a passphrase. An empty folder (`/new`) gets an empty
commit: worktrees need one to start from.

**The new `.git` is for the user alone (0700).** Git writes its copies readable
by everyone, which would open a private file to other accounts on the Mac.

**It changes nothing when it fails.** `.git` is made by `alike` first, so one
that is there already is never touched, and the new one is removed if a later
step fails.

**Some folders are refused, with the reason:**

- one the home folder is in, the home folder included;
- one that holds repositories of its own: Git would keep only a reference to
  each, and agents' copies would have empty folders in their place;
- over 20,000 files or 500 MB, not counting ignored ones: every agent gets a
  copy of them all.

**It runs off the loop.** The largest folder allowed takes about 12 seconds.
Agents wait for it in that folder; everything else goes on. The launch it was
asked for goes on afterwards only if the keys are still in the panel: its next
question must not open while the user types in a pane, where a `y` could be part
of a word (ADR 0026).

## Consequences

- Workers, worktrees and reviews are there for folders that were never in Git,
  without leaving `alike`.
- The user still merges an agent's branch with Git themselves. `alike` merges
  nothing (ADR 0013).
- Git's copy of the files is in the folder's `.git`, and each agent's under
  `~/.alike/worktrees`, until removed. What an agent reads still goes to the
  provider of its model, as without Git.
- A repository without commits is still refused: what to commit first there is
  the user's choice. The message now has the commands.
- The desktop app is unchanged.

## Alternatives considered

- **Workers sharing the folder.** They would overwrite each other's files and
  the user's, which is what ADR 0013 is for.
- **Copies of the folder without Git.** Nothing would tell what an agent
  changed, or bring it back, without writing a small Git.
- **A repository kept outside the folder** (under `~/.alike`), so nothing is
  added to it. The user's own `git` would not see it there, and they need it to
  merge.
- **Setting Git up without asking.** It changes the user's folder, and makes a
  copy of files that may be private.

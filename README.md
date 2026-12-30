# alike -- agents like to work 

**Run AI coding agents side by side in your terminal, and check their work
before you keep it.**

alike is a terminal app for macOS. Open a project, start an agent such as
Claude Code, Codex or OpenCode, and let it work. Run more than one at once if
you like. In a Git repository, each agent works on its own copy of your code,
so your files change only when you merge what it did.

```sh
brew install aashirvad08/tap/alike
alike
```

**How it works**

1. **Open a project.** Run `alike` in its folder and press Enter.
2. **Start an agent.** Press Ctrl-g, then a. Pick an agent and press Enter. The
   first time, alike asks you to confirm.
3. **Let it work.** It runs in a tab of its own, alongside your shells.
4. **Check what it changed,** commit by commit and file by file, and merge what
   you want to keep.

Close the terminal and everything keeps running. Run `alike` again and it's all
there.

alike has no AI of its own. It runs the agents you already use, with the models
you choose, and doesn't favor any company.

---

## What you can do

- **Start from the Welcome screen.** Type `/cd` to open a folder as your space,
  `/new` for a new one, or `/home` for your home folder.
- **Work in real terminals.** Your own shell, in tabs and split panes, with the
  mouse: click, drag the line between panes, scroll, select to copy.
- **Browse your code and edit it.** A file list of the folder, and your own
  editor (`$EDITOR`, such as vim, Neovim or Helix) one keypress away.
- **Run coding agents safely.** Agents run only in folders you trust, and only
  after you approve the exact program and settings. In a Git repository each
  agent session works in a Git worktree of its own, on its own branch.
- **Run several agents at once** and review what each one changed, commit by
  commit and file by file, before you merge anything.
- **Let an agent start agents.** With **w**, an agent can hand parts of a task
  to other agents, each in a pane beside it that you watch.
- **Choose the model.** Save an API key once for Anthropic, OpenAI, Google or
  OpenRouter, or use local models with Ollama, and pick a model for each launch.
- **Give agents tools with MCP servers.** Add a server once and attach it to the
  sessions that need it.
- **Attach skills.** Skills are reusable instructions, such as "write a failing
  test first", that you give to a session.
- **See everything in one place.** The Catalog lists every agent, model, MCP
  server and skill, whether it's ready, and what it still needs.
- **Set up a space's terminals with add-ons**, such as Starship, fzf or
  ripgrep, without editing your `~/.zshrc`.
- **Close the terminal; nothing stops.** Your shells and agents keep running in
  the background, and `alike` brings them back, in this terminal or another.

## Supported agents and providers

| Agent | Choose its model in alike | MCP servers | Skills |
| --- | --- | --- | --- |
| [Claude Code](https://docs.anthropic.com/en/docs/claude-code) | Anthropic, OpenRouter, Ollama | ✓ | ✓ |
| [OpenCode](https://opencode.ai) | Anthropic, OpenAI, Google, OpenRouter, Ollama | ✓ | — |
| [Codex](https://github.com/openai/codex) | OpenAI | — | — |

Any agent can also use its own configuration, exactly as it does in your
terminal. You install the agents yourself; alike finds them on your `PATH`. Any
other command-line tool runs in alike's shells as usual.

---

## Install

**You need** macOS 13 or later (Apple silicon or Intel) and
[Homebrew](https://brew.sh).

```sh
brew install aashirvad08/tap/alike
alike
```

**Install an agent** if you don't have one yet, for example Claude Code,
OpenCode or Codex, following its own instructions. alike doesn't install them.

alike works in any terminal: Terminal, iTerm2, Ghostty, kitty, WezTerm, the
terminal in your editor. It paints the app's own colors, dark or light as macOS
is, so it looks the same in each; they are exact in a terminal that shows
24-bit color, as all of these do.

**Update:**

```sh
brew update     # by itself, Homebrew looks for new versions only once a day
brew upgrade alike
alike --stop    # ends the old version running in the background, with its shells and agents
alike
```

Until you stop it (or quit it with Ctrl-g q), the version already running stays,
and alike tells you a newer one is installed.

**Coming from x8ai:** alike was called x8ai up to 0.7.1. Homebrew trusts each
formula from a tap like this one by name, and alike is new to it, so update
with alike's full name this once:

```sh
brew update
brew upgrade aashirvad08/tap/alike    # replaces x8ai with alike, and trusts alike from now on
alike --stop                          # stops x8ai too
alike
```

The first time alike starts, it moves what x8ai saved to alike's places (see
[Where your data lives](#where-your-data-lives)): your spaces, trust, approvals
and settings, your keys in the Keychain, LazyVim, and agents' worktrees, telling
Git where each one went. macOS may ask for your login password to let alike
read x8ai's keys. If you use the desktop app, run `alike` in a terminal before
you open it, as it moves nothing itself.

**Uninstall:**

```sh
alike --stop
brew uninstall alike
```

To remove your data too, see [Where your data lives](#where-your-data-lives).

---

## Getting started

### 1. Open a space

`alike` starts on the **Welcome** screen: a greeting and a command line. Each
folder you work in is a *space*. Type a command:

| Command | What it does |
| --- | --- |
| `/cd <folder>` | Opens a space: a recent one by its name or path (`/cd gym`), or any folder (`/cd ~/code/app`, `/cd ../app`, relative to where you ran `alike`). Tab completes folders. |
| `/new <name>` | Makes a new, empty space in `~/Workspaces/<name>` and opens it. |
| `/home` | The workspace with no folder, with a shell in your home folder. |

Typing `/` lists every command. On an empty line, ↑↓ and Enter open one of your
recent spaces, and Esc goes back to the space that is open. Run `alike` in a
folder and the Welcome offers it: Enter on the empty line opens it. `alike
<folder>` (or `alike .`) opens a folder right away, without the Welcome.

### 2. Get around a space

A space opens with your shell in its folder. Every key goes to the program in
the focused pane, except **Ctrl-g**: press it, then a key.

- **Ctrl-g t** opens a tab, **Ctrl-g |** and **Ctrl-g -** split the pane, and
  **Ctrl-g ←→↑↓** move between panes. Panes in a row (or a column) share it
  evenly, and a split that would leave one too small is refused. **Ctrl-g =**
  arranges a tab's panes in an even grid, and **Ctrl-g x** closes one.
- **Ctrl-g f** shows the folder's files: Enter opens one in your editor, in a
  tab of its own.
- **Ctrl-g h** shows the Welcome screen while the space keeps running; `/cd`
  back finds it as you left it.
- **Ctrl-g ?** lists every key. They are all in [Keys](#keys) below.

The mouse works too: click a pane or a tab, drag the line between panes to
resize them, and scroll with the wheel. Dragging over text copies it to the
clipboard (hold Shift in a program that uses the mouse, such as vim).

### 3. Trust the folder and launch an agent

Press **Ctrl-g a** for the Agents panel. It lists Claude Code, OpenCode and
Codex (whichever you have installed) and the space's agent sessions. Choose an
agent and press **Enter**.

The first time, alike asks you to **trust the folder**: agents run only in
folders you trust. Trust a folder only if you trust its contents, since a
repository can contain files that try to steer an agent. Then it asks you to
**allow the agent** there, and shows:

- the folder and the exact program that will run,
- the model and provider it will use, if you chose one,
- the MCP servers it gets, with their exact commands,
- the skills attached to the session.

Press **y**. The agent starts in a tab of its own. You're asked again only if
something that runs changes, for example a different program or another
provider. Only you, at your keyboard, can answer these questions: a program in
a pane can't.

### 4. Review what it did

In a Git repository, each session works in its own worktree on a branch named
`agent/<agent>/<date>-…`, so your working tree and your current branch are
never changed. In the Agents panel, on a session:

- **c** shows what it changed: its branch, commits, files and the diff, in a
  pager (`q` closes it).
- **Enter** shows the agent, or runs an ended session again.
- **o** opens a shell in its worktree.
- **s** stops it.
- **d** removes the session and its worktree. It asks first, and says what is
  discarded; if the agent made commits, its branch is kept.

To bring an agent's work into your branch, use Git as usual, for example
`git merge agent/claude-code/…`.

**No Git in your folder?** Then one agent at a time works directly in your files.
To give each agent a copy of its own, press **g** in the Agents panel, then **y**:
alike sets Git up there. It also asks when you start a second agent. Git is a
program on your Mac that keeps versions of a folder. It needs no GitHub and no
account, and nothing is uploaded.

- List files agents shouldn't get a copy of in a `.gitignore` first. Agents can
  still open any file you can, so this isn't a lock.
- If you put the folder on GitHub one day, its first version goes too, with every
  file that wasn't in the `.gitignore`.
- An agent sends what it reads to the company behind its model, with or without
  Git. To keep that on your Mac too, use a [local model](#5-choose-a-model-optional).

### 5. Choose a model (optional)

By default an agent uses its own settings. To pick a model in alike instead:

1. Press **Ctrl-g m** for Models. On a provider, press **s** and paste its API
   key. It is saved in your macOS Keychain, typed as dots, and never shown
   again. **a** adds a model id the provider serves.
2. Choose a model and press **Enter**, then the agent that should use it: its
   next launch does. (Or, in the Agents panel, press **m** on the agent.)

For **local models**, install and start [Ollama](https://ollama.com) yourself,
then press **r** in Models. alike looks for Ollama only when you ask.

### 6. Add MCP servers (optional)

Press **Ctrl-g u** for MCP, then **n**:

- **stdio:** a program on your Mac, with its arguments, for example `npx` and a
  package name.
- **http:** a server at a URL.
- **Variables:** list them by name. `NAME` is a secret, which you then save in
  the Keychain with **s**; `NAME=shell` takes the value from your shell.
- **Attached to:** every session, sessions in this folder, or only when you
  choose it at launch (**l** in MCP, or **u** on an agent in the Agents panel).

A server runs only for an agent session, after you approve it. It gets the
basics every program needs (such as `PATH` and `HOME`) plus the variables you
listed, nothing else, and it stops with the agent.

### 7. Use skills and the Catalog (optional)

Press **Ctrl-g k** for the Catalog: every agent, model, MCP server and skill,
whether it's ready and what it still needs. **/** filters it. **Enter** uses
the item selected: a model, server or skill for an agent's next launch, or the
panel where you set it up.

**n** writes your own skill: a name and instructions, which are plain text and
never a secret. A skill is attached to every new session, to sessions in one
folder, or only when you choose it (**l** on an agent in the Agents panel).

The Catalog installs nothing, runs nothing and doesn't go online.

### 8. Set up a space's terminals with add-ons (optional)

Press **Ctrl-g e** for Add-ons, choose a tool and press **Enter**:

| Group | Add-ons |
| --- | --- |
| Shell | Starship (prompt), Autosuggestions, fzf, zoxide, eza, Syntax highlighting |
| Editor | Neovim, LazyVim |
| Tools | ripgrep, fd, lazygit, bat, Memray |
| Look | JetBrains Mono Nerd Font |

If it isn't on your Mac yet, alike shows the exact Homebrew command first
(`brew install starship`), and runs it in a tab you can watch once you press
**y**. It never uses `sudo`.

Shell add-ons, LazyVim and the font are on **only in the space you add them
to**. New shells there start with them; other spaces don't change, and your own
`~/.zshrc` is never edited. (If your `~/.zshrc` already turns a tool on, it
stays on everywhere; the list tells you.) Starship runs Git in the folder, so it
turns on once you trust the folder. **Enter** on an add-on that is on takes it
out of the space (so does **d**); nothing is uninstalled.

Neovim, ripgrep, fd, lazygit, bat and Memray are programs: once installed they
work in every terminal on your Mac, and the list says "on · in every terminal".
**Enter** turns one **off in the open space only**: new shells there, and the
editor **Ctrl-g f** opens, get a stand-in that says so (`nvim: Neovim is off in
test-space`). Other spaces and other terminals keep it, shells already open keep
it until you open a new one, and **Enter** turns it on again. It needs zsh, and
it is an off switch, not a lock: the program's full path still runs it.

Every space has an id, shown on the Welcome screen (`gymRL ws-k3f9qa`).
`/share <space>` on the Welcome screen, or **s** in Add-ons, gives another space
this one's add-ons. It also offers the agents' launch choices (model, MCP
servers and skills chosen at launch, **w**), and copies of the MCP servers and
skills that belong to this folder, a server's saved secrets with it. You tick
what goes, alike says exactly what before **y**, and the copies are the other
folder's own from then on. Trust and approvals never go: the other folder is
asked about as usual.

### 9. Close the terminal; nothing stops

alike keeps your spaces, shells and agents in a background process of its own.
Close the terminal window, press **Ctrl-g d**, or type `/detach`, and they keep
running: an agent goes on working. Run `alike` again, in this terminal or
another: it opens on the Welcome, and Esc goes back to everything as you left it
(`alike <folder>` opens that folder instead). One terminal shows alike at a time: opening it in a second one moves it
there.

**Ctrl-g q** (or `/quit`) quits: it ends every shell and agent, and asks first
while something is running. `alike --stop` does the same from outside. alike
also ends by itself when nothing is open, and when you log out.

### 10. Let an agent start agents (optional)

In the Agents panel, press **w** on Claude Code or OpenCode, then **Enter**. Its
session can start other agents, its workers, each in a pane beside it. Press
**w** twice instead to keep them out of the way, in a tab of their own (a third
**w** turns workers off). The approval says so, once per folder. Then ask it,
for example, "split this into three parts and give each to an agent".

- Each worker is an ordinary session, in a worktree of its own on its own
  branch, started exactly as **Enter** on its row would start it. It has to be
  allowed in the folder already (launch it once yourself); alike asks nothing
  while the agent works, and refuses what isn't allowed.
- Workers open to the right of the agent, one below the other, and your keys
  stay where they are. Once no room is left there, or from the first with
  **w** twice, the next opens in a tab of its own and the rest go below it in
  that tab. Click a worker to type in it; review its branch with **c**, as for
  any session.
- In the Agents panel the workers are listed under the agent, by number as
  their panes are titled (`1 · Claude Code · parser  running`). **Enter** on
  one shows its pane.
- Six workers run at a time at most, and an agent starts twenty while alike
  runs. Past that the agent is told no, and why.
- The agent can wait for its workers, read their screens, see what they
  changed and stop them. It can't type into them or remove them.
- Workers need Git in the folder, on your Mac only: no GitHub and no account. If
  it isn't there yet, alike offers to set it up when you launch the agent.
- Claude Code and Codex can be workers; OpenCode can't yet, as it has no
  documented way to take a first prompt.

---

## Keys

**On the Welcome screen**

| Command | What it does |
| --- | --- |
| `/cd <folder>` | Open a folder as your space (a recent one by its name). |
| `/new <name>` | A new, empty space in `~/Workspaces`. |
| `/home` | The workspace with no folder open. |
| `/share <space>` | Give another space the open one's add-ons, launch choices, and copies of its folder's MCP servers and skills. |
| `/get [agent]` | Give that agent's session context from the space's other sessions. |
| `/give [agent]` | Give another agent's session context from that one. |
| `/name <your name>` | How the Welcome greets you. |
| `/detach` | Leave alike running in the background. |
| `/quit` | Quit alike, ending its shells and agents. So does Ctrl-c on an empty line. |
| Esc | Back to the space that is open. |

**In a space, after Ctrl-g**

| Key | What it does |
| --- | --- |
| `t` | A new tab, with a shell. `n` and `p` go to the next and previous tab, `1`–`9` to that one. |
| `\|` and `-` | Split the pane: a new shell to the right, or below. The panes of a row (or a column) share it evenly; one that would be narrower than 20 columns, or shorter than 5 rows, is refused. |
| `=` | The tab's panes in an even grid: 2×2, 3×2, and so on. |
| ←→↑↓ and `o` | The pane beside, or the next one. |
| `z` | The pane alone, or back with the others. |
| `x` | Close the pane. If a program is still running in it, you're asked first. |
| `f` | The file list. ↑↓ move, ←→ close and open folders, Enter opens a file in your editor (`$VISUAL`, `$EDITOR`, or `vi`), Esc goes back. |
| `a` | Agents. |
| `m` | Models. |
| `u` | MCP servers. |
| `k` | The Catalog. |
| `e` | Add-ons. |
| `s` | Scroll back through the output (↑↓, PgUp PgDn, `g` `G`; Esc to go back). |
| `h` | The Welcome screen. The space keeps running. |
| `d` | Detach: alike keeps running in the background. |
| `q` | Quit, ending every shell and agent. If something is still running, you're asked first. |
| `?` | Every key. |
| Ctrl-g | Sends Ctrl-g to the program. |

A pane closes when its program ends well (`exit`, or quitting the editor); one
that fails stays so you can read it.

**In the panels** (each shows its keys at the bottom; ↑↓ move, Esc goes back to
the panes)

| Panel | Keys |
| --- | --- |
| Agents | On an agent: Enter launch, `m` model, `u` MCP servers, `l` skills for its next launch, `w` let it start agents beside it, again for a tab of their own, again for none (ADR 0026, 0028), `r` take its approval back. On a session: Enter show or run again, `c` changes, `x` give it context from other sessions, `X` give its context to another, `o` shell in its worktree, `s` stop, `d` remove. Anywhere: `t` trust or stop trusting the folder, `g` set Git up in a folder without it (elsewhere, the top of the list). |
| Models | `s` save a key, `a` add a model id, `d` delete, `r` look for local models, Enter use a model. |
| MCP | `n` new, Enter change, space on or off, `s` save a secret, `l` for the next launch, `d` remove. |
| Catalog | `/` filter, Enter use or open, `n` new skill, `e` change, `d` remove. |
| Add-ons | Enter on or off (installing it first if needed; a program for the whole Mac, off in this space only), `d` remove, `s` share with a space, `r` check again. |

---

## Safety and privacy

- **Nothing runs without you.** Agents and MCP servers start only in folders you
  trusted, after you approve exactly what will run. A repository can't trust or
  approve anything for itself, and a program in a pane can't answer alike's
  questions.
- **Your keys stay in the Keychain.** API keys and MCP secrets are never shown,
  and never written to files, logs or your projects. An agent gets a key only
  for the session you chose it for.
- **MCP servers get only what you list.** Apart from basics such as `PATH`, they
  receive only the variables you listed: never your provider keys or other
  secrets from your shell.
- **No surprise network traffic.** alike itself makes no network connections. It
  looks for Ollama on your own Mac only when you ask, and add-ons download only
  through Homebrew, after you agree. Agents talk to their providers themselves.
- **Only you reach the background alike.** It listens on a socket in a folder
  only your account can open, answers only your own processes, and opens no
  network port.
- **Your agent settings stay yours.** alike never edits `~/.claude`, OpenCode's
  or Codex's global configuration. It gives agents their settings per session
  only.
- **Agents run as you.** Like any program you start in a terminal, an agent can
  read your files and reach the network. alike doesn't sandbox agents, so trust
  folders and approve agents deliberately.

Closing a pane, or quitting alike, while a program or an agent is running asks
you first.

## Where your data lives

| What | Where |
| --- | --- |
| Recent and trusted folders, approvals, providers, MCP servers, skills, spaces and their add-ons (no secrets) | `~/Library/Application Support/com.alike.workspace/` |
| Each space's shell setup for its add-ons, rewritten for every new shell, and the stand-ins of programs turned off in it | `~/Library/Application Support/com.alike.workspace/spaces/<id>/zsh/` and `…/spaces/<id>/off/` |
| LazyVim, when added | `~/.config/alike-lazyvim/`, or `$XDG_CONFIG_HOME/alike-lazyvim/` if you set it (your `nvim` configuration is untouched) |
| API keys and MCP secrets | macOS Keychain, under `com.alike.workspace.providers` and `com.alike.workspace.mcp` |
| Agent worktrees | `~/.alike/worktrees/` |
| The background alike: its socket, lock, process id and log (yours alone) | `~/.alike/server/` |
| MCP sockets of running agent sessions | `~/.alike/mcp-<process id>/` |

To start over: run `alike --stop`, delete
`~/Library/Application Support/com.alike.workspace/` and `~/.alike/`, and remove
the Keychain items in Keychain Access. Deleting `~/.alike/` also deletes agents'
worktrees; merge any work you want to keep first.

## Troubleshooting

- **An agent shows "not installed".** Check that its command works in a new
  terminal window. alike gives agents the environment of the terminal it was
  started from; if you changed your `PATH`, run `alike --stop` and start `alike`
  again from a new terminal.
- **I can't choose a model for my agent.** Save a key for a provider that agent
  supports (see the table above), or add a model id in Models.
- **An agent says it can't start others without Git.** Press **g** in the Agents
  panel (Ctrl-g a). It sets Git up on your Mac: you don't need GitHub.
- **"this repository has no commits yet."** Agents start from a commit. In the
  folder, run `git add .` and `git commit -m start`.
- **An MCP server isn't ready.** Save its secrets in MCP (**s**), and check that
  its command is installed.
- **An add-on won't install.** It needs Homebrew (brew.sh).
- **macOS asks whether alike may use a key in your Keychain.** Choose Always
  Allow. It may ask again after an update.
- **"Make the window wider to show the sidebar."** Panels need a terminal at
  least 60 columns wide.
- **"alike … is installed; this is …, started before."** You updated alike while
  it was running. Quit it (Ctrl-g q) or run `alike --stop`, then run `alike`.
- **"Refusing to load formula aashirvad08/tap/alike from untrusted tap aashirvad08/tap."**
  Homebrew trusts alike once you name it in full: run
  `brew install aashirvad08/tap/alike`, or `brew upgrade aashirvad08/tap/alike`
  if it's installed already, as when coming from x8ai.
- **"x8ai, as alike was called before, is still running in the background."**
  Run `alike --stop`, which ends it with its shells and agents, then `alike`.
- **"Left where it was: … alike has its own already."** alike had that already
  when it moved what x8ai saved, so it kept its own. To use x8ai's instead, run
  `alike --stop` and put x8ai's in place of alike's.
- **"The background alike stopped unexpectedly."** What it said is in
  `~/.alike/server/log`. Please open an issue with it.
- **"This terminal is inside alike already."** You ran `alike` in one of its own
  shells. Press Ctrl-g h for its Welcome screen instead.

---

## For contributors

```sh
cargo run -p alike        # run alike from source, in this terminal
make dev                  # the same
cargo test -p alike       # its tests, including end-to-end tests on a PTY
pnpm check                # everything CI checks: types, tests, formatting, lints
```

`cargo run -p alike` starts a background alike from your build. Run
`cargo run -p alike -- --stop` before switching back to the installed one.

To release `alike`, bump the version in `crates/tui/Cargo.toml` and push a tag
`v<version>`. CI builds a universal binary (`scripts/release/build-alike.sh`),
publishes it as a GitHub release, and updates the formula in
`aashirvad08/homebrew-tap` when the `HOMEBREW_TAP_TOKEN` secret is set
(`.github/workflows/release.yml`).

```
crates/tui/  alike: the Welcome screen, spaces, panes and panels, the background
             process and the terminal that attaches to it
crates/      the Rust core: terminals, workspace files, agents, Git, Keychain,
             providers, MCP, skills, the catalog and add-ons
src-tauri/   a desktop app on the same core (Tauri), built from source with
src/         `pnpm install && pnpm tauri build`; it shares alike's data
docs/        design documents and decision records
```

To learn how it works, read [Architecture](docs/architecture.md),
[Security](docs/security.md), [Agents](docs/agent-runtime.md),
[Agent sessions and worktrees](docs/multi-agent.md), [Models](docs/models.md),
[MCP servers](docs/mcp.md), [Catalog and skills](docs/catalog.md) and the
[decision records](docs/decisions/) (alike's start at
[0020](docs/decisions/0020-terminal-version.md)).

**Ground rules**

1. Keep parts separate: rules belong in the crates, not in what draws them.
2. Prefer simple designs, and justify every new dependency.
3. Keep commits small and buildable, and never hide errors.
4. No mock implementations posing as real features.
5. Never hard-code credentials, and never tie alike to one agent, provider or
   MCP server.
6. Changes to who can start programs, or reach alike's socket, are security
   changes. Review them as such.

---

## License

alike is free and open source, under the [MIT license](LICENSE).

//! What x8ai left, moved to alike's places the first time alike starts (ADR
//! 0029). x8ai is what alike was called up to 0.7.1.
//!
//! The terminal's `alike` does it before it starts the background one, which
//! opens what moves: only while neither alike nor x8ai runs, and never while
//! `ALIKE_DATA_DIR` keeps a test or a trial apart from what is real.

use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};

use alike_git::Git;
use alike_secrets::SecretStore;

use crate::server::Paths;
use crate::welcome::tilde;

/// x8ai's bundle identifier, which named its data folder.
const DATA_FOLDER: &str = "com.x8ai.workspace";

/// x8ai's folder in the home folder: its background process, MCP sockets and
/// agents' worktrees.
const HOME_FOLDER: &str = ".x8ai";

/// LazyVim's `NVIM_APPNAME` under x8ai, which named its folders.
const LAZYVIM: &str = "x8ai-lazyvim";

/// x8ai's Keychain services, each with alike's, the label of alike's items,
/// and where a key that could not move is saved again.
pub const KEYCHAIN: [(&str, &str, &str, &str); 2] = [
    (
        "com.x8ai.workspace.providers",
        alike_providers::KEYCHAIN_SERVICE,
        alike_providers::KEYCHAIN_LABEL,
        "Models (Ctrl-g m)",
    ),
    (
        "com.x8ai.workspace.mcp",
        alike_mcp::environment::KEYCHAIN_SERVICE,
        alike_mcp::environment::KEYCHAIN_LABEL,
        "MCP (Ctrl-g u)",
    ),
];

/// Where x8ai's background process kept its socket, lock, process id and log.
pub fn x8ai_server(home: &Path) -> Paths {
    Paths::in_folder(home.join(HOME_FOLDER).join("server"), "x8ai.sock")
}

/// The keys of one of x8ai's Keychain services, and alike's in their place.
pub struct Keys {
    pub x8ai: Box<dyn SecretStore>,
    pub alike: Box<dyn SecretStore>,
    /// Where the user saves one again, if it could not move.
    pub saved_in: &'static str,
}

/// Where x8ai left things, and where alike keeps them, for one home folder.
pub struct Places {
    home: PathBuf,
    /// alike's data folder; x8ai's is beside it.
    data: PathBuf,
    /// Where Neovim keeps an app's configuration, data, state and cache.
    nvim: [PathBuf; 4],
}

impl Places {
    /// As this process's environment has them. `None` while `ALIKE_DATA_DIR`
    /// is set: nothing real moves for a test or a trial.
    pub fn here(home: &Path) -> Option<Self> {
        if std::env::var_os("ALIKE_DATA_DIR").is_some_and(|dir| !dir.is_empty()) {
            return None;
        }
        let xdg = |name: &str, default: &str| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .filter(|dir| dir.is_absolute())
                .unwrap_or_else(|| home.join(default))
        };
        Some(Self::new(
            home,
            crate::spaces::data_dir(home),
            [
                xdg("XDG_CONFIG_HOME", ".config"),
                xdg("XDG_DATA_HOME", ".local/share"),
                xdg("XDG_STATE_HOME", ".local/state"),
                xdg("XDG_CACHE_HOME", ".cache"),
            ],
        ))
    }

    fn new(home: &Path, data: PathBuf, nvim: [PathBuf; 4]) -> Self {
        Self {
            home: home.to_owned(),
            data,
            nvim,
        }
    }

    fn x8ai_data(&self) -> PathBuf {
        self.data.with_file_name(DATA_FOLDER)
    }

    fn x8ai_home(&self) -> PathBuf {
        self.home.join(HOME_FOLDER)
    }

    /// Whether x8ai left a folder here that can move, as alike has none in its
    /// place. What could not move is said once, not at every start. Only
    /// folders are looked for: x8ai's keys move with them, so the Keychain is
    /// not asked at every start either.
    pub fn pending(&self) -> bool {
        let movable = |from: &Path, to: &Path| exists(from) && !exists(to);
        let worktrees = alike_agents::isolation::default_root(&self.home);
        movable(&self.x8ai_data(), &self.data)
            || folders_in(&self.x8ai_home().join("worktrees"))
                .iter()
                .any(|repository| {
                    movable(
                        repository,
                        &worktrees.join(repository.file_name().unwrap_or_default()),
                    )
                })
            || self.nvim.iter().any(|base| {
                movable(
                    &base.join(LAZYVIM),
                    &base.join(alike_addons::LAZYVIM_CONFIG),
                )
            })
    }
}

/// What moved, and what was left where it was and why, for people.
#[derive(Debug, Default)]
pub struct Report {
    pub moved: Vec<String>,
    pub left: Vec<String>,
}

/// Moves what x8ai left to alike's places. Nothing of x8ai's may run. `git`
/// repairs Git's records of the worktrees that move.
pub fn run(places: &Places, keys: &[Keys], git: Option<&Git>) -> Report {
    let mut report = Report::default();
    let home = &places.home;

    match move_folder(&places.x8ai_data(), &places.data, home) {
        Ok(true) => report.moved.push(format!(
            "spaces, trust, approvals and settings, to {}",
            tilde(&places.data, home)
        )),
        Ok(false) => {}
        Err(why) => report.left.push(why),
    }

    let moved_keys: usize = keys.iter().map(|keys| move_keys(keys, &mut report)).sum();
    match moved_keys {
        0 => {}
        1 => report.moved.push("1 key in the Keychain".to_owned()),
        n => report.moved.push(format!("{n} keys in the Keychain")),
    }

    move_worktrees(places, git, &mut report);

    move_lazyvim(places, &mut report);
    clear_x8ai_home(places, &mut report);
    report
}

/// What became of one of x8ai's keys.
enum Key {
    /// Copied to alike's store.
    Moved,
    /// alike has the same key already, or x8ai's is gone.
    Had,
    /// alike has a key of its own for the account, which it goes on using.
    Differs,
}

/// Each key of x8ai's goes to alike's store, and x8ai's copy is removed,
/// unless alike has a different key of its own: then x8ai's stays too.
/// Reading one may make macOS ask the user, as the item is x8ai's. How many
/// moved.
fn move_keys(keys: &Keys, report: &mut Report) -> usize {
    let accounts = match keys.x8ai.accounts() {
        Ok(accounts) => accounts,
        Err(error) => {
            report
                .left
                .push(format!("x8ai's keys in the Keychain: {error}."));
            return 0;
        }
    };
    let mut moved = 0;
    for account in accounts {
        let key = (|| -> Result<Key, alike_secrets::Error> {
            let Some(value) = keys.x8ai.get(&account)? else {
                return Ok(Key::Had);
            };
            Ok(match keys.alike.get(&account)? {
                None => {
                    keys.alike.set(&account, &value)?;
                    Key::Moved
                }
                Some(own) if own == value => Key::Had,
                Some(_) => Key::Differs,
            })
        })();
        match key {
            Ok(Key::Differs) => report.left.push(format!(
                "x8ai's key for {account}, in the Keychain: alike has another, which it goes on using. Keychain Access removes x8ai's."
            )),
            Ok(key) => {
                moved += usize::from(matches!(key, Key::Moved));
                if let Err(error) = keys.x8ai.remove(&account) {
                    report.left.push(format!(
                        "x8ai's copy of the key for {account}, in the Keychain: {error}. Keychain Access removes it."
                    ));
                }
            }
            Err(error) => report.left.push(format!(
                "x8ai's key for {account}, in the Keychain: {error}. Save it again in {}.",
                keys.saved_in
            )),
        }
    }
    moved
}

/// LazyVim's configuration, data, state and cache, each to where Neovim looks
/// for alike's.
fn move_lazyvim(places: &Places, report: &mut Report) {
    let home = &places.home;
    let mut moved = Vec::new();
    for base in &places.nvim {
        let to = base.join(alike_addons::LAZYVIM_CONFIG);
        match move_folder(&base.join(LAZYVIM), &to, home) {
            Ok(true) => moved.push(to),
            Ok(false) => {}
            Err(why) => report.left.push(why),
        }
    }
    let Some(first) = moved.first() else {
        return;
    };
    let mut line = format!("LazyVim, to {}", tilde(first, home));
    // Mason writes the folder it installs a tool in into the scripts that start
    // it, so they fail once moved. Without them, LazyVim installs the tools it
    // uses again when it starts.
    let mason = places.nvim[1]
        .join(alike_addons::LAZYVIM_CONFIG)
        .join("mason");
    if moved.contains(&places.nvim[1].join(alike_addons::LAZYVIM_CONFIG)) && exists(&mason) {
        match fs::remove_dir_all(&mason) {
            Ok(()) => line.push_str(
                ", without the tools Mason installed: LazyVim installs those it uses again, and :Mason the others",
            ),
            Err(error) => report.left.push(format!(
                "{}: {error}. Its tools fail once moved: remove it, and LazyVim installs them again.",
                tilde(&mason, home)
            )),
        }
    }
    report.moved.push(line);
}

/// x8ai's agents' worktrees go to alike's folder, each repository's with its
/// records, and Git is told where each one is now.
fn move_worktrees(places: &Places, git: Option<&Git>, report: &mut Report) {
    let home = &places.home;
    let from = places.x8ai_home().join("worktrees");
    let to = alike_agents::isolation::default_root(home);
    if !exists(&from) {
        return;
    }
    if let Err(error) = DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(to.parent().unwrap_or(home))
    {
        report
            .left
            .push(format!("{}: {error}.", tilde(&from, home)));
        return;
    }
    // Each repository's folder of worktrees, where it is now and where it was.
    let mut repositories: Vec<(PathBuf, PathBuf)> = Vec::new();
    match move_folder(&from, &to, home) {
        Ok(true) => {
            repositories = folders_in(&to)
                .into_iter()
                .map(|now| {
                    let was = from.join(now.file_name().unwrap_or_default());
                    (now, was)
                })
                .collect();
        }
        Ok(false) => return,
        // alike has worktrees already: x8ai's go beside them, one repository's
        // at a time.
        Err(_) if exists(&to) => {
            for repository in folders_in(&from) {
                let Some(name) = repository.file_name() else {
                    continue;
                };
                let now = to.join(name);
                match move_folder(&repository, &now, home) {
                    Ok(true) => repositories.push((now, repository)),
                    Ok(false) => {}
                    Err(why) => report.left.push(why),
                }
            }
            let _ = fs::remove_dir(&from);
        }
        Err(why) => {
            report.left.push(why);
            return;
        }
    }
    let worktrees: Vec<(PathBuf, PathBuf)> = repositories
        .iter()
        .flat_map(|(now, was)| {
            folders_in(now).into_iter().map(move |worktree| {
                let was = was.join(worktree.file_name().unwrap_or_default());
                (worktree, was)
            })
        })
        .filter(|(worktree, _)| worktree.join(".git").is_file())
        .collect();
    if worktrees.is_empty() {
        return;
    }
    // A repository deleted since, or that forgot a worktree, has no record of
    // it to repair: moving it changed nothing for Git.
    let known: Vec<&PathBuf> = worktrees
        .iter()
        .filter(|(worktree, was)| known_to_git(worktree, was))
        .map(|(worktree, _)| worktree)
        .collect();
    match git {
        Some(git) => {
            for worktree in known {
                if let Err(error) = git.repair_worktree(worktree) {
                    let shown = tilde(worktree, home);
                    report.left.push(format!(
                        "Git's record of the worktree {shown}: {error}. In its repository, `git worktree repair {shown}` tells Git where it is now."
                    ));
                }
            }
        }
        None if !known.is_empty() => report.left.push(
            "Git's records of the worktrees, as Git was not found: `git worktree repair` in each one tells its repository where it is now."
                .to_owned(),
        ),
        None => {}
    }
    let count = match worktrees.len() {
        1 => "1 agent worktree".to_owned(),
        n => format!("{n} agent worktrees"),
    };
    report
        .moved
        .push(format!("{count}, to {}", tilde(&to, home)));
}

/// Whether the repository of the worktree now at `path` still keeps its record
/// of it: the folder its `.git` file names, relative to where the worktree
/// was, `was`, unless absolute.
fn known_to_git(path: &Path, was: &Path) -> bool {
    let Ok(text) = fs::read_to_string(path.join(".git")) else {
        return false;
    };
    text.lines()
        .find_map(|line| line.strip_prefix("gitdir:"))
        .is_some_and(|record| was.join(record.trim()).is_dir())
}

/// x8ai's own folder, once its worktrees are out of it: its background
/// process's files and MCP sockets go, as nothing of x8ai runs, then the
/// folder. Anything else in it stays.
fn clear_x8ai_home(places: &Places, report: &mut Report) {
    let dir = places.x8ai_home();
    let Ok(entries) = fs::read_dir(&dir) else {
        return;
    };
    let mut kept = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        let removed = (name == "server" || name.starts_with("mcp"))
            && fs::remove_dir_all(&path)
                .or_else(|_| fs::remove_file(&path))
                .is_ok();
        // Worktrees that could not move are reported already.
        if !removed && name != "worktrees" {
            kept.push(name);
        }
    }
    if fs::remove_dir(&dir).is_err() && !kept.is_empty() {
        kept.sort();
        report.left.push(format!(
            "{}: alike does not know {}, so it stays.",
            tilde(&dir, places.home.as_path()),
            kept.join(", ")
        ));
    }
}

/// Moves `from` to `to` as it is, a folder or a link to one: whether it
/// moved, or why not. Nothing at `from` is not an error.
fn move_folder(from: &Path, to: &Path, home: &Path) -> Result<bool, String> {
    let shown = tilde(from, home);
    let meta = match fs::symlink_metadata(from) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(format!("{shown}: {error}.")),
    };
    if meta.uid() != nix::unistd::getuid().as_raw() {
        return Err(format!("{shown}: it belongs to another user."));
    }
    if exists(to) {
        return Err(format!(
            "{shown}: alike has its own already, {}.",
            tilde(to, home)
        ));
    }
    match fs::rename(from, to) {
        Ok(()) => Ok(true),
        // Moved by another `alike` starting at the same moment.
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("{shown}: {error}.")),
    }
}

/// The folders in `dir`, not following links, in order.
fn folders_in(dir: &Path) -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect();
    folders.sort();
    folders
}

fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use alike_secrets::{MemoryStore, SecretValue};

    use super::*;

    fn sh_git(dir: &Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
            .args(["-c", "init.defaultBranch=main"])
            .args(args)
            .current_dir(dir)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    fn git() -> Git {
        let env: Vec<(String, String)> = std::env::vars().collect();
        Git::new(PathBuf::from("git"), &env)
    }

    fn places(home: &Path) -> Places {
        Places::new(
            home,
            home.join("Library/Application Support/com.alike.workspace"),
            [
                home.join(".config"),
                home.join(".local/share"),
                home.join(".local/state"),
                home.join(".cache"),
            ],
        )
    }

    fn keys() -> Vec<Keys> {
        vec![Keys {
            x8ai: Box::new(MemoryStore::default()),
            alike: Box::new(MemoryStore::default()),
            saved_in: "Models (Ctrl-g m)",
        }]
    }

    fn key(text: &str) -> SecretValue {
        SecretValue::new(text).unwrap()
    }

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    #[test]
    fn everything_x8ai_left_moves_and_nothing_of_it_stays() {
        let temp = tempfile::tempdir().unwrap();
        let home = fs::canonicalize(temp.path()).unwrap();
        let places = places(&home);
        assert!(!places.pending());

        let x8ai_data = home.join("Library/Application Support/com.x8ai.workspace");
        write(&x8ai_data.join("spaces.json"), "{}");
        // An agent's worktree of a real repository, with its record beside it.
        let repo = home.join("code/proj");
        write(&repo.join("README.md"), "# proj\n");
        sh_git(&repo, &["init", "-q"]);
        sh_git(&repo, &["add", "."]);
        sh_git(&repo, &["commit", "-qm", "first"]);
        let x8ai_worktree = home.join(".x8ai/worktrees/proj-abc/claude-code-1");
        let shown = x8ai_worktree.display().to_string();
        sh_git(
            &repo,
            &["worktree", "add", "-q", "-b", "agent/claude-code/1", &shown],
        );
        write(
            &home.join(".x8ai/worktrees/proj-abc/claude-code-1.json"),
            "{}",
        );
        write(&x8ai_worktree.join("notes.md"), "uncommitted\n");
        // A worktree of a repository deleted since: it moves, with no record
        // to repair.
        let orphan = home.join(".x8ai/worktrees/gone-def/codex-2");
        write(
            &orphan.join(".git"),
            "gitdir: /nonexistent/.git/worktrees/codex-2\n",
        );
        write(&orphan.join("work.md"), "kept\n");
        // What x8ai's background process and MCP sockets left.
        write(&home.join(".x8ai/server/lock"), "");
        write(&home.join(".x8ai/server/log"), "it ran\n");
        write(&home.join(".x8ai/mcp-123/1-abc/0.sock"), "");
        write(&home.join(".config/x8ai-lazyvim/init.lua"), "-- mine\n");
        write(&home.join(".local/share/x8ai-lazyvim/lazy/.keep"), "");
        let mason = ".local/share/x8ai-lazyvim/mason/bin/lua-language-server";
        write(
            &home.join(mason),
            "exec ~/.local/share/x8ai-lazyvim/mason/...\n",
        );
        let keys = keys();
        keys[0].x8ai.set("anthropic", &key("sk-x8ai-test")).unwrap();
        assert!(places.pending());

        let report = run(&places, &keys, Some(&git()));

        assert!(report.left.is_empty(), "{:?}", report.left);
        assert_eq!(
            report.moved,
            [
                "spaces, trust, approvals and settings, to ~/Library/Application Support/com.alike.workspace",
                "1 key in the Keychain",
                "2 agent worktrees, to ~/.alike/worktrees",
                "LazyVim, to ~/.config/alike-lazyvim, without the tools Mason installed: LazyVim installs those it uses again, and :Mason the others",
            ]
        );
        assert_eq!(
            fs::read_to_string(places.data.join("spaces.json")).unwrap(),
            "{}"
        );
        assert_eq!(
            keys[0].alike.get("anthropic").unwrap(),
            Some(key("sk-x8ai-test"))
        );
        assert!(keys[0].x8ai.accounts().unwrap().is_empty());
        let worktree = home.join(".alike/worktrees/proj-abc/claude-code-1");
        assert!(
            home.join(".alike/worktrees/proj-abc/claude-code-1.json")
                .is_file()
        );
        assert_eq!(
            fs::read_to_string(worktree.join("notes.md")).unwrap(),
            "uncommitted\n"
        );
        let listed = sh_git(&repo, &["worktree", "list", "--porcelain"]);
        assert!(
            listed.contains(&format!("worktree {}\n", worktree.display())),
            "{listed}"
        );
        assert!(!listed.contains(".x8ai"), "{listed}");
        assert!(
            home.join(".alike/worktrees/gone-def/codex-2/work.md")
                .is_file()
        );
        assert!(home.join(".config/alike-lazyvim/init.lua").is_file());
        assert!(home.join(".local/share/alike-lazyvim/lazy/.keep").is_file());
        assert!(!exists(&home.join(".local/share/alike-lazyvim/mason")));
        for gone in [
            x8ai_data,
            home.join(".x8ai"),
            home.join(".config/x8ai-lazyvim"),
            home.join(".local/share/x8ai-lazyvim"),
        ] {
            assert!(!exists(&gone), "{} is still there", gone.display());
        }
        assert!(!places.pending());
    }

    #[test]
    fn what_alike_has_already_stays_and_x8ais_is_left_where_it_was() {
        let temp = tempfile::tempdir().unwrap();
        let home = fs::canonicalize(temp.path()).unwrap();
        let places = places(&home);
        let x8ai_data = home.join("Library/Application Support/com.x8ai.workspace");
        write(&x8ai_data.join("spaces.json"), "x8ai's");
        write(&places.data.join("spaces.json"), "alike's");
        let keys = keys();
        keys[0].x8ai.set("anthropic", &key("sk-x8ai-old")).unwrap();
        keys[0]
            .alike
            .set("anthropic", &key("sk-alike-new"))
            .unwrap();
        for store in [&keys[0].x8ai, &keys[0].alike] {
            store.set("openai", &key("sk-the-same")).unwrap();
        }
        // alike has worktrees of its own: x8ai's go beside them.
        write(&home.join(".alike/worktrees/other-def/a/README.md"), "");
        write(&home.join(".x8ai/worktrees/proj-abc/b/README.md"), "");
        write(&home.join(".x8ai/notes.txt"), "mine\n");
        assert!(places.pending());

        let report = run(&places, &keys, Some(&git()));

        assert_eq!(
            report.left,
            [
                "~/Library/Application Support/com.x8ai.workspace: alike has its own already, ~/Library/Application Support/com.alike.workspace.",
                "x8ai's key for anthropic, in the Keychain: alike has another, which it goes on using. Keychain Access removes x8ai's.",
                "~/.x8ai: alike does not know notes.txt, so it stays.",
            ]
        );
        assert!(report.moved.is_empty(), "{:?}", report.moved);
        assert_eq!(
            fs::read_to_string(x8ai_data.join("spaces.json")).unwrap(),
            "x8ai's"
        );
        assert_eq!(
            fs::read_to_string(places.data.join("spaces.json")).unwrap(),
            "alike's"
        );
        assert_eq!(
            keys[0].alike.get("anthropic").unwrap(),
            Some(key("sk-alike-new"))
        );
        // x8ai's copy of a key alike has goes; one that differs stays.
        assert_eq!(keys[0].x8ai.accounts().unwrap(), ["anthropic"]);
        assert_eq!(
            keys[0].alike.get("openai").unwrap(),
            Some(key("sk-the-same"))
        );
        assert!(home.join(".alike/worktrees/proj-abc/b/README.md").is_file());
        assert!(
            home.join(".alike/worktrees/other-def/a/README.md")
                .is_file()
        );
        assert!(!exists(&home.join(".x8ai/worktrees")));
        assert!(home.join(".x8ai/notes.txt").is_file());
        // What is left cannot move, so it is not said again at the next start.
        assert!(!places.pending());
    }

    #[test]
    fn a_home_x8ai_never_used_is_left_alone() {
        let temp = tempfile::tempdir().unwrap();
        let home = fs::canonicalize(temp.path()).unwrap();
        let places = places(&home);
        assert!(!places.pending());
        let report = run(&places, &keys(), Some(&git()));
        assert!(report.moved.is_empty() && report.left.is_empty());
        assert!(!exists(&home.join(".alike")));
        assert!(!exists(&places.data));
    }
}

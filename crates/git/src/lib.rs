//! Just enough Git for isolated agent workspaces (docs/multi-agent.md): facts
//! about a repository, linked worktrees, and what changed in one.
//!
//! Everything goes through the user's own `git` (ADR 0013), started directly with
//! explicit arguments, never through a shell. Every call:
//!
//! - removes `GIT_*` variables from the environment, so nothing inherited
//!   (`GIT_DIR`, `GIT_WORK_TREE`, …) can point Git somewhere else;
//! - disables hooks and the filesystem monitor (`core.hooksPath=/dev/null`,
//!   `core.fsmonitor=false`), so the app's own Git operations never run code
//!   from the repository;
//! - never prompts (`GIT_TERMINAL_PROMPT=0`, no input), and is killed with its
//!   process group if it takes too long.
//!
//! Revisions and branch names passed in are checked here: a commit must be a full
//! hexadecimal object id, so a value from a file cannot smuggle in an option.
//! No Tauri dependency.

#![forbid(unsafe_code)]

use std::io::Read;
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;

/// How long a Git command may take. Checking out a worktree of a large
/// repository is the slowest thing done here.
const TIMEOUT: Duration = Duration::from_secs(120);

/// Output beyond this is cut off (and reported as truncated where it matters).
const MAX_OUTPUT_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("could not run git ({program}): {detail}")]
    Start { program: String, detail: String },
    #[error("git {command} failed: {message}")]
    Failed { command: String, message: String },
    #[error("git {command} did not finish within {} s", TIMEOUT.as_secs())]
    Timeout { command: String },
    #[error("{0}")]
    Invalid(String),
}

/// The most files [`Git::set_up`] takes, and their size together: every agent's
/// worktree is a copy of them all.
pub const MAX_SET_UP_FILES: usize = 20_000;
pub const MAX_SET_UP_BYTES: u64 = 500 * 1024 * 1024;

/// The message of the commit [`Git::set_up`] makes.
const SET_UP_MESSAGE: &str = "The folder as it was when alike set Git up here";

/// The user's `git`, with the environment it runs in.
#[derive(Debug, Clone)]
pub struct Git {
    program: PathBuf,
    env: Vec<(String, String)>,
}

/// A repository as seen from a directory inside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repository {
    /// The working tree the directory is in (canonical).
    pub toplevel: PathBuf,
    /// The repository's shared Git directory (canonical), the same for all of its
    /// worktrees.
    pub common_dir: PathBuf,
    /// Where the directory is inside the working tree, `""` at the top, else
    /// ending in `/`.
    pub prefix: String,
    /// The checked-out commit; `None` before the first commit.
    pub head: Option<String>,
    /// The checked-out branch; `None` when detached.
    pub branch: Option<String>,
}

/// One entry of `git worktree list`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeEntry {
    pub path: PathBuf,
    pub head: Option<String>,
    pub branch: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileStatus {
    Added,
    Modified,
    Deleted,
    Renamed,
    /// New and not added to Git.
    Untracked,
    /// Anything else Git reports (type change, copy, …).
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedFile {
    pub path: String,
    pub status: FileStatus,
    /// The old path of a rename.
    pub from: Option<String>,
}

/// What changed in a worktree since `base`: commits made there, and the
/// difference between `base` and the files as they are now (committed or not).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Changes {
    pub head: String,
    pub branch: Option<String>,
    pub base: String,
    /// Commits on top of `base`.
    pub commits: u32,
    /// Some changes are not committed (untracked files included).
    pub uncommitted: bool,
    /// Submodules are checked out: commits made in them go with the worktree.
    pub submodules: bool,
    pub files: Vec<ChangedFile>,
    /// A unified diff of every change, new files included.
    pub diff: String,
    /// The diff was cut off at the size limit.
    pub truncated: bool,
}

/// Most new files whose content is added to the diff.
const MAX_UNTRACKED_IN_DIFF: usize = 100;

impl Git {
    /// Uses `program` with `env` (typically the user's login environment), minus
    /// every `GIT_*` variable, and with Git's messages in English: one is read
    /// (see [`Git::repository`]). The locale's character set stays.
    pub fn new(program: PathBuf, env: &[(String, String)]) -> Self {
        let mut env: Vec<(String, String)> = env
            .iter()
            .filter(|(name, _)| {
                !name.starts_with("GIT_") && name != "LANGUAGE" && name != "LC_MESSAGES"
            })
            .cloned()
            .collect();
        // `LC_ALL` would win over `LC_MESSAGES`, so it becomes the character
        // set it named.
        if let Some(at) = env.iter().position(|(name, _)| name == "LC_ALL") {
            let (_, locale) = env.remove(at);
            if !locale.is_empty() {
                env.retain(|(name, _)| name != "LC_CTYPE");
                env.push(("LC_CTYPE".into(), locale));
            }
        }
        env.push(("LC_MESSAGES".into(), "C".into()));
        env.push(("GIT_TERMINAL_PROMPT".into(), "0".into()));
        // Status and diff must not take locks that would disturb the user's own
        // Git commands, or an agent's.
        env.push(("GIT_OPTIONAL_LOCKS".into(), "0".into()));
        Self { program, env }
    }

    pub fn program(&self) -> &Path {
        &self.program
    }

    /// The repository `dir` belongs to, or `None` if it is not in one.
    pub fn repository(&self, dir: &Path) -> Result<Option<Repository>, Error> {
        let output = self.output(
            dir,
            &[
                "rev-parse",
                "--show-toplevel",
                "--git-common-dir",
                "--show-prefix",
            ],
        );
        let text = match output {
            Ok(text) => text,
            Err(Error::Failed { message, .. }) if message.contains("not a git repository") => {
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        let mut lines = text.lines();
        let (Some(toplevel), Some(common_dir)) = (lines.next(), lines.next()) else {
            return Err(Error::Invalid(format!(
                "unexpected rev-parse output: {text:?}"
            )));
        };
        let prefix = lines.next().unwrap_or("").to_owned();
        let canonical = |path: &Path| {
            std::fs::canonicalize(path)
                .map_err(|e| Error::Invalid(format!("{}: {e}", path.display())))
        };
        let toplevel = canonical(Path::new(toplevel))?;
        let common_dir = canonical(&dir.join(common_dir))?;
        let head = self
            .output(dir, &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"])
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        let branch = self
            .output(dir, &["symbolic-ref", "--short", "--quiet", "HEAD"])
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        Ok(Some(Repository {
            toplevel,
            common_dir,
            prefix,
            head,
            branch,
        }))
    }

    /// Makes `dir`, a plain folder, a repository with one commit of every file
    /// in it but those a `.gitignore` lists, and returns how many there are.
    /// All of it is on this machine: the new repository has no remote. The files
    /// are not touched, and a folder this fails on is left as it was.
    ///
    /// Refused for a folder in a repository already, for one that holds
    /// repositories (Git would keep only a reference to them, and worktrees an
    /// empty folder), and past [`MAX_SET_UP_FILES`] or [`MAX_SET_UP_BYTES`].
    pub fn set_up(&self, dir: &Path) -> Result<usize, Error> {
        if self.repository(dir)?.is_some() {
            return Err(Error::Invalid("it is in a Git repository already".into()));
        }
        // Made here, so that it is certainly new, and may be removed again: one
        // that Git cannot read is the user's, and stays. Only the user's to open:
        // Git lets everyone read the copies it keeps, of private files too.
        let git_dir = dir.join(".git");
        let made = std::fs::DirBuilder::new().mode(0o700).create(&git_dir);
        made.map_err(|e| {
            Error::Invalid(match e.kind() {
                std::io::ErrorKind::AlreadyExists => {
                    "it has a .git already, which Git cannot read".to_owned()
                }
                _ => format!("{}: {e}", git_dir.display()),
            })
        })?;
        self.first_commit(dir).inspect_err(|_| {
            // Not one that got a commit after all.
            if !matches!(self.head(dir), Ok(Some(_))) {
                let _ = std::fs::remove_dir_all(&git_dir);
            }
        })
    }

    /// The steps of [`Git::set_up`] once `dir` has its empty `.git`.
    fn first_commit(&self, dir: &Path) -> Result<usize, Error> {
        self.output(dir, &["init", "--quiet"])?;
        let files = self.files_to_set_up(dir)?;
        self.output(dir, &["add", "--", "."])?;
        // The user's own name on it, if Git knows one. Never signed: that could
        // wait for a passphrase.
        let known = |key| self.output(dir, &["config", "--get", key]).is_ok();
        let mut args = Vec::new();
        if !(known("user.name") && known("user.email")) {
            args.extend(["-c", "user.name=alike", "-c", "user.email=alike@localhost"]);
        }
        args.extend(["commit", "--quiet", "--no-gpg-sign", "--allow-empty", "-m"]);
        args.push(SET_UP_MESSAGE);
        self.output(dir, &args)?;
        Ok(files)
    }

    /// How many files Git would keep of `dir`, a new repository; an error says
    /// why it should not be one.
    fn files_to_set_up(&self, dir: &Path) -> Result<usize, Error> {
        let (text, truncated) =
            self.output_limited(dir, &["ls-files", "--others", "--exclude-standard", "-z"])?;
        let paths: Vec<&str> = text.split('\0').filter(|p| !p.is_empty()).collect();
        // A repository in it is listed as a folder.
        let inner: Vec<&str> = paths.iter().copied().filter(|p| p.ends_with('/')).collect();
        if let [first, rest @ ..] = inner.as_slice() {
            let others = match rest.len() {
                0 => String::new(),
                n => format!(" and {n} more"),
            };
            return Err(Error::Invalid(format!(
                "it holds Git repositories of its own ({first}{others}): open one of those instead"
            )));
        }
        let mut bytes = 0;
        for path in &paths {
            bytes += std::fs::symlink_metadata(dir.join(path)).map_or(0, |m| m.len());
        }
        if truncated || paths.len() > MAX_SET_UP_FILES || bytes > MAX_SET_UP_BYTES {
            return Err(Error::Invalid(format!(
                "it is too large: every agent gets a copy of it, and alike sets Git up for up to {MAX_SET_UP_FILES} files and {} MB. List what agents don't need in a .gitignore first",
                MAX_SET_UP_BYTES / (1024 * 1024)
            )));
        }
        Ok(paths.len())
    }

    /// Creates a worktree at `path` on a new branch `branch`, starting at `base`.
    /// The user's working tree is not touched.
    pub fn add_worktree(
        &self,
        repo: &Repository,
        path: &Path,
        branch: &str,
        base: &str,
    ) -> Result<(), Error> {
        check_commit(base)?;
        check_branch(branch)?;
        let path = absolute(path)?;
        self.output(
            &repo.toplevel,
            &["worktree", "add", "--quiet", "-b", branch, path, base],
        )
        .map(drop)
    }

    /// Removes the worktree at `path`. Unless `force`, Git refuses if it has
    /// uncommitted changes. Of one whose directory is already gone, Git's record
    /// goes: that record only, never another worktree's (`worktree prune` would
    /// drop the user's own on a disk that is not mounted).
    pub fn remove_worktree(
        &self,
        repo: &Repository,
        path: &Path,
        force: bool,
    ) -> Result<(), Error> {
        let mut args = vec!["worktree", "remove"];
        if force {
            args.push("--force");
        }
        args.push(absolute(path)?);
        match self.output(&repo.toplevel, &args) {
            Ok(_) => Ok(()),
            // Gone, and its record with it.
            Err(Error::Failed { .. })
                if !path.exists() && !self.worktrees(repo)?.iter().any(|w| w.path == path) =>
            {
                Ok(())
            }
            Err(error) => Err(error),
        }
    }

    /// Tells the repository where the worktree at `path` is, after it was moved
    /// without Git: `git worktree repair`, run in the worktree, which finds the
    /// repository from it and corrects the repository's record of it.
    pub fn repair_worktree(&self, path: &Path) -> Result<(), Error> {
        self.output(path, &["worktree", "repair"]).map(drop)
    }

    /// Removes a worktree that was not made whole, whatever state it is in: one
    /// whose making was cut short is still locked ("initializing").
    pub fn discard_worktree(&self, repo: &Repository, path: &Path) -> Result<(), Error> {
        let shown = absolute(path)?;
        self.output(
            &repo.toplevel,
            &["worktree", "remove", "--force", "--force", shown],
        )
        .map(drop)
    }

    /// Creates `branch` at `commit`.
    pub fn create_branch(
        &self,
        repo: &Repository,
        branch: &str,
        commit: &str,
    ) -> Result<(), Error> {
        check_branch(branch)?;
        check_commit(commit)?;
        self.output(
            &repo.toplevel,
            &["branch", "--no-track", "--", branch, commit],
        )
        .map(drop)
    }

    /// Whether a branch, tag or remote branch has `commit`, so that it stays.
    pub fn is_referenced(&self, repo: &Repository, commit: &str) -> Result<bool, Error> {
        check_commit(commit)?;
        let text = self.output(
            &repo.toplevel,
            &[
                "for-each-ref",
                "--count=1",
                "--format=%(refname)",
                "--contains",
                commit,
                "refs/heads",
                "refs/tags",
                "refs/remotes",
            ],
        )?;
        Ok(!text.trim().is_empty())
    }

    /// Whether the worktree at `dir` has submodules of its own checked out:
    /// their repositories are in its Git directory, and go with it.
    pub fn has_submodules(&self, dir: &Path) -> Result<bool, Error> {
        let git_dir = self.output(dir, &["rev-parse", "--absolute-git-dir"])?;
        let modules = Path::new(git_dir.trim_end_matches('\n')).join("modules");
        Ok(std::fs::read_dir(modules).is_ok_and(|mut entries| entries.next().is_some()))
    }

    /// Where `dir`'s HEAD is: its commit, and the branch it is on. `None` when
    /// it has no commit (a new, empty branch).
    pub fn head(&self, dir: &Path) -> Result<Option<(String, Option<String>)>, Error> {
        let commit = match self.output(dir, &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"])
        {
            Ok(text) => text.trim().to_owned(),
            Err(Error::Failed { .. }) => return Ok(None),
            Err(error) => return Err(error),
        };
        let branch = self
            .output(dir, &["symbolic-ref", "--short", "--quiet", "HEAD"])
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        Ok(Some((commit, branch)))
    }

    /// Deletes a branch, even if it is not merged. Callers decide whether its
    /// commits may go.
    pub fn delete_branch(&self, repo: &Repository, branch: &str) -> Result<(), Error> {
        check_branch(branch)?;
        self.output(&repo.toplevel, &["branch", "-D", branch])
            .map(drop)
    }

    pub fn branch_exists(&self, repo: &Repository, branch: &str) -> Result<bool, Error> {
        check_branch(branch)?;
        let reference = format!("refs/heads/{branch}");
        match self.output(
            &repo.toplevel,
            &["show-ref", "--verify", "--quiet", &reference],
        ) {
            Ok(_) => Ok(true),
            Err(Error::Failed { .. }) => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// The repository's worktrees, the main one first.
    pub fn worktrees(&self, repo: &Repository) -> Result<Vec<WorktreeEntry>, Error> {
        let text = self.output(&repo.toplevel, &["worktree", "list", "--porcelain", "-z"])?;
        let mut entries = Vec::new();
        let mut current: Option<WorktreeEntry> = None;
        for field in text.split('\0') {
            if field.is_empty() {
                entries.extend(current.take());
            } else if let Some(path) = field.strip_prefix("worktree ") {
                entries.extend(current.take());
                current = Some(WorktreeEntry {
                    path: PathBuf::from(path),
                    head: None,
                    branch: None,
                });
            } else if let Some(entry) = current.as_mut() {
                if let Some(head) = field.strip_prefix("HEAD ") {
                    entry.head = Some(head.to_owned());
                } else if let Some(branch) = field.strip_prefix("branch refs/heads/") {
                    entry.branch = Some(branch.to_owned());
                }
            }
        }
        entries.extend(current);
        Ok(entries)
    }

    /// Whether the working tree at `dir` has no changes, untracked files included.
    pub fn is_clean(&self, dir: &Path) -> Result<bool, Error> {
        let text = self.output(
            dir,
            &["status", "--porcelain", "-z", "--untracked-files=all"],
        )?;
        Ok(text.is_empty())
    }

    /// Commits on `dir`'s HEAD that are not in `base`.
    pub fn commits_since(&self, dir: &Path, base: &str) -> Result<u32, Error> {
        self.count_commits(dir, base, "HEAD")
    }

    /// Commits on `branch` that are not in `base`, whether or not a worktree
    /// has it checked out.
    pub fn commits_on(&self, repo: &Repository, branch: &str, base: &str) -> Result<u32, Error> {
        check_branch(branch)?;
        self.count_commits(&repo.toplevel, base, &format!("refs/heads/{branch}"))
    }

    fn count_commits(&self, dir: &Path, base: &str, tip: &str) -> Result<u32, Error> {
        check_commit(base)?;
        let range = format!("{base}..{tip}");
        let text = self.output(dir, &["rev-list", "--count", &range, "--"])?;
        text.trim()
            .parse()
            .map_err(|_| Error::Invalid(format!("unexpected rev-list output: {text:?}")))
    }

    /// Everything that changed in the worktree at `dir` since `base`.
    pub fn changes(&self, dir: &Path, base: &str) -> Result<Changes, Error> {
        check_commit(base)?;
        let head = self
            .output(dir, &["rev-parse", "--verify", "HEAD^{commit}"])?
            .trim()
            .to_owned();
        let branch = self
            .output(dir, &["symbolic-ref", "--short", "--quiet", "HEAD"])
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        let commits = self.commits_since(dir, base)?;
        let uncommitted = !self.is_clean(dir)?;
        let submodules = self.has_submodules(dir)?;

        let names = self.output(
            dir,
            &[
                "diff",
                "--name-status",
                "-z",
                "-M",
                "--no-ext-diff",
                base,
                "--",
            ],
        )?;
        let mut files = parse_name_status(&names);
        let untracked = self.output(dir, &["ls-files", "--others", "--exclude-standard", "-z"])?;
        let untracked: Vec<&str> = untracked.split('\0').filter(|p| !p.is_empty()).collect();
        files.extend(untracked.iter().map(|path| ChangedFile {
            path: (*path).to_owned(),
            status: FileStatus::Untracked,
            from: None,
        }));

        let mut missing = false;
        let (mut diff, mut truncated) = self.output_limited(
            dir,
            &[
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
                "--src-prefix=a/",
                "--dst-prefix=b/",
                "-M",
                base,
                "--",
            ],
        )?;
        for path in untracked.iter().take(MAX_UNTRACKED_IN_DIFF) {
            if truncated {
                break;
            }
            // Exits with 1 when there is a difference, which is always here.
            let patch = self.output_limited(
                dir,
                &[
                    "diff",
                    "--no-index",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--no-color",
                    "--src-prefix=a/",
                    "--dst-prefix=b/",
                    "--",
                    "/dev/null",
                    path,
                ],
            );
            match patch {
                Ok((patch, cut)) => {
                    // Nothing for a file with something in it: a nested
                    // repository, or a symlink to a folder.
                    missing |= patch.is_empty();
                    diff.push_str(&patch);
                    truncated = cut || diff.len() > MAX_OUTPUT_BYTES;
                }
                // One file that cannot be read does not hide the others.
                Err(Error::Failed { .. }) => missing = true,
                Err(error) => return Err(error),
            }
        }
        truncated |= missing || untracked.len() > MAX_UNTRACKED_IN_DIFF;
        Ok(Changes {
            head,
            branch,
            base: base.to_owned(),
            commits,
            uncommitted,
            submodules,
            files,
            diff,
            truncated,
        })
    }

    fn output(&self, dir: &Path, args: &[&str]) -> Result<String, Error> {
        let result = self.run(dir, args, MAX_OUTPUT_BYTES)?;
        if !result.success {
            return Err(Error::Failed {
                command: command_name(args),
                message: result.stderr.trim().to_owned(),
            });
        }
        Ok(result.stdout)
    }

    /// Output that may legitimately be large (a diff): cut off at the limit
    /// instead of failing. `diff --no-index` exits with 1 when files differ.
    fn output_limited(&self, dir: &Path, args: &[&str]) -> Result<(String, bool), Error> {
        let result = self.run(dir, args, MAX_OUTPUT_BYTES)?;
        let differs = args.contains(&"--no-index") && result.code == Some(1);
        if !result.success && !differs && !result.truncated {
            return Err(Error::Failed {
                command: command_name(args),
                message: result.stderr.trim().to_owned(),
            });
        }
        Ok((result.stdout, result.truncated))
    }

    fn run(&self, dir: &Path, args: &[&str], limit: usize) -> Result<Run, Error> {
        let mut child = Command::new(&self.program)
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.quotePath=false",
            ])
            .args(args)
            .current_dir(dir)
            .env_clear()
            .envs(self.env.iter().map(|(n, v)| (n, v)))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()
            .map_err(|e| Error::Start {
                program: self.program.display().to_string(),
                detail: e.to_string(),
            })?;
        let stdout = read_in_background(child.stdout.take().expect("piped"), limit);
        let stderr = read_in_background(child.stderr.take().expect("piped"), 64 * 1024);
        let deadline = Instant::now() + TIMEOUT;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(5))
                }
                _ => {
                    if let Ok(pid) = i32::try_from(child.id()) {
                        let _ = killpg(Pid::from_raw(pid), Signal::SIGKILL);
                    }
                    let _ = child.wait();
                    return Err(Error::Timeout {
                        command: command_name(args),
                    });
                }
            }
        };
        let (stdout, truncated) = stdout.join().unwrap_or_default();
        let (stderr, _) = stderr.join().unwrap_or_default();
        Ok(Run {
            success: status.success(),
            code: status.code(),
            stdout: String::from_utf8_lossy(&stdout).into_owned(),
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
            truncated,
        })
    }
}

/// The Git command in `args`, for messages: what follows any `-c <setting>`.
fn command_name(args: &[&str]) -> String {
    let settings = args.chunks(2).take_while(|pair| pair[0] == "-c").count();
    args.get(settings * 2)
        .copied()
        .unwrap_or_default()
        .to_owned()
}

struct Run {
    success: bool,
    code: Option<i32>,
    stdout: String,
    stderr: String,
    truncated: bool,
}

fn read_in_background(
    mut pipe: impl Read + Send + 'static,
    limit: usize,
) -> std::thread::JoinHandle<(Vec<u8>, bool)> {
    std::thread::spawn(move || {
        let mut output = Vec::new();
        let _ = pipe.by_ref().take(limit as u64).read_to_end(&mut output);
        // Anything left means the output was cut off; drain it so git can exit.
        let mut rest = [0u8; 8192];
        let mut truncated = false;
        while let Ok(n) = pipe.read(&mut rest) {
            if n == 0 {
                break;
            }
            truncated = true;
        }
        (output, truncated)
    })
}

/// `git diff --name-status -z`: a status, then one path (two for renames and
/// copies), each followed by NUL.
fn parse_name_status(text: &str) -> Vec<ChangedFile> {
    let mut fields = text.split('\0').filter(|f| !f.is_empty());
    let mut files = Vec::new();
    while let Some(code) = fields.next() {
        let status = match code.chars().next() {
            Some('A') => FileStatus::Added,
            Some('M') => FileStatus::Modified,
            Some('D') => FileStatus::Deleted,
            Some('R') => FileStatus::Renamed,
            _ => FileStatus::Other,
        };
        let two_paths = matches!(code.chars().next(), Some('R' | 'C'));
        let Some(first) = fields.next() else { break };
        if two_paths {
            let Some(second) = fields.next() else { break };
            files.push(ChangedFile {
                path: second.to_owned(),
                status,
                from: Some(first.to_owned()),
            });
        } else {
            files.push(ChangedFile {
                path: first.to_owned(),
                status,
                from: None,
            });
        }
    }
    files
}

/// A full object id (SHA-1 or SHA-256), nothing else: never an option or a range.
pub fn check_commit(value: &str) -> Result<(), Error> {
    let valid = matches!(value.len(), 40 | 64)
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase());
    valid
        .then_some(())
        .ok_or_else(|| Error::Invalid(format!("{value:?} is not a commit id")))
}

/// Branch names created here: `agent/<agent id>/<token>`, lowercase letters,
/// digits and `-` in each part.
pub fn check_branch(value: &str) -> Result<(), Error> {
    let part = |p: &str| {
        !p.is_empty()
            && p.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && !p.starts_with('-')
    };
    let parts: Vec<&str> = value.split('/').collect();
    let valid = parts.len() == 3 && parts[0] == "agent" && part(parts[1]) && part(parts[2]);
    valid
        .then_some(())
        .ok_or_else(|| Error::Invalid(format!("{value:?} is not an agent branch")))
}

fn absolute(path: &Path) -> Result<&str, Error> {
    match path.to_str() {
        Some(text) if path.is_absolute() => Ok(text),
        _ => Err(Error::Invalid(format!(
            "{} is not an absolute path",
            path.display()
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_full_object_ids_are_commits() {
        assert!(check_commit(&"a".repeat(40)).is_ok());
        assert!(check_commit(&"0123456789abcdef".repeat(4)).is_ok());
        for bad in [
            "HEAD",
            "main",
            "--output=/tmp/x",
            &"A".repeat(40),
            &"a".repeat(39),
            "a..b",
        ] {
            assert!(check_commit(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn only_agent_branches_are_accepted() {
        assert!(check_branch("agent/claude-code/20260929-101500-a1b2").is_ok());
        for bad in [
            "main",
            "agent/claude-code",
            "agent/../x",
            "agent/-x/y",
            "agent/Claude/x",
            "agent/a/b/c",
            "--force",
        ] {
            assert!(check_branch(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn parses_name_status_with_renames() {
        let files = parse_name_status("M\0src/a.rs\0R100\0old.txt\0new.txt\0D\0gone\0A\0added\0");
        assert_eq!(
            files,
            vec![
                ChangedFile {
                    path: "src/a.rs".into(),
                    status: FileStatus::Modified,
                    from: None
                },
                ChangedFile {
                    path: "new.txt".into(),
                    status: FileStatus::Renamed,
                    from: Some("old.txt".into())
                },
                ChangedFile {
                    path: "gone".into(),
                    status: FileStatus::Deleted,
                    from: None
                },
                ChangedFile {
                    path: "added".into(),
                    status: FileStatus::Added,
                    from: None
                },
            ]
        );
    }
}

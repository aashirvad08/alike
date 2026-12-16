//! `alike-git` against real repositories made with the real `git`.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use alike_git::{FileStatus, Git};

/// The test's own git, with an identity for commits made by the tests.
fn sh_git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "-c",
            "init.defaultBranch=main",
        ])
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
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn git() -> Git {
    Git::new(PathBuf::from("git"), &std::env::vars().collect::<Vec<_>>())
}

/// A repository with one commit: README.md and src/main.rs.
fn repo() -> (tempfile::TempDir, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(temp.path()).unwrap().join("project");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("README.md"), "# project\n").unwrap();
    fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
    sh_git(&root, &["init", "-q"]);
    sh_git(&root, &["add", "."]);
    sh_git(&root, &["commit", "-qm", "first"]);
    (temp, root)
}

fn worktree_path(temp: &tempfile::TempDir, name: &str) -> PathBuf {
    fs::canonicalize(temp.path())
        .unwrap()
        .join("worktrees")
        .join(name)
}

#[test]
fn describes_a_repository_from_inside_it() {
    let (_t, root) = repo();
    let head = sh_git(&root, &["rev-parse", "HEAD"]);
    let repo = git().repository(&root.join("src")).unwrap().unwrap();
    assert_eq!(repo.toplevel, root);
    assert_eq!(repo.common_dir, root.join(".git"));
    assert_eq!(repo.prefix, "src/");
    assert_eq!(repo.head.as_deref(), Some(head.as_str()));
    assert_eq!(repo.branch.as_deref(), Some("main"));
}

#[test]
fn a_plain_folder_is_not_a_repository_and_a_new_one_has_no_head() {
    let temp = tempfile::tempdir().unwrap();
    let plain = fs::canonicalize(temp.path()).unwrap();
    assert!(git().repository(&plain).unwrap().is_none());

    let fresh = plain.join("fresh");
    fs::create_dir(&fresh).unwrap();
    sh_git(&fresh, &["init", "-q"]);
    let repo = git().repository(&fresh).unwrap().unwrap();
    assert!(repo.head.is_none());
}

/// A plain folder with a file, a private one its `.gitignore` lists, and a
/// subfolder.
fn plain() -> (tempfile::TempDir, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(temp.path()).unwrap().join("notes");
    fs::create_dir_all(root.join("sub")).unwrap();
    fs::write(root.join("a.txt"), "a\n").unwrap();
    fs::write(root.join("sub/b.txt"), "b\n").unwrap();
    fs::write(root.join("secret.env"), "KEY=1\n").unwrap();
    fs::write(root.join(".gitignore"), "secret.env\n").unwrap();
    (temp, root)
}

/// `git` as on a Mac where it was never set up: no name, and nothing of the
/// system's or the user's.
fn unconfigured_git(home: &Path) -> Git {
    let path = std::env::var("PATH").unwrap();
    Git::new(
        PathBuf::from("git"),
        &[
            ("PATH".into(), path),
            ("HOME".into(), home.display().to_string()),
        ],
    )
}

#[test]
fn a_plain_folder_is_set_up_with_one_commit_and_no_remote() {
    let (temp, root) = plain();
    let git = unconfigured_git(temp.path());
    assert_eq!(git.set_up(&root).unwrap(), 3);

    let repo = git.repository(&root).unwrap().unwrap();
    assert_eq!(repo.toplevel, root);
    let head = repo.head.clone().unwrap();
    assert_eq!(sh_git(&root, &["rev-list", "--count", "HEAD"]), "1");
    assert_eq!(sh_git(&root, &["remote"]), "");
    assert_eq!(
        sh_git(&root, &["log", "-1", "--format=%an <%ae>"]),
        "alike <alike@localhost>"
    );
    assert_eq!(
        sh_git(&root, &["ls-tree", "-r", "--name-only", "HEAD"]),
        ".gitignore\na.txt\nsub/b.txt"
    );
    // Git's copies of the files are for the user alone.
    let mode = fs::metadata(root.join(".git"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o700);
    // The folder is as it was, what is ignored included.
    assert!(git.is_clean(&root).unwrap());
    assert_eq!(
        fs::read_to_string(root.join("secret.env")).unwrap(),
        "KEY=1\n"
    );

    // An agent's worktree has its files, but not the ignored one.
    let path = worktree_path(&temp, "claude-code-1");
    git.add_worktree(&repo, &path, "agent/claude-code/1", &head)
        .unwrap();
    assert!(path.join("sub/b.txt").is_file());
    assert!(!path.join("secret.env").exists());

    // Once is enough.
    let error = git.set_up(&root).unwrap_err().to_string();
    assert!(error.contains("already"), "{error}");
    assert_eq!(sh_git(&root, &["rev-parse", "HEAD"]), head);
}

#[test]
fn an_empty_folder_is_set_up_too_with_the_users_name() {
    let temp = tempfile::tempdir().unwrap();
    let home = fs::canonicalize(temp.path()).unwrap();
    let root = home.join("new");
    fs::create_dir(&root).unwrap();
    // Signing would fail here: the first commit is never signed.
    fs::write(
        home.join(".gitconfig"),
        "[user]\n\tname = Ada\n\temail = ada@example.com\n[commit]\n\tgpgsign = true\n[gpg]\n\tprogram = /usr/bin/false\n",
    )
    .unwrap();
    assert_eq!(unconfigured_git(&home).set_up(&root).unwrap(), 0);
    assert_eq!(
        sh_git(&root, &["log", "-1", "--format=%an <%ae>"]),
        "Ada <ada@example.com>"
    );
}

#[test]
fn a_folder_that_cannot_be_set_up_is_left_as_it_was() {
    let (_t, root) = plain();

    // It holds a repository: Git would keep only a reference to it.
    sh_git(&root.join("sub"), &["init", "-q"]);
    let error = git().set_up(&root).unwrap_err().to_string();
    assert!(error.contains("(sub/)"), "{error}");
    assert!(!root.join(".git").exists());
    fs::remove_dir_all(root.join("sub/.git")).unwrap();

    // A file Git cannot read: the half-made repository goes.
    let locked = root.join("locked.txt");
    fs::write(&locked, "x").unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    let readable = fs::read(&locked).is_ok();
    if !readable {
        let error = git().set_up(&root).unwrap_err().to_string();
        assert!(error.contains("git add failed"), "{error}");
        assert!(!root.join(".git").exists());
    }
    fs::remove_file(&locked).unwrap();

    // Too large. Sparse: it takes no room.
    let large = fs::File::create(root.join("large.bin")).unwrap();
    large.set_len(alike_git::MAX_SET_UP_BYTES + 1).unwrap();
    let error = git().set_up(&root).unwrap_err().to_string();
    assert!(error.contains("too large"), "{error}");
    assert!(!root.join(".git").exists());
    fs::remove_file(root.join("large.bin")).unwrap();

    // A .git of the user's that Git cannot read stays.
    fs::create_dir(root.join(".git")).unwrap();
    fs::write(root.join(".git/keep"), "mine").unwrap();
    let error = git().set_up(&root).unwrap_err().to_string();
    assert!(error.contains("cannot read"), "{error}");
    assert!(root.join(".git/keep").is_file());
}

#[test]
fn a_worktree_leaves_the_users_working_tree_alone() {
    let (temp, root) = repo();
    let git = git();
    let repo = git.repository(&root).unwrap().unwrap();
    let head = repo.head.clone().unwrap();
    let path = worktree_path(&temp, "claude-code-1");

    git.add_worktree(&repo, &path, "agent/claude-code/1", &head)
        .unwrap();
    assert_eq!(
        fs::read_to_string(path.join("README.md")).unwrap(),
        "# project\n"
    );
    assert!(git.branch_exists(&repo, "agent/claude-code/1").unwrap());
    let listed = git.worktrees(&repo).unwrap();
    assert!(
        listed
            .iter()
            .any(|w| w.path == path && w.branch.as_deref() == Some("agent/claude-code/1"))
    );

    // Work in the worktree does not reach the user's tree or branch.
    fs::write(path.join("README.md"), "# changed by an agent\n").unwrap();
    sh_git(&path, &["commit", "-qam", "agent work"]);
    assert_eq!(
        fs::read_to_string(root.join("README.md")).unwrap(),
        "# project\n"
    );
    assert!(git.is_clean(&root).unwrap());
    assert_eq!(sh_git(&root, &["rev-parse", "HEAD"]), head);
    assert_eq!(sh_git(&root, &["symbolic-ref", "--short", "HEAD"]), "main");
}

#[test]
fn a_worktree_moved_without_git_is_found_again_once_repaired() {
    let (temp, root) = repo();
    let git = git();
    let repo = git.repository(&root).unwrap().unwrap();
    let head = repo.head.clone().unwrap();
    let path = worktree_path(&temp, "claude-code-1");
    git.add_worktree(&repo, &path, "agent/claude-code/1", &head)
        .unwrap();
    fs::write(path.join("notes.md"), "uncommitted\n").unwrap();

    let moved = fs::canonicalize(temp.path()).unwrap().join("moved");
    fs::create_dir_all(&moved).unwrap();
    let moved = moved.join("claude-code-1");
    fs::rename(&path, &moved).unwrap();
    assert!(
        !git.worktrees(&repo)
            .unwrap()
            .iter()
            .any(|w| w.path == moved)
    );

    git.repair_worktree(&moved).unwrap();
    let listed = git.worktrees(&repo).unwrap();
    assert!(
        listed
            .iter()
            .any(|w| w.path == moved && w.branch.as_deref() == Some("agent/claude-code/1")),
        "{listed:?}"
    );
    assert!(!listed.iter().any(|w| w.path == path));
    // What was in it moved with it, and Git still sees it as uncommitted.
    assert!(!git.is_clean(&moved).unwrap());
    // Repairing again changes nothing.
    git.repair_worktree(&moved).unwrap();
}

#[test]
fn reports_what_changed_in_a_worktree_since_its_base() {
    let (temp, root) = repo();
    let git = git();
    let repo = git.repository(&root).unwrap().unwrap();
    let base = repo.head.clone().unwrap();
    let path = worktree_path(&temp, "opencode-1");
    git.add_worktree(&repo, &path, "agent/opencode/1", &base)
        .unwrap();

    // One committed change, one uncommitted change, one new file, one deletion.
    fs::write(
        path.join("src/main.rs"),
        "fn main() { println!(\"hi\"); }\n",
    )
    .unwrap();
    sh_git(&path, &["commit", "-qam", "say hi"]);
    fs::write(path.join("README.md"), "# project\n\nMore.\n").unwrap();
    fs::write(path.join("notes.txt"), "a new file\n").unwrap();

    let changes = git.changes(&path, &base).unwrap();
    assert_eq!(changes.base, base);
    assert_eq!(changes.commits, 1);
    assert!(changes.uncommitted);
    assert_eq!(changes.branch.as_deref(), Some("agent/opencode/1"));
    let status = |p: &str| changes.files.iter().find(|f| f.path == p).map(|f| f.status);
    assert_eq!(status("src/main.rs"), Some(FileStatus::Modified));
    assert_eq!(status("README.md"), Some(FileStatus::Modified));
    assert_eq!(status("notes.txt"), Some(FileStatus::Untracked));
    assert!(
        changes.diff.contains("+fn main() { println!(\"hi\"); }"),
        "{}",
        changes.diff
    );
    assert!(changes.diff.contains("+More."));
    assert!(changes.diff.contains("+a new file"));
    assert!(!changes.truncated);

    // The user's tree has none of it.
    assert!(git.is_clean(&root).unwrap());
    assert!(!root.join("notes.txt").exists());
}

#[test]
fn removing_a_worktree_with_changes_needs_force() {
    let (temp, root) = repo();
    let git = git();
    let repo = git.repository(&root).unwrap().unwrap();
    let head = repo.head.clone().unwrap();
    let path = worktree_path(&temp, "claude-code-2");
    git.add_worktree(&repo, &path, "agent/claude-code/2", &head)
        .unwrap();
    fs::write(path.join("scratch.txt"), "work in progress\n").unwrap();

    assert!(git.remove_worktree(&repo, &path, false).is_err());
    assert!(path.exists());
    git.remove_worktree(&repo, &path, true).unwrap();
    assert!(!path.exists());
    assert!(git.worktrees(&repo).unwrap().iter().all(|w| w.path != path));

    // The branch outlives the worktree until deleted explicitly.
    assert!(git.branch_exists(&repo, "agent/claude-code/2").unwrap());
    git.delete_branch(&repo, "agent/claude-code/2").unwrap();
    assert!(!git.branch_exists(&repo, "agent/claude-code/2").unwrap());
}

#[test]
fn a_worktree_deleted_by_hand_is_pruned() {
    let (temp, root) = repo();
    let git = git();
    let repo = git.repository(&root).unwrap().unwrap();
    let head = repo.head.clone().unwrap();
    let path = worktree_path(&temp, "claude-code-3");
    git.add_worktree(&repo, &path, "agent/claude-code/3", &head)
        .unwrap();
    fs::remove_dir_all(&path).unwrap();

    git.remove_worktree(&repo, &path, false).unwrap();
    assert!(git.worktrees(&repo).unwrap().iter().all(|w| w.path != path));
}

#[test]
fn the_apps_git_runs_no_repository_hooks_and_ignores_inherited_git_variables() {
    let (temp, root) = repo();
    // A hook that would run on checkout, and variables that would redirect git.
    let marker = fs::canonicalize(temp.path()).unwrap().join("hook-ran");
    let hook = root.join(".git/hooks/post-checkout");
    fs::write(&hook, format!("#!/bin/sh\ntouch '{}'\n", marker.display())).unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    let mut env: Vec<(String, String)> = std::env::vars().collect();
    env.push(("GIT_DIR".into(), "/nonexistent".into()));
    env.push(("GIT_WORK_TREE".into(), "/nonexistent".into()));
    let git = Git::new(PathBuf::from("git"), &env);

    let repo = git.repository(&root).unwrap().expect("GIT_DIR was ignored");
    let head = repo.head.clone().unwrap();
    git.add_worktree(
        &repo,
        &worktree_path(&temp, "claude-code-4"),
        "agent/claude-code/4",
        &head,
    )
    .unwrap();
    assert!(!marker.exists(), "the post-checkout hook ran");
}

#[test]
fn refuses_revisions_and_branches_it_did_not_make() {
    let (temp, root) = repo();
    let git = git();
    let repo = git.repository(&root).unwrap().unwrap();
    let path = worktree_path(&temp, "x");
    assert!(
        git.add_worktree(&repo, &path, "agent/claude-code/5", "HEAD")
            .is_err()
    );
    assert!(
        git.add_worktree(&repo, &path, "main", &repo.head.clone().unwrap())
            .is_err()
    );
    assert!(git.changes(&root, "--output=/tmp/pwned").is_err());
    assert!(!path.exists());
}

#[test]
fn a_worktree_still_locked_by_its_making_is_discarded() {
    let (temp, root) = repo();
    let git = git();
    let repo = git.repository(&root).unwrap().unwrap();
    let base = repo.head.clone().unwrap();
    let path = worktree_path(&temp, "claude-code-1");
    git.add_worktree(&repo, &path, "agent/claude-code/1", &base)
        .unwrap();
    // As `git worktree add` leaves it when it is killed half way.
    sh_git(
        &root,
        &[
            "worktree",
            "lock",
            "--reason",
            "initializing",
            &path.display().to_string(),
        ],
    );
    assert!(git.remove_worktree(&repo, &path, true).is_err());
    git.discard_worktree(&repo, &path).unwrap();
    git.delete_branch(&repo, "agent/claude-code/1").unwrap();
    assert_eq!(git.worktrees(&repo).unwrap().len(), 1);
}

#[test]
fn changes_are_read_whatever_the_untracked_files_and_the_users_settings() {
    let (temp, root) = repo();
    let git = git();
    let repo = git.repository(&root).unwrap().unwrap();
    let base = repo.head.clone().unwrap();
    let path = worktree_path(&temp, "claude-code-1");
    git.add_worktree(&repo, &path, "agent/claude-code/1", &base)
        .unwrap();
    // Settings that change a diff, and one that would run a command for it.
    let ran = temp.path().join("ran");
    sh_git(&root, &["config", "diff.noprefix", "true"]);
    sh_git(
        &root,
        &[
            "config",
            "diff.secret.textconv",
            &format!("touch '{}' && cat", ran.display()),
        ],
    );
    fs::write(path.join(".gitattributes"), "*.txt diff=secret\n").unwrap();
    fs::write(path.join("notes.txt"), "a note\n").unwrap();
    fs::write(path.join("README.md"), "# changed\n").unwrap();
    // One that cannot be read, and one a diff has nothing for.
    fs::write(path.join("locked.bin"), "x").unwrap();
    fs::set_permissions(path.join("locked.bin"), fs::Permissions::from_mode(0o0)).unwrap();
    std::os::unix::fs::symlink(path.join("src"), path.join("link")).unwrap();

    let changes = git.changes(&path, &base).unwrap();
    assert!(changes.uncommitted && !changes.submodules);
    assert!(changes.diff.contains("+++ b/README.md"), "{}", changes.diff);
    assert!(changes.diff.contains("+++ b/notes.txt"), "{}", changes.diff);
    assert!(changes.files.iter().any(|f| f.path == "locked.bin"));
    assert!(changes.truncated, "the diff does not have every file");
    assert!(
        !ran.exists(),
        "a command from the repository's settings ran"
    );
}

#[test]
fn gits_messages_are_read_in_any_language() {
    let temp = tempfile::tempdir().unwrap();
    let env: Vec<(String, String)> = std::env::vars()
        .filter(|(name, _)| name != "LC_ALL")
        .chain([
            ("LC_ALL".to_owned(), "de_DE.UTF-8".to_owned()),
            ("LANGUAGE".to_owned(), "de".to_owned()),
        ])
        .collect();
    // A git that says what it was given.
    let script = temp.path().join("git");
    fs::write(
        &script,
        "#!/bin/sh\n[ \"$LC_MESSAGES\" = C ] && [ -z \"$LC_ALL$LANGUAGE\" ] && [ \"$LC_CTYPE\" = de_DE.UTF-8 ] \\\n  && echo 'fatal: not a git repository' >&2 || echo 'fatal: kein Git-Repository' >&2\nexit 128\n",
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    runnable(&script);
    let git = Git::new(script, &env);
    assert_eq!(git.repository(temp.path()).unwrap(), None);
}

/// Waits until `script` can be run. On Linux, a process another test thread
/// forked while it was being written holds it open for writing until that
/// process runs its own program, and running the script fails meanwhile
/// ("Text file busy"). Once it ran, nothing can hold it open again.
fn runnable(script: &Path) {
    const TEXT_FILE_BUSY: i32 = 26;
    for _ in 0..200 {
        match Command::new(script).output() {
            Err(error) if error.raw_os_error() == Some(TEXT_FILE_BUSY) => {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            _ => return,
        }
    }
}

//! Workspace commands: the IPC face of `alike-workspace`.
//!
//! The webview cannot name a folder to open. A workspace is either chosen in the
//! native folder picker, or reopened from the recent list, which holds only
//! folders previously chosen that way. Opening one stops the agents that were
//! running in the previous one. Trust is granted only through a native
//! confirmation dialog, so the webview cannot grant it itself. Every other command
//! takes workspace paths, which `alike-workspace` validates and resolves beneath
//! the root.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use alike_agents::{Authorized, Denied, LaunchPlan};
use alike_core::error::{CommandError, ErrorCode};
use alike_core::workspace::{
    DirEntry, FileContent, FileList, FileVersion, RecentWorkspace, SearchEvent, SearchQuery,
    WorkspaceEvent, WorkspaceInfo,
};
use alike_workspace::{
    ApprovalStore, NEW_SPACE_NAME_RULE, NEW_SPACES_FOLDER, RecentWorkspaces, Removal, SearchLimits,
    Space, SpaceStore, TrustStore, Watcher, Workspace, new_space_name,
};
use tauri::ipc::Channel;
use tauri::{State, WebviewWindow};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

use crate::agents::Agents;
use crate::mcp::Mcp;
use crate::terminal::Terminals;

/// Quick open lists at most this many files.
const MAX_LISTED_FILES: usize = 50_000;
/// Longest search text accepted.
const MAX_QUERY_CHARS: usize = 1_000;

/// The open workspace, and what is remembered about workspaces between
/// launches. Managed Tauri state.
#[derive(Default)]
pub struct Workspaces {
    current: Mutex<Option<Open>>,
    stores: Mutex<Option<Stores>>,
    /// Set to cancel the running search.
    search: Mutex<Option<Arc<AtomicBool>>>,
    warnings: Mutex<Vec<String>>,
    /// The app's data directory, where spaces keep their terminals' setup.
    data_dir: Mutex<Option<PathBuf>>,
}

struct Open {
    workspace: Arc<Workspace>,
    _watcher: Watcher,
}

struct Stores {
    recent: RecentWorkspaces,
    trust: TrustStore,
    approvals: ApprovalStore,
    spaces: SpaceStore,
}

impl Workspaces {
    /// Loads the recent list, trust and agent approvals from the app's data
    /// directory. Problems reading them are kept for the frontend to show
    /// (`app_take_warnings`).
    pub fn load_stores(&self, data_dir: &Path) {
        let (recent, recent_warning) =
            RecentWorkspaces::load(data_dir.join("recent-workspaces.json"));
        let (trust, trust_warning) = TrustStore::load(data_dir.join("trusted-workspaces.json"));
        let (approvals, approvals_warning) =
            ApprovalStore::load(data_dir.join("agent-approvals.json"));
        let (spaces, spaces_warning) = SpaceStore::load(data_dir.join("spaces.json"));
        lock(&self.warnings).extend(
            recent_warning
                .into_iter()
                .chain(trust_warning)
                .chain(approvals_warning)
                .chain(spaces_warning),
        );
        *lock(&self.stores) = Some(Stores {
            recent,
            trust,
            approvals,
            spaces,
        });
        *lock(&self.data_dir) = Some(data_dir.to_owned());
    }

    pub(crate) fn data_dir(&self) -> Option<PathBuf> {
        lock(&self.data_dir).clone()
    }

    /// The space of `root` (`None`: no folder open), given its id now if it has
    /// none yet.
    pub(crate) fn space(&self, root: Option<&Path>) -> Result<Space, CommandError> {
        self.with_stores(|s| s.spaces.ensure(root))
    }

    /// Every space with an id.
    pub(crate) fn spaces(&self) -> Vec<Space> {
        self.stores()
            .as_ref()
            .map(|s| s.spaces.list())
            .unwrap_or_default()
    }

    pub(crate) fn add_addons(
        &self,
        root: Option<&Path>,
        addons: &[&str],
    ) -> Result<Space, CommandError> {
        self.with_stores(|s| s.spaces.add(root, addons))
    }

    pub(crate) fn add_addons_to(&self, id: &str, addons: &[&str]) -> Result<Space, CommandError> {
        self.with_stores(|s| s.spaces.add_to(id, addons))
    }

    pub(crate) fn remove_addon(
        &self,
        root: Option<&Path>,
        addon: &str,
    ) -> Result<Space, CommandError> {
        self.with_stores(|s| s.spaces.remove(root, addon))
    }

    /// The open workspace as the webview sees it: its space's id and its trust.
    fn info_of(&self, workspace: &Workspace) -> Result<WorkspaceInfo, CommandError> {
        let root = workspace.root();
        let id = self.space(Some(root))?.id;
        Ok(workspace.info(&id, self.is_trusted(root)))
    }

    /// Keeps a problem for the frontend to show (`app_take_warnings`), once.
    pub fn warn(&self, message: String) {
        let mut warnings = lock(&self.warnings);
        if !warnings.contains(&message) {
            warnings.push(message);
        }
    }

    /// The stores as their files are now: `alike` changes them too (ADR 0022), and
    /// trust taken back there must not count, or come back, here.
    fn stores(&self) -> MutexGuard<'_, Option<Stores>> {
        let mut stores = lock(&self.stores);
        if let Some(s) = stores.as_mut() {
            let warnings = [
                s.recent.reload(),
                s.trust.reload(),
                s.approvals.reload(),
                s.spaces.reload(),
            ];
            for warning in warnings.into_iter().flatten() {
                self.warn(warning);
            }
        }
        stores
    }

    pub fn take_warnings(&self) -> Vec<String> {
        std::mem::take(&mut *lock(&self.warnings))
    }

    pub fn current(&self) -> Option<Arc<Workspace>> {
        lock(&self.current)
            .as_ref()
            .map(|open| open.workspace.clone())
    }

    /// The root of the open workspace, where new terminal sessions start.
    pub fn root(&self) -> Option<PathBuf> {
        self.current().map(|workspace| workspace.root().to_owned())
    }

    /// Forgets the workspace, stops watching it and cancels its search. Called
    /// when the page reloads.
    pub fn close(&self) {
        self.cancel_search();
        lock(&self.current).take();
    }

    /// Whether the user explicitly trusted exactly this folder (ADR 0010).
    pub(crate) fn is_trusted(&self, root: &Path) -> bool {
        self.stores()
            .as_ref()
            .is_some_and(|s| s.trust.is_trusted(root))
    }

    /// Reads the trust store, for checks made elsewhere (MCP servers).
    pub(crate) fn with_trust<T>(&self, f: impl FnOnce(&TrustStore) -> T) -> Option<T> {
        self.stores().as_ref().map(|s| f(&s.trust))
    }

    /// Whether the user approved exactly this agent launch in its workspace.
    pub(crate) fn is_approved(&self, plan: &LaunchPlan) -> bool {
        self.stores()
            .as_ref()
            .is_some_and(|s| s.approvals.is_approved(&plan.approval()))
    }

    /// Whether the agent of this launch is approved in its workspace for any
    /// model configuration, as the Agents view shows it.
    pub(crate) fn is_approved_for_any_provider(&self, plan: &LaunchPlan) -> bool {
        self.stores()
            .as_ref()
            .is_some_and(|s| s.approvals.is_approved_for_any_provider(&plan.approval()))
    }

    /// Allows the launch only if its workspace is trusted and it is approved there
    /// (`alike_agents::authorize`).
    pub(crate) fn authorize<'a>(&self, plan: &'a LaunchPlan) -> Result<Authorized<'a>, Denied> {
        let stores = self.stores();
        let Some(stores) = stores.as_ref() else {
            return Err(Denied::Untrusted(plan.workspace.clone()));
        };
        alike_agents::authorize(plan, &stores.trust, &stores.approvals)
    }

    /// Records the user's approval of this launch in its workspace.
    pub(crate) fn approve(&self, plan: &LaunchPlan) -> Result<(), CommandError> {
        self.with_stores(|s| s.approvals.approve(&plan.approval()))
    }

    pub(crate) fn revoke(&self, root: &Path, agent: &str) -> Result<(), CommandError> {
        self.with_stores(|s| s.approvals.revoke(root, agent))
    }

    fn with_stores<T>(
        &self,
        f: impl FnOnce(&mut Stores) -> Result<T, alike_workspace::Error>,
    ) -> Result<T, CommandError> {
        let mut stores = self.stores();
        let stores = stores.as_mut().ok_or_else(|| {
            CommandError::new(ErrorCode::Internal, "workspace settings are not loaded")
        })?;
        f(stores).map_err(command_error)
    }

    /// Makes `workspace` the open one: watches it, moves it to the front of the
    /// recent list, and reports it with its trust.
    fn install(
        &self,
        workspace: Workspace,
        events: Channel<WorkspaceEvent>,
    ) -> Result<WorkspaceInfo, CommandError> {
        // Sending fails only when the page that opened the workspace is gone; the
        // workspace is closed when the page reloads (see `lib.rs`).
        let watcher = workspace
            .watch(move |event| drop(events.send(event)))
            .map_err(command_error)?;
        let root = workspace.root().to_owned();
        let recorded = self.with_stores(|s| s.recent.record(&root));
        let info = self.info_of(&workspace)?;
        self.cancel_search();
        *lock(&self.current) = Some(Open {
            workspace: Arc::new(workspace),
            _watcher: watcher,
        });
        // The workspace is open either way; failing to remember it is only reported.
        if let Err(error) = recorded {
            self.warn(format!(
                "Could not add {} to Recent: {}",
                root.display(),
                error.message
            ));
        }
        Ok(info)
    }

    fn begin_search(&self) -> Arc<AtomicBool> {
        let cancel = Arc::new(AtomicBool::new(false));
        if let Some(previous) = lock(&self.search).replace(cancel.clone()) {
            previous.store(true, Ordering::Relaxed);
        }
        cancel
    }

    fn cancel_search(&self) {
        if let Some(running) = lock(&self.search).take() {
            running.store(true, Ordering::Relaxed);
        }
    }
}

/// Shows the native folder picker. The chosen folder replaces the open workspace,
/// and changes on disk are reported on `events`. `None` if the user cancels, in
/// which case the current workspace stays open.
///
/// `start` (typed after `/cd` on the welcome screen) only says where the picker
/// starts: `~` is the home folder and a relative path is inside it. The user
/// still chooses the folder in the picker, so the webview cannot open one by
/// itself (ADR 0009).
#[tauri::command]
pub async fn workspace_open(
    start: Option<String>,
    window: WebviewWindow,
    events: Channel<WorkspaceEvent>,
    workspaces: State<'_, Workspaces>,
    agents: State<'_, Agents>,
    terminals: State<'_, Terminals>,
) -> Result<Option<WorkspaceInfo>, CommandError> {
    let mut picker = window
        .dialog()
        .file()
        .set_parent(&window)
        .set_title("Open Folder");
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if let (Some(start), Some(home)) = (start.as_deref(), home.as_deref())
        && let Some(directory) = picker_start(start, home)
    {
        picker = picker.set_directory(directory);
    }
    let picked = picker.blocking_pick_folder();
    let Some(picked) = picked else {
        return Ok(None);
    };
    let path = picked
        .into_path()
        .map_err(|e| CommandError::new(ErrorCode::InvalidInput, format!("unusable folder: {e}")))?;
    let workspace = blocking(move || Workspace::open(&path)).await?;
    let info = workspaces.install(workspace, events)?;
    agents.stop_outside(&terminals, Path::new(&info.root));
    Ok(Some(info))
}

/// Makes a new, empty folder `~/Workspaces/<name>` and opens it as a new space
/// (`/new <name>` on the welcome screen). The webview chooses only the name, a
/// single folder name, never where the folder is; and only a folder made here
/// and now is opened this way, never one that exists (ADR 0009).
#[tauri::command]
pub async fn workspace_create(
    name: String,
    events: Channel<WorkspaceEvent>,
    workspaces: State<'_, Workspaces>,
    agents: State<'_, Agents>,
    terminals: State<'_, Terminals>,
) -> Result<WorkspaceInfo, CommandError> {
    let name = new_space_name(&name)
        .ok_or_else(|| CommandError::new(ErrorCode::InvalidInput, NEW_SPACE_NAME_RULE))?
        .to_owned();
    let parent = crate::agents::home().join(NEW_SPACES_FOLDER);
    let path = parent.join(&name);
    let shown = format!("~/{NEW_SPACES_FOLDER}/{name}");
    let workspace = tauri::async_runtime::spawn_blocking(move || {
        std::fs::create_dir_all(&parent)
            .and_then(|()| std::fs::create_dir(&path))
            .map_err(|e| {
                let code = if e.kind() == std::io::ErrorKind::AlreadyExists {
                    ErrorCode::Conflict
                } else {
                    ErrorCode::Internal
                };
                let reason = if code == ErrorCode::Conflict {
                    "already exists: open it with /cd".to_owned()
                } else {
                    e.to_string()
                };
                CommandError::new(code, format!("{shown} {reason}"))
            })?;
        Workspace::open(&path).map_err(command_error)
    })
    .await
    .map_err(|e| CommandError::new(ErrorCode::Internal, e.to_string()))??;
    let info = workspaces.install(workspace, events)?;
    agents.stop_outside(&terminals, Path::new(&info.root));
    Ok(info)
}

/// Closes the open folder: its agents stop, as when another folder opens, and
/// new terminals start in the home folder. Shells already open stay.
#[tauri::command(async)]
pub fn workspace_close(
    workspaces: State<'_, Workspaces>,
    agents: State<'_, Agents>,
    terminals: State<'_, Terminals>,
) {
    if let Some(root) = workspaces.root() {
        agents.stop_in(&terminals, &root);
    }
    workspaces.close();
}

/// Where the folder picker starts for `/cd <start>`: the folder itself if it
/// exists, else the nearest folder above it that does. `~` is `home`; a
/// relative path is inside `home`. `None` for anything unusable.
fn picker_start(start: &str, home: &Path) -> Option<PathBuf> {
    let start = start.trim();
    if start.is_empty() || start.len() > 4096 || start.chars().any(char::is_control) {
        return None;
    }
    let path = match start.strip_prefix('~') {
        Some("") => home.to_owned(),
        Some(rest) if rest.starts_with('/') => home.join(rest.trim_start_matches('/')),
        // `~user` is someone else's home: not supported.
        Some(_) => return None,
        None if start.starts_with('/') => PathBuf::from(start),
        None => home.join(start),
    };
    path.ancestors().find(|p| p.is_dir()).map(Path::to_owned)
}

/// Reopens a folder from the recent list. Only folders in that list, which the
/// user chose earlier in the native picker, can be opened this way. A folder that
/// no longer exists is removed from the list.
#[tauri::command]
pub async fn workspace_open_recent(
    root: String,
    events: Channel<WorkspaceEvent>,
    workspaces: State<'_, Workspaces>,
    agents: State<'_, Agents>,
    terminals: State<'_, Terminals>,
) -> Result<WorkspaceInfo, CommandError> {
    let path = PathBuf::from(&root);
    if !workspaces.with_stores(|s| Ok(s.recent.contains(&path)))? {
        return Err(CommandError::new(
            ErrorCode::PermissionDenied,
            "only folders opened before can be reopened; use Open Folder",
        ));
    }
    let opening = path.clone();
    let reopened = tauri::async_runtime::spawn_blocking(move || Workspace::reopen(&opening))
        .await
        .map_err(|e| CommandError::new(ErrorCode::Internal, e.to_string()))?;
    match reopened {
        Ok(workspace) => {
            let info = workspaces.install(workspace, events)?;
            agents.stop_outside(&terminals, Path::new(&info.root));
            Ok(info)
        }
        // Gone, no longer a folder, or now a different folder: not worth keeping.
        Err(
            error @ (alike_workspace::Error::NotFound(_)
            | alike_workspace::Error::InvalidPath { .. }
            | alike_workspace::Error::Moved { .. }),
        ) => {
            workspaces.with_stores(|s| s.recent.remove(&path))?;
            let reason = if matches!(error, alike_workspace::Error::Moved { .. }) {
                error.to_string()
            } else {
                format!("{root} no longer exists")
            };
            Err(CommandError::new(
                command_error(error).code,
                format!(
                    "{reason}, so it was removed from Recent. Use Open Folder to choose it again."
                ),
            ))
        }
        // Anything else (for example macOS privacy settings denying access) may
        // pass; the folder stays in the list.
        Err(error) => Err(command_error(error)),
    }
}

#[tauri::command(async)]
pub fn workspace_recent(
    workspaces: State<'_, Workspaces>,
) -> Result<Vec<RecentWorkspace>, CommandError> {
    workspaces.with_stores(|s| {
        Ok(s.recent
            .list()
            .into_iter()
            .map(|recent| RecentWorkspace {
                id: s
                    .spaces
                    .get(Some(Path::new(&recent.root)))
                    .map(|space| space.id),
                ..recent
            })
            .collect())
    })
}

/// Removes a folder from the recent list. Its trust is not changed.
#[tauri::command(async)]
pub fn workspace_forget_recent(
    root: String,
    workspaces: State<'_, Workspaces>,
) -> Result<(), CommandError> {
    workspaces.with_stores(|s| s.recent.remove(Path::new(&root)))
}

/// Trusts or stops trusting the open workspace. Trusting asks for confirmation in
/// a native dialog, which the webview cannot answer on the user's behalf; removing
/// trust never needs confirmation, and also removes the folder's agent approvals
/// and stops its running agents. Returns the workspace with its trust as it now
/// is (unchanged if the user declined).
#[tauri::command]
pub async fn workspace_set_trust(
    trusted: bool,
    window: WebviewWindow,
    workspaces: State<'_, Workspaces>,
    agents: State<'_, Agents>,
    terminals: State<'_, Terminals>,
    mcp: State<'_, Mcp>,
) -> Result<WorkspaceInfo, CommandError> {
    let workspace = current(&workspaces)?;
    let root = workspace.root().to_owned();
    if trusted && !workspaces.is_trusted(&root) {
        let confirmed = window
            .dialog()
            .message(format!(
                "{}\n\nAgents and MCP servers run only in folders you trust. Trust a folder only \
                 if you trust the code in it: a repository can hold files that try to steer an \
                 agent. You can remove trust at any time.",
                root.display()
            ))
            .title(format!("Trust “{}”?", workspaces.info_of(&workspace)?.name))
            .kind(MessageDialogKind::Warning)
            .buttons(MessageDialogButtons::OkCancelCustom(
                "Trust".into(),
                "Cancel".into(),
            ))
            .parent(&window)
            .blocking_show();
        if !confirmed {
            return workspaces.info_of(&workspace);
        }
    }
    workspaces.with_stores(|s| s.trust.set(&root, trusted))?;
    if !trusted {
        // Nothing keeps running in a folder the user no longer trusts, whatever
        // becomes of its approvals.
        agents.stop_in(&terminals, &root);
        // Without trust, approvals mean nothing; they are not kept for later.
        let agent_approvals = workspaces.with_stores(|s| s.approvals.revoke_all(&root));
        let mcp_approvals = mcp.revoke_all(&root);
        for error in [agent_approvals.err(), mcp_approvals.err()]
            .into_iter()
            .flatten()
        {
            workspaces.warn(format!(
                "{} is no longer trusted, but its approvals could not all be removed: {}",
                root.display(),
                error.message
            ));
        }
    }
    workspaces.info_of(&workspace)
}

/// Searches the workspace, streaming each file's matches and then a summary on
/// `events`. Starting a search cancels the previous one.
#[tauri::command]
pub async fn workspace_search(
    query: SearchQuery,
    events: Channel<SearchEvent>,
    workspaces: State<'_, Workspaces>,
) -> Result<(), CommandError> {
    if query.text.chars().count() > MAX_QUERY_CHARS {
        return Err(CommandError::new(
            ErrorCode::InvalidInput,
            format!("search text is longer than {MAX_QUERY_CHARS} characters"),
        ));
    }
    let workspace = current(&workspaces)?;
    let cancel = workspaces.begin_search();
    blocking(move || {
        let summary =
            workspace.search(&query, SearchLimits::default(), &cancel, |path, matches| {
                // A closed page stops listening; the search is cancelled on reload.
                let _ = events.send(SearchEvent::File { path, matches });
            })?;
        let _ = events.send(SearchEvent::Done(summary));
        Ok(())
    })
    .await
}

#[tauri::command]
pub fn workspace_search_cancel(workspaces: State<'_, Workspaces>) {
    workspaces.cancel_search();
}

#[tauri::command]
pub async fn workspace_list_dir(
    path: String,
    workspaces: State<'_, Workspaces>,
) -> Result<Vec<DirEntry>, CommandError> {
    run(&workspaces, move |w| w.list_dir(&path)).await
}

#[tauri::command]
pub async fn workspace_read_file(
    path: String,
    workspaces: State<'_, Workspaces>,
) -> Result<FileContent, CommandError> {
    run(&workspaces, move |w| w.read_text(&path)).await
}

#[tauri::command]
pub async fn workspace_file_version(
    path: String,
    workspaces: State<'_, Workspaces>,
) -> Result<Option<FileVersion>, CommandError> {
    run(&workspaces, move |w| w.file_version(&path)).await
}

/// Saves a file. With `expected`, fails with `conflict` if the file on disk is no
/// longer that version; with `None`, overwrites.
#[tauri::command]
pub async fn workspace_write_file(
    path: String,
    text: String,
    expected: Option<FileVersion>,
    workspaces: State<'_, Workspaces>,
) -> Result<FileVersion, CommandError> {
    run(&workspaces, move |w| {
        w.write_text(&path, &text, expected.as_ref())
    })
    .await
}

#[tauri::command]
pub async fn workspace_create_file(
    path: String,
    workspaces: State<'_, Workspaces>,
) -> Result<(), CommandError> {
    run(&workspaces, move |w| w.create_file(&path)).await
}

#[tauri::command]
pub async fn workspace_create_dir(
    path: String,
    workspaces: State<'_, Workspaces>,
) -> Result<(), CommandError> {
    run(&workspaces, move |w| w.create_dir(&path)).await
}

#[tauri::command]
pub async fn workspace_rename(
    from: String,
    to: String,
    workspaces: State<'_, Workspaces>,
) -> Result<(), CommandError> {
    run(&workspaces, move |w| w.rename(&from, &to)).await
}

/// Moves the entry to the Trash, so a mistaken delete can be undone in Finder.
#[tauri::command]
pub async fn workspace_delete(
    path: String,
    workspaces: State<'_, Workspaces>,
) -> Result<(), CommandError> {
    run(&workspaces, move |w| w.delete(&path, Removal::ToTrash)).await
}

#[tauri::command]
pub async fn workspace_list_files(
    workspaces: State<'_, Workspaces>,
) -> Result<FileList, CommandError> {
    run(&workspaces, |w| w.list_files(MAX_LISTED_FILES)).await
}

fn current(workspaces: &Workspaces) -> Result<Arc<Workspace>, CommandError> {
    workspaces
        .current()
        .ok_or_else(|| CommandError::new(ErrorCode::NotFound, "no workspace is open"))
}

/// Runs a filesystem operation on the open workspace, on a blocking thread, so
/// large reads and writes never hold up the IPC runtime.
async fn run<T: Send + 'static>(
    workspaces: &Workspaces,
    operation: impl FnOnce(&Workspace) -> Result<T, alike_workspace::Error> + Send + 'static,
) -> Result<T, CommandError> {
    let workspace = current(workspaces)?;
    blocking(move || operation(&workspace)).await
}

async fn blocking<T: Send + 'static>(
    operation: impl FnOnce() -> Result<T, alike_workspace::Error> + Send + 'static,
) -> Result<T, CommandError> {
    tauri::async_runtime::spawn_blocking(operation)
        .await
        .map_err(|e| CommandError::new(ErrorCode::Internal, e.to_string()))?
        .map_err(command_error)
}

pub(crate) fn command_error(error: alike_workspace::Error) -> CommandError {
    use alike_workspace::Error;
    let code = match &error {
        Error::InvalidPath { .. }
        | Error::NotText(_)
        | Error::TooLarge { .. }
        | Error::InvalidQuery(_) => ErrorCode::InvalidInput,
        Error::NotFound(_) => ErrorCode::NotFound,
        Error::AlreadyExists(_) => ErrorCode::AlreadyExists,
        Error::PermissionDenied { .. } | Error::Moved { .. } => ErrorCode::PermissionDenied,
        Error::Conflict { .. } => ErrorCode::Conflict,
        Error::Io { .. } => ErrorCode::Internal,
    };
    CommandError::new(code, error.to_string())
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::picker_start;

    #[test]
    fn the_picker_starts_where_cd_points_or_the_nearest_folder_above() {
        let temp = std::env::temp_dir().join(format!("alike-picker-start-{}", std::process::id()));
        let home = temp.join("home");
        std::fs::create_dir_all(home.join("projects/app")).unwrap();
        let start = |s: &str| picker_start(s, &home);
        assert_eq!(start("~"), Some(home.clone()));
        assert_eq!(start("~/projects/app"), Some(home.join("projects/app")));
        assert_eq!(start("projects/app"), Some(home.join("projects/app")));
        assert_eq!(
            start(&home.join("projects").display().to_string()),
            Some(home.join("projects"))
        );
        // A folder that does not exist yet: where it would be.
        assert_eq!(start("~/projects/new-app"), Some(home.join("projects")));
        for unusable in ["", "   ", "~root/x", "a\u{7}b"] {
            assert_eq!(start(unusable), None, "{unusable:?}");
        }
        let _ = std::fs::remove_dir_all(temp);
    }
}

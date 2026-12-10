//! Add-on and space commands (ADR 0019): the IPC face of `alike-addons`.
//!
//! The webview names add-ons and spaces by id only. What an add-on installs and
//! runs is defined in `alike-addons`, never sent by the webview. Installing asks
//! first in a native dialog that shows the exact commands, which the webview
//! cannot answer; the install then runs once, in a terminal the user watches.
//! A space's terminals start with its add-ons (`terminal_env`); other spaces'
//! terminals, and the user's own shell files, are unchanged.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use alike_addons::{ADDONS, Addon, Mac, install_script, shown, with_requirements};
use alike_agents::environment::var;
use alike_core::addon::{AddonAddResult, AddonList, AddonReach, AddonStatus, SpaceInfo};
use alike_core::error::{CommandError, ErrorCode};
use alike_core::terminal::{TerminalExit, TerminalInfo, TerminalSize};
use alike_pty::{Environment, Program, Session, SessionEvents};
use alike_workspace::{Space, is_space_id};
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, State, WebviewWindow};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

use crate::agents::{Agents, home};
use crate::terminal::{ChannelEvents, Terminals, command_error, info};
use crate::workspace::Workspaces;

/// Installs the user confirmed, until their terminal starts. Managed Tauri state.
#[derive(Default)]
pub struct Addons {
    pending: Mutex<HashMap<u32, Pending>>,
    next: AtomicU32,
    /// The terminals installs run in.
    installing: Mutex<Vec<Weak<Session>>>,
}

impl Addons {
    /// Whether an install is running, so quitting would end it. Its commands are
    /// in its terminal's own process group, so it does not look busy.
    pub fn any_installing(&self) -> bool {
        let mut installing = lock(&self.installing);
        installing.retain(|session| session.upgrade().is_some_and(|s| !s.has_exited()));
        !installing.is_empty()
    }
}

/// A confirmed install: what it runs, and the space it adds to when it ends well.
struct Pending {
    addons: Vec<&'static str>,
    root: Option<PathBuf>,
    script: String,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What is on this Mac, from the user's login environment (read once and kept,
/// or again with `refresh`).
fn mac(app: &AppHandle, refresh: bool) -> Mac {
    let environment = app.state::<Agents>().environment(refresh);
    Mac {
        home: home(),
        path: var(&environment.vars, "PATH").map(str::to_owned),
        config_home: var(&environment.vars, "XDG_CONFIG_HOME").map(str::to_owned),
    }
}

fn zsh() -> bool {
    alike_addons::is_zsh(&alike_pty::user_shell())
}

/// Whether an add-on of `space` is on in its new terminals.
/// The space with no folder is the user's home, which is theirs: it counts as
/// trusted for add-ons. A folder counts only once the user trusted it.
fn trusted(workspaces: &Workspaces, root: Option<&Path>) -> bool {
    root.is_none_or(|root| workspaces.is_trusted(root))
}

fn space_info(space: &Space) -> SpaceInfo {
    SpaceInfo {
        id: space.id.clone(),
        name: space.root.as_deref().map_or_else(
            || "Home".to_owned(),
            |root| {
                root.file_name().map_or_else(
                    || root.display().to_string(),
                    |n| n.to_string_lossy().into_owned(),
                )
            },
        ),
        root: space.root.as_ref().map(|r| r.display().to_string()),
        addons: space.addons.clone(),
    }
}

fn list(app: &AppHandle, refresh: bool) -> Result<AddonList, CommandError> {
    let workspaces = app.state::<Workspaces>();
    let root = workspaces.root();
    let space = workspaces.space(root.as_deref())?;
    let mac = mac(app, refresh);
    let trusted = trusted(&workspaces, root.as_deref());
    let zsh = zsh();
    let startup = if zsh {
        alike_addons::startup_text(&home())
    } else {
        String::new()
    };
    let addons = ADDONS
        .iter()
        .map(|addon| {
            let installed = mac.installed(addon);
            let added = space.addons.iter().any(|a| a == addon.id);
            AddonStatus {
                id: addon.id.to_owned(),
                name: addon.name.to_owned(),
                description: addon.description.to_owned(),
                usage: addon.usage.map(str::to_owned),
                group: addon.group,
                reach: addon.reach,
                requires: addon.requires.iter().map(|r| (*r).to_owned()).collect(),
                installed,
                added,
                needs_trust: addon.needs_trust,
                active: added && alike_addons::active(addon, &mac, trusted, zsh),
                in_your_shell: zsh && alike_addons::in_your_shell(addon, &startup),
                install: if installed {
                    Vec::new()
                } else {
                    mac.install_commands(&with_requirements([addon.id]))
                        .map(|commands| commands.iter().map(|c| shown(c)).collect())
                        .unwrap_or_default()
                },
            }
        })
        .collect();
    Ok(AddonList {
        space: space_info(&space),
        homebrew: mac.brew().is_some(),
        shell: alike_pty::user_shell(),
        shell_supported: zsh,
        addons,
    })
}

async fn blocking<T: Send + 'static>(
    app: &AppHandle,
    f: impl FnOnce(&AppHandle) -> Result<T, CommandError> + Send + 'static,
) -> Result<T, CommandError> {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || f(&app))
        .await
        .map_err(|e| CommandError::new(ErrorCode::Internal, e.to_string()))?
}

fn unknown(id: &str) -> CommandError {
    CommandError::new(ErrorCode::InvalidInput, format!("unknown add-on {id:?}"))
}

/// Every add-on, and its state in the open space. With `refresh`, the login
/// environment is read again first (after installing something outside the app).
#[tauri::command]
pub async fn addon_list(refresh: bool, app: AppHandle) -> Result<AddonList, CommandError> {
    blocking(&app, move |app| list(app, refresh)).await
}

/// Adds an add-on, with what it requires, to the open space. If something it
/// needs is not installed, a native dialog shows the commands that install it;
/// once the user confirms, the result carries a token for `addon_install`.
#[tauri::command]
pub async fn addon_add(
    id: String,
    window: WebviewWindow,
    app: AppHandle,
) -> Result<AddonAddResult, CommandError> {
    let addon = alike_addons::find(&id).ok_or_else(|| unknown(&id))?;
    let (space, commands) = blocking(&app, move |app| {
        let workspaces = app.state::<Workspaces>();
        let space = workspaces.space(workspaces.root().as_deref())?;
        let set = with_requirements([addon.id]);
        let commands = mac(app, false)
            .install_commands(&set)
            .map_err(|missing| CommandError::new(ErrorCode::NotFound, missing.to_string()))?;
        if commands.is_empty() {
            let ids: Vec<&str> = set.iter().map(|a| a.id).collect();
            workspaces.add_addons(space.root.as_deref(), &ids)?;
        }
        Ok((space, commands))
    })
    .await?;
    if commands.is_empty() {
        return Ok(AddonAddResult::Added {
            list: blocking(&app, |app| list(app, false)).await?,
        });
    }

    let space_name = space_info(&space).name;
    let lines: Vec<String> = commands
        .iter()
        .map(|c| format!("    {}", shown(c)))
        .collect();
    let reach = match addon.reach {
        AddonReach::Space => format!("It then turns on in {space_name}'s new terminals only."),
        AddonReach::Mac => format!(
            "It is a program for your whole Mac; it is added to {space_name}'s set of add-ons."
        ),
    };
    let confirmed = window
        .dialog()
        .message(format!(
            "It is installed first, in a terminal tab where you can watch it:\n\n{}\n\n\
             Homebrew downloads it from its own sources. {reach}",
            lines.join("\n")
        ))
        .title(format!("Add {} to {space_name}?", addon.name))
        .kind(MessageDialogKind::Info)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "Install".into(),
            "Cancel".into(),
        ))
        .parent(&window)
        .blocking_show();
    if !confirmed {
        return Ok(AddonAddResult::Cancelled);
    }
    let addons = app.state::<Addons>();
    let token = addons.next.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
    lock(&addons.pending).insert(
        token,
        Pending {
            addons: with_requirements([addon.id]).iter().map(|a| a.id).collect(),
            root: space.root,
            script: install_script(&commands),
        },
    );
    Ok(AddonAddResult::Install {
        token,
        name: addon.name.to_owned(),
    })
}

/// Runs a confirmed install, once, in a new terminal session in the home folder.
/// When it ends well and everything is installed, the add-ons are added to the
/// space they were confirmed for. Output and exit arrive on `events` as for
/// `terminal_create`.
#[tauri::command]
pub async fn addon_install(
    token: u32,
    size: TerminalSize,
    events: Channel,
    app: AppHandle,
) -> Result<TerminalInfo, CommandError> {
    let pending = lock(&app.state::<Addons>().pending)
        .remove(&token)
        .ok_or_else(|| {
            CommandError::new(
                ErrorCode::NotFound,
                "this install already ran; add the add-on again to run it again",
            )
        })?;
    blocking(&app, move |app| {
        let environment = app.state::<Agents>().environment(false);
        let program = Program::Exec {
            program: "/bin/sh".into(),
            args: vec!["-c".into(), pending.script.clone().into()],
            cwd: Some(home()),
            env: Environment::Exactly(environment.vars.clone()),
        };
        let events = Arc::new(InstallEvents {
            channel: ChannelEvents(events),
            app: app.clone(),
            pending,
        });
        let session = app
            .state::<Terminals>()
            .sessions()
            .spawn(&program, size, events)
            .map_err(command_error)?;
        lock(&app.state::<Addons>().installing).push(Arc::downgrade(&session));
        Ok(info(&session))
    })
    .await
}

/// An install's terminal events; when it ends well, the add-ons are added.
struct InstallEvents {
    channel: ChannelEvents,
    app: AppHandle,
    pending: Pending,
}

impl SessionEvents for InstallEvents {
    fn output(&self, bytes: Vec<u8>) {
        self.channel.output(bytes);
    }

    fn error(&self, message: String) {
        self.channel.error(message);
    }

    fn exited(&self, exit: TerminalExit) {
        if exit.code == 0 && exit.signal.is_none() {
            // Read again: what was installed may have changed the login PATH.
            let mac = mac(&self.app, true);
            let addons: Vec<&'static Addon> = self
                .pending
                .addons
                .iter()
                .filter_map(|id| alike_addons::find(id))
                .collect();
            if addons.iter().all(|a| mac.installed(a)) {
                let ids: Vec<&str> = addons.iter().map(|a| a.id).collect();
                let workspaces = self.app.state::<Workspaces>();
                if let Err(error) = workspaces.add_addons(self.pending.root.as_deref(), &ids) {
                    workspaces.warn(format!(
                        "Could not add {}: {}",
                        ids.join(", "),
                        error.message
                    ));
                }
            }
        }
        // Last, so the webview hears of the end once the add-on is added.
        self.channel.exited(exit);
    }
}

/// Takes an add-on out of the open space. Nothing is uninstalled: other spaces
/// may use it.
#[tauri::command]
pub async fn addon_remove(id: String, app: AppHandle) -> Result<AddonList, CommandError> {
    alike_addons::find(&id).ok_or_else(|| unknown(&id))?;
    blocking(&app, move |app| {
        let workspaces = app.state::<Workspaces>();
        workspaces.remove_addon(workspaces.root().as_deref(), &id)?;
        list(app, false)
    })
    .await
}

/// Every space with an id: the one with no folder first.
#[tauri::command(async)]
pub fn space_list(workspaces: State<'_, Workspaces>) -> Vec<SpaceInfo> {
    workspaces.spaces().iter().map(space_info).collect()
}

/// Gives another space add-ons of the open one (`/share`): they are added to
/// what it has. Only add-ons the open space has can be shared.
#[tauri::command(async)]
pub fn space_share(
    to: String,
    addons: Vec<String>,
    workspaces: State<'_, Workspaces>,
) -> Result<SpaceInfo, CommandError> {
    let from = workspaces.space(workspaces.root().as_deref())?;
    if !is_space_id(&to) || workspaces.spaces().iter().all(|s| s.id != to) {
        return Err(CommandError::new(
            ErrorCode::NotFound,
            format!("no space has the id {to:?}"),
        ));
    }
    if to == from.id {
        return Err(CommandError::new(
            ErrorCode::InvalidInput,
            "that is this space; choose another one to share with",
        ));
    }
    if addons.is_empty() {
        return Err(CommandError::new(
            ErrorCode::InvalidInput,
            "choose at least one add-on to share",
        ));
    }
    if let Some(stranger) = addons.iter().find(|a| !from.addons.contains(a)) {
        return Err(CommandError::new(
            ErrorCode::InvalidInput,
            format!("{stranger:?} is not an add-on of this space"),
        ));
    }
    let ids: Vec<&str> = addons.iter().map(String::as_str).collect();
    Ok(space_info(&workspaces.add_addons_to(&to, &ids)?))
}

/// The variables a new terminal of the space of `root` starts with: its id, and its
/// active add-ons, whose zsh files are written to the space's own folder in the
/// app's data directory. A problem leaves the terminal as it would be without
/// add-ons, and is reported (`app_take_warnings`).
pub(crate) fn terminal_env(app: &AppHandle, root: Option<&Path>) -> Vec<(String, String)> {
    let workspaces = app.state::<Workspaces>();
    let space = match workspaces.space(root) {
        Ok(space) => space,
        Err(error) => {
            workspaces.warn(format!("This terminal has no add-ons: {}", error.message));
            return Vec::new();
        }
    };
    let only_id = || vec![("ALIKE_SPACE".to_owned(), space.id.clone())];
    // Only a space with add-ons, or programs turned off, needs what is on the Mac.
    if space.addons.is_empty() && space.off.is_empty() {
        return only_id();
    }
    let Some(data_dir) = workspaces.data_dir() else {
        return only_id();
    };
    let title = format!("{} ({})", space_info(&space).name, space.id);
    let (env, problem) = alike_addons::terminal_env(
        &alike_addons::SpaceTerminal {
            id: &space.id,
            title: &title,
            addons: &space.addons,
            off: &space.off,
            trusted: trusted(&workspaces, root),
        },
        &mac(app, false),
        zsh(),
        &data_dir,
    );
    if let Some(problem) = problem {
        workspaces.warn(problem);
    }
    env
}

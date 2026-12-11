//! `alike` in the user's terminal (ADR 0024): it attaches to the background
//! `alike`, starting it if none runs (`server.rs`), and relays. Keys, the mouse,
//! pastes and the terminal's size go there; what to draw comes back and is
//! written to the terminal as it is. Closing the terminal ends only this
//! process: the spaces, shells and agents keep running.

use std::fs::{File, OpenOptions};
use std::io::{self, BufReader, IsTerminal, Write, stdout};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crossterm::cursor::{SetCursorStyle, Show};
use crossterm::event::{self, DisableBracketedPaste, EnableBracketedPaste};
use crossterm::execute;
use crossterm::style::Print;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};

use alike_agents::discovery::find_executable;
use alike_git::Git;

use crate::server::{self, Paths};
use crate::theme;
use crate::welcome;
use crate::wire::{self, Exit, Hello, PROTOCOL, ToClient, ToServer};
use crate::{migrate, services};

/// Set in the background `alike`'s environment, so every program it starts
/// has it: `alike` in one of its panes would attach to itself.
const INSIDE: &str = "ALIKE_INSIDE";

/// How long the background `alike` may take to start.
const START_TIMEOUT: Duration = Duration::from_secs(10);

/// Mouse reports: presses and releases (1000), drags (1002), in SGR form
/// (1006). Not every movement (1003), which would wake alike at each one.
const MOUSE_ON: &str = "\x1b[?1000h\x1b[?1002h\x1b[?1006h";
const MOUSE_OFF: &str = "\x1b[?1006l\x1b[?1002l\x1b[?1000l";

/// The terminal's own background and cursor colors, as they were before the
/// background `alike` set the app's (OSC 111 and 112).
const COLORS_BACK: &str = "\x1b]111\x07\x1b]112\x07";

pub fn run(folder: Option<String>) -> ExitCode {
    if !io::stdin().is_terminal() || !stdout().is_terminal() {
        eprintln!("alike: needs a terminal: run it in Terminal, iTerm2, Ghostty or the like.");
        return ExitCode::FAILURE;
    }
    if std::env::var_os(INSIDE).is_some() {
        eprintln!("alike: this terminal is inside alike already. Ctrl-g h shows its Welcome.");
        return ExitCode::FAILURE;
    }
    let home = std::env::home_dir().unwrap_or_else(|| "/".into());
    let paths = Paths::new(&home);
    if let Err(code) = move_from_x8ai(&home, &paths) {
        return code;
    }
    let stream = match connect(&paths, &home) {
        Ok(stream) => stream,
        Err(error) => {
            eprintln!("alike: {error}");
            return ExitCode::FAILURE;
        }
    };
    match attach(stream, folder, &home) {
        Ok(Some(Exit { message, code })) => {
            if let Some(message) = message {
                if code == 0 {
                    println!("{message}");
                } else {
                    eprintln!("alike: {message}");
                }
            }
            ExitCode::from(code)
        }
        Ok(None) => {
            eprintln!(
                "alike: the background alike stopped unexpectedly. What it said is in {}.",
                welcome::tilde(&paths.log, &home)
            );
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("alike: {error}");
            ExitCode::FAILURE
        }
    }
}

/// The first start after x8ai became alike: what x8ai left moves to alike's
/// places before the background `alike` opens them (ADR 0029). Not while an
/// `alike` runs, which has opened them already, nor while x8ai does.
fn move_from_x8ai(home: &Path, paths: &Paths) -> Result<(), ExitCode> {
    let Some(places) = migrate::Places::here(home) else {
        return Ok(());
    };
    if !places.pending() || !matches!(paths.running(), Ok(None)) {
        return Ok(());
    }
    if !matches!(migrate::x8ai_server(home).running(), Ok(None)) {
        eprintln!(
            "alike: x8ai, as alike was called before, is still running in the background. \
             `alike --stop` stops it, with its shells and agents; then run alike again."
        );
        return Err(ExitCode::FAILURE);
    }
    println!("x8ai is now alike: moving what x8ai kept.");
    let keys = services::x8ai_keys();
    if keys.iter().any(|keys| {
        keys.x8ai
            .accounts()
            .is_ok_and(|accounts| !accounts.is_empty())
    }) {
        println!(
            "macOS may ask for your login password, to let alike use x8ai's keys in the Keychain."
        );
    }
    let report = migrate::run(&places, &keys, git().as_ref());
    if !report.moved.is_empty() {
        println!("Moved:");
        for line in &report.moved {
            println!("  {line}");
        }
    }
    if !report.left.is_empty() {
        println!("Left where it was:");
        for line in &report.left {
            println!("  {line}");
        }
        print!("Press Enter to go on. ");
        let _ = stdout().flush();
        let _ = io::stdin().read_line(&mut String::new());
    }
    Ok(())
}

/// The user's `git`, with this terminal's environment.
fn git() -> Option<Git> {
    let env: Vec<(String, String)> = std::env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .collect();
    let path = env
        .iter()
        .find(|(name, _)| name == "PATH")
        .map(|(_, v)| v.as_str());
    let program = find_executable("git", path)
        .or_else(|| Some(PathBuf::from("/usr/bin/git")).filter(|p| p.is_file()))?;
    Some(Git::new(program, &env))
}

/// Connects to the background `alike`, starting one if none answers.
fn connect(paths: &Paths, home: &Path) -> io::Result<UnixStream> {
    if let Ok(stream) = UnixStream::connect(&paths.socket) {
        return Ok(stream);
    }
    paths.make()?;
    let log = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .mode(0o600)
        .open(&paths.log)?;
    let deadline = Instant::now() + START_TIMEOUT;
    let mut child: Option<Child> = None;
    loop {
        if let Ok(stream) = UnixStream::connect(&paths.socket) {
            return Ok(stream);
        }
        let start = match child.as_mut().map(Child::try_wait).transpose()? {
            None => true,
            Some(None) => false,
            // Another one held the lock, and may be ending: try again.
            Some(Some(status)) if status.success() => true,
            Some(Some(status)) => {
                return Err(io::Error::other(format!(
                    "could not start the background alike ({status}). What it said is in {}.",
                    welcome::tilde(&paths.log, home)
                )));
            }
        };
        if Instant::now() >= deadline {
            return Err(io::Error::other(format!(
                "the background alike did not start in time. What it said is in {}.",
                welcome::tilde(&paths.log, home)
            )));
        }
        if start {
            child = Some(spawn(home, &log)?);
        }
        thread::sleep(Duration::from_millis(20));
    }
}

/// Starts the background `alike`: this program, with nothing of the terminal.
/// It takes this environment, which agents and shells get (ADR 0022).
fn spawn(home: &Path, log: &File) -> io::Result<Child> {
    Command::new(std::env::current_exe()?)
        .arg(server::FLAG)
        .env(INSIDE, "1")
        .current_dir(home)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log.try_clone()?)
        .spawn()
}

/// Says hello, takes over the terminal, and relays until told to end.
/// `None` when the background `alike` went away without a word.
fn attach(stream: UnixStream, folder: Option<String>, home: &Path) -> io::Result<Option<Exit>> {
    let hello = Hello {
        protocol: PROTOCOL,
        version: env!("CARGO_PKG_VERSION").to_owned(),
        cwd: std::env::current_dir().unwrap_or_else(|_| home.to_owned()),
        folder,
        size: crossterm::terminal::size().unwrap_or((80, 24)),
        truecolor: theme::truecolor_here(),
    };
    let mut writer = stream.try_clone()?;
    wire::send(&mut writer, &ToServer::Hello(hello))?;

    enter()?;
    // Reading the terminal on a thread of its own; if that fails, this
    // terminal lets go, and everything keeps running.
    let failed: Arc<Mutex<Option<String>>> = Arc::default();
    {
        let failed = Arc::clone(&failed);
        thread::spawn(move || {
            loop {
                match event::read() {
                    Ok(event) => {
                        if wire::send(&mut writer, &ToServer::Input(event)).is_err() {
                            return;
                        }
                    }
                    Err(error) => {
                        *failed.lock().unwrap_or_else(|e| e.into_inner()) = Some(error.to_string());
                        let _ = writer.shutdown(std::net::Shutdown::Both);
                        return;
                    }
                }
            }
        });
    }
    let mut reader = BufReader::new(stream);
    let mut out = stdout().lock();
    let result = loop {
        match wire::receive_from_server(&mut reader) {
            Ok(Some(ToClient::Draw(bytes))) => {
                if let Err(error) = out.write_all(&bytes).and_then(|()| out.flush()) {
                    break Err(error);
                }
            }
            Ok(Some(ToClient::Exit(exit))) => break Ok(Some(exit)),
            Ok(None) | Err(_) => break Ok(None),
        }
    };
    drop(out);
    leave();
    if let Some(error) = failed.lock().unwrap_or_else(|e| e.into_inner()).take() {
        return Err(io::Error::other(format!(
            "could not read the terminal: {error}. alike keeps running: run alike to come back to it."
        )));
    }
    result
}

/// Takes over the terminal: raw mode, the alternate screen, pastes marked as
/// pastes, and the mouse. A panic gives it back first, so its message is readable.
fn enter() -> io::Result<()> {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        leave();
        previous(info);
    }));
    enable_raw_mode()?;
    execute!(
        stdout(),
        EnterAlternateScreen,
        EnableBracketedPaste,
        Print(MOUSE_ON)
    )
}

/// Gives the terminal back as it was.
fn leave() {
    let _ = disable_raw_mode();
    let _ = execute!(
        stdout(),
        Print(MOUSE_OFF),
        Print(COLORS_BACK),
        DisableBracketedPaste,
        SetCursorStyle::DefaultUserShape,
        LeaveAlternateScreen,
        Show
    );
    let _ = stdout().flush();
}

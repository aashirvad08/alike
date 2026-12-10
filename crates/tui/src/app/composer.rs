//! The context composer (ADR 0027): which sessions give context, which one
//! receives it, what of each, a note, and the exact text, shown before it is
//! pasted into the receiving agent's input. The text is the app's
//! (`crate::context`). Nothing is sent before the last question's `y`, and
//! nothing is submitted: the user presses Enter in the agent.

use alacritty_terminal::term::TermMode;
use alike_agents::{AgentSession, SessionState};
use alike_core::agent::AgentSessionId;

use super::{App, Ask, Dialog, Question};
use crate::context::{self, MAX_OUTPUT_LINES, Source};
use crate::dialog::{Field, Form, FormFor, PickFor, PickOption, Picker};
use crate::keys;
use crate::space::Kind;

/// Lines of the text the last question shows.
const PREVIEW_LINES: usize = 14;

/// What the composer has gathered so far.
#[derive(Debug, Clone, Default)]
pub struct Composer {
    pub receiver: Option<AgentSessionId>,
    pub sources: Vec<AgentSessionId>,
    pub changes: bool,
    pub diff: bool,
    pub output: bool,
}

impl App {
    /// `/get [agent]` and `/give [agent]` on the Welcome: context for, or
    /// from, that agent's session in the open space. Without a name, the
    /// focused agent's, or the only session.
    pub(super) fn context_command(&mut self, give: bool, agent: &str) {
        let word = if give { "/give" } else { "/get" };
        let Some(root) = self.current.root.clone() else {
            self.complain("Open a folder with agent sessions first: /cd <folder>.");
            return;
        };
        let sessions = self.agents.sessions_in(&root);
        if sessions.is_empty() {
            self.complain("No agent session in this space yet: Ctrl-g a launches one.");
            return;
        }
        let chosen: Vec<&AgentSession> = if agent.trim().is_empty() {
            let focused =
                self.view()
                    .and_then(|v| v.focused_slot())
                    .and_then(|slot| match &slot.kind {
                        Kind::Agent(id, _) => Some(*id),
                        _ => None,
                    });
            match (focused, sessions.as_slice()) {
                (Some(id), _) => sessions.iter().filter(|s| s.id == id).collect(),
                (None, [one]) => vec![one],
                (None, _) => {
                    self.complain(format!(
                        "Name the agent: {word} <agent>, or part of its branch."
                    ));
                    return;
                }
            }
        } else {
            context::match_sessions(agent, &sessions)
        };
        let id = match chosen.as_slice() {
            [] => {
                self.complain(format!("No session in this space is “{agent}”."));
                return;
            }
            [one] => one.id,
            many => {
                let labels: Vec<String> = many.iter().map(|s| context::session_label(s)).collect();
                self.complain(format!(
                    "Several sessions are “{agent}”: {}. Use part of the branch.",
                    labels.join(", ")
                ));
                return;
            }
        };
        self.show_space();
        if give {
            self.context_from(id);
        } else {
            self.context_for(id);
        }
    }

    /// `x` on a session: context for it, from the space's other sessions.
    pub(super) fn context_for(&mut self, receiver: AgentSessionId) {
        let Some(root) = self.current.root.clone() else {
            return;
        };
        let sessions = self.agents.sessions_in(&root);
        let Some(target) = sessions.iter().find(|s| s.id == receiver) else {
            self.complain("That session is gone.");
            return;
        };
        let label = context::session_label(target);
        if target.state != SessionState::Running {
            self.complain(format!(
                "{label} is not running: start it first (Enter on it), then give it context."
            ));
            return;
        }
        let options: Vec<PickOption> = sessions
            .iter()
            .filter(|s| s.id != receiver)
            .map(|s| option(s, true))
            .collect();
        if options.is_empty() {
            self.say("There is no other session in this space to take context from.");
            return;
        }
        self.composer = Some(Composer {
            receiver: Some(receiver),
            ..Composer::default()
        });
        self.dialog = Some(Dialog::Picker(Picker {
            title: format!("Context for {label}, from which sessions? (space ticks)"),
            options,
            multi: true,
            selected: 0,
            purpose: PickFor::ContextFrom,
        }));
    }

    /// `X` on a session: context from it, for a running session chosen next.
    pub(super) fn context_from(&mut self, source: AgentSessionId) {
        let Some(root) = self.current.root.clone() else {
            return;
        };
        let sessions = self.agents.sessions_in(&root);
        let Some(from) = sessions.iter().find(|s| s.id == source) else {
            self.complain("That session is gone.");
            return;
        };
        let label = context::session_label(from);
        let options: Vec<PickOption> = sessions
            .iter()
            .filter(|s| s.id != source && s.state == SessionState::Running)
            .map(|s| option(s, false))
            .collect();
        if options.is_empty() {
            self.say("No other agent is running here to give it to: start one first.");
            return;
        }
        self.composer = Some(Composer {
            sources: vec![source],
            ..Composer::default()
        });
        self.dialog = Some(Dialog::Picker(Picker {
            title: format!("Context from {label}, for which session?"),
            options,
            multi: false,
            selected: 0,
            purpose: PickFor::ContextTo,
        }));
    }

    /// The sessions are chosen: next, what of each.
    pub(super) fn context_sessions_chosen(&mut self, purpose: &PickFor, values: &[String]) {
        let Some(composer) = self.composer.as_mut() else {
            return;
        };
        let ids: Vec<AgentSessionId> = values
            .iter()
            .filter_map(|v| v.parse().ok())
            .map(AgentSessionId)
            .collect();
        match purpose {
            PickFor::ContextFrom => composer.sources = ids,
            PickFor::ContextTo => composer.receiver = ids.first().copied(),
            _ => {}
        }
        if composer.sources.is_empty() || composer.receiver.is_none() {
            self.composer = None;
            self.say("No session was chosen, so nothing is sent.");
            return;
        }
        let part = |value: &str, label: &str, chosen: bool| PickOption {
            value: value.to_owned(),
            label: label.to_owned(),
            detail: String::new(),
            chosen,
        };
        self.dialog = Some(Dialog::Picker(Picker {
            title: "What of each? (space ticks)".to_owned(),
            options: vec![
                part("changes", "What changed: branch, files, commits", true),
                part("diff", "The diff, at most 40,000 characters", false),
                part("output", "Recent terminal output, the last 150 lines", true),
            ],
            multi: true,
            selected: 0,
            purpose: PickFor::ContextParts,
        }));
    }

    /// The parts are chosen: next, a note.
    pub(super) fn context_parts_chosen(&mut self, values: &[String]) {
        let Some(composer) = self.composer.as_mut() else {
            return;
        };
        let has = |part: &str| values.iter().any(|v| v == part);
        composer.changes = has("changes");
        composer.diff = has("diff");
        composer.output = has("output");
        self.dialog = Some(Dialog::Form(Form::new(
            "A note with it (optional)",
            FormFor::ContextNote,
            vec![Field::text(
                "Note",
                "",
                "enter goes on, with or without a note",
            )],
        )));
    }

    /// The note is written: the text, shown before it is sent.
    pub(super) fn context_note_written(&mut self, note: &str) -> Result<(), String> {
        let composer = self
            .composer
            .take()
            .ok_or("The composer was closed; open it again.")?;
        let receiver = composer.receiver.ok_or("No session receives it.")?;
        let target = self
            .agents
            .runtime
            .get(receiver)
            .ok_or("The session to receive it is gone.")?;
        let mut sources = Vec::new();
        for id in &composer.sources {
            let Some(session) = self.agents.runtime.get(*id) else {
                continue;
            };
            let changes = if composer.changes || composer.diff {
                self.agents.changes(&session)
            } else {
                Err(String::new())
            };
            let output = composer.output.then(|| {
                self.agent_slot(session.id)
                    .map(|slot| slot.pane.text_tail(MAX_OUTPUT_LINES * 2))
                    .unwrap_or_default()
            });
            sources.push(Source {
                name: session.name.clone(),
                place: context::session_place(&session),
                changes,
                include_changes: composer.changes,
                include_diff: composer.diff,
                output,
            });
        }
        let text = context::pasteable(&context::compose(&sources, note));
        let count = text.chars().count();
        let mut lines = vec![
            format!(
                "{count} characters, pasted into its input. Nothing is submitted until you press Enter there, and you can change it there first."
            ),
            String::new(),
        ];
        let all: Vec<&str> = text.lines().collect();
        lines.extend(all.iter().take(PREVIEW_LINES).map(|l| (*l).to_owned()));
        if all.len() > PREVIEW_LINES {
            lines.push(format!("… and {} lines more.", all.len() - PREVIEW_LINES));
        }
        self.question = Some(Question {
            title: format!("Send this to {}?", context::session_label(&target)),
            lines,
            yes: "send",
            ask: Ask::SendContext(receiver, text),
        });
        Ok(())
    }

    /// `y`: the text, pasted into the receiving agent's input, which is shown.
    /// Only into a running program that turned bracketed paste on.
    pub(super) fn send_context(&mut self, receiver: AgentSessionId, text: &str) {
        let label = self
            .agents
            .runtime
            .get(receiver)
            .map_or_else(|| "It".to_owned(), |s| context::session_label(&s));
        let Some(at) = self
            .views
            .iter()
            .position(|v| v.agent_pane(receiver).is_some())
        else {
            self.complain(format!("{label} has no terminal open: nothing was sent."));
            return;
        };
        let view = &mut self.views[at];
        let Some(pane) = view.agent_pane(receiver) else {
            return;
        };
        let Some(slot) = view.slot(pane) else {
            return;
        };
        if slot.pane.exit().is_some() {
            self.complain(format!("{label} has ended: nothing was sent."));
            return;
        }
        if !slot.pane.mode().contains(TermMode::BRACKETED_PASTE) {
            self.complain(format!(
                "{label} has not turned on bracketed paste, so nothing was sent: each line pasted would run."
            ));
            return;
        }
        slot.pane.write(keys::paste(text, true));
        view.show_pane(pane);
        self.say(format!(
            "Context pasted into {label}: read it there, and press Enter to send it."
        ));
    }
}

/// A session in a list: its name and branch, and what it is doing.
fn option(session: &AgentSession, chosen: bool) -> PickOption {
    let state = match &session.state {
        SessionState::Running => "running".to_owned(),
        SessionState::NotRunning => "not running".to_owned(),
        SessionState::Exited(_) => "ended".to_owned(),
        SessionState::Failed(_) => "failed".to_owned(),
    };
    PickOption {
        value: session.id.0.to_string(),
        label: context::session_label(session),
        detail: state,
        chosen,
    }
}

//! The answers to an orchestrating agent's tools (ADR 0026, `crate::workers`):
//! asked on the session's own socket, answered here with what the app knows.
//! A worker is an ordinary agent session, started only as Enter on its row in
//! the Agents panel would start it, in a pane beside the orchestrator.

use std::path::Path;

use alike_agents::{AgentSession, SessionState, adapter};
use alike_core::agent::{AgentDefinition, AgentSessionId};
use alike_core::terminal::TerminalSize;
use serde_json::{Value, json};

use super::App;
use super::agent_panel::Run;
use crate::agents::{Isolated, Key};
use crate::layout::Axis;
use crate::pane::PaneId;
use crate::workers::{
    Call, MAX_DIFF, MAX_LABEL, MAX_LINES, MAX_RUNNING, MAX_STARTED, Place, Worker, quiet,
};

impl App {
    /// Answers a tool call of a session's agent.
    pub(super) fn answer_tool(&mut self, call: Call) {
        let answer = match call.tool.as_str() {
            _ if !call.arguments.is_object() => Err("the arguments must be an object".to_owned()),
            "list_agents" => self.list_agents(call.session),
            "spawn_agent" => self.spawn_agent(call.session, &call.arguments),
            "read_agent" => self.read_agent(call.session, &call.arguments),
            "agent_changes" => self.agent_changes(call.session, &call.arguments),
            "stop_agent" => self.stop_agent(call.session, &call.arguments),
            // For wait_for_agents, which waits outside the loop.
            "worker_states" => {
                Ok(serde_json::to_string(&self.workers_of(call.session)).expect("serializable"))
            }
            other => Err(format!("unknown tool: {other}")),
        };
        let _ = call.reply.send(answer);
    }

    /// The agents session `session`'s agent may start now, each as Enter on its
    /// row in the Agents panel would start it, why each other can't be, and the
    /// workers it started.
    fn list_agents(&mut self, session: AgentSessionId) -> Result<String, String> {
        let record = self
            .agents
            .runtime
            .get(session)
            .ok_or("your session is gone")?;
        let root = record.workspace.clone();
        let mut can = Vec::new();
        let mut cannot = Vec::new();
        for definition in self.agents.definitions().to_vec() {
            let (agent, name) = (definition.id.as_str(), definition.name.as_str());
            match self.why_not_worker(&definition, &root) {
                None => can.push(json!({ "agent": agent, "name": name })),
                Some(why) => cannot.push(json!({ "agent": agent, "name": name, "why": why })),
            }
        }
        let answer = json!({
            "canStart": can,
            "cannotStart": cannot,
            "workers": self.workers_of(session),
            "maxRunning": MAX_RUNNING,
        });
        Ok(serde_json::to_string_pretty(&answer).expect("serializable"))
    }

    /// Session `orchestrator`'s workers: each one's number, agent, label,
    /// state and branch.
    fn workers_of(&self, orchestrator: AgentSessionId) -> Vec<Value> {
        self.crews
            .get(&orchestrator)
            .map(|crew| crew.workers.as_slice())
            .unwrap_or_default()
            .iter()
            .map(|worker| {
                let record = self.agents.runtime.get(worker.session);
                json!({
                    "worker": worker.number,
                    "agent": worker.agent,
                    "label": worker.label,
                    "state": record.as_ref().map_or_else(|| "removed".to_owned(), |r| self.state(r)),
                    "branch": record.and_then(|r| r.worktree).map(|w| w.branch),
                })
            })
            .collect()
    }

    /// A worker's state, in a word or a few: a running one is `working` while
    /// its screen changes, and `waiting` once it has been still for a while.
    fn state(&self, session: &AgentSession) -> String {
        match &session.state {
            SessionState::Running => match self.agent_slot(session.id) {
                Some(slot) if slot.pane.quiet_for() >= quiet() => "waiting".to_owned(),
                Some(_) => "working".to_owned(),
                None => "running".to_owned(),
            },
            SessionState::NotRunning => "not running".to_owned(),
            SessionState::Exited(exit) => match (exit.code, &exit.signal) {
                (_, Some(signal)) => format!("ended by {signal}"),
                (code, None) => format!("exited with code {code}"),
            },
            SessionState::Failed(reason) => format!("failed: {reason}"),
        }
    }

    /// The pane running session `id`'s agent, in whichever space it is.
    pub(super) fn agent_slot(&self, id: AgentSessionId) -> Option<&crate::space::Slot> {
        self.views
            .iter()
            .find_map(|v| v.agent_pane(id).and_then(|pane| v.slot(pane)))
    }

    /// Session `orchestrator`'s worker named by the `worker` argument.
    fn worker(
        &self,
        orchestrator: AgentSessionId,
        arguments: &Value,
    ) -> Result<AgentSession, String> {
        let number = arguments
            .get("worker")
            .and_then(Value::as_u64)
            .ok_or("worker: a worker's number, as spawn_agent returned it")?;
        let worker = self
            .crews
            .get(&orchestrator)
            .and_then(|crew| crew.workers.iter().find(|w| w.number as u64 == number))
            .ok_or_else(|| format!("you have no worker {number}"))?;
        self.agents
            .runtime
            .get(worker.session)
            .ok_or_else(|| format!("worker {number}'s session was removed"))
    }

    /// The last lines of a worker's screen and scrollback.
    fn read_agent(
        &mut self,
        orchestrator: AgentSessionId,
        arguments: &Value,
    ) -> Result<String, String> {
        let session = self.worker(orchestrator, arguments)?;
        let lines = match arguments.get("lines") {
            None => 60,
            Some(value) => value
                .as_u64()
                .ok_or("lines: a whole number")?
                .min(MAX_LINES),
        };
        let slot = self
            .agent_slot(session.id)
            .ok_or("its pane was closed, so there is no screen to read")?;
        Ok(slot
            .pane
            .text_tail(usize::try_from(lines).unwrap_or(usize::MAX)))
    }

    /// What a worker changed in its worktree, as `c` in the Agents panel
    /// shows it, as plain text.
    fn agent_changes(
        &mut self,
        orchestrator: AgentSessionId,
        arguments: &Value,
    ) -> Result<String, String> {
        let session = self.worker(orchestrator, arguments)?;
        let changes = self.agents.changes(&session)?;
        let mut text = format!(
            "Branch: {}\nCommits: {}\nUncommitted changes: {}\n",
            changes.branch.as_deref().unwrap_or("(none)"),
            changes.commits,
            if changes.uncommitted { "yes" } else { "no" },
        );
        if changes.files.is_empty() {
            text.push_str("No files changed.\n");
        } else {
            text.push_str("Files:\n");
            for file in &changes.files {
                let status = format!("{:?}", file.status).to_lowercase();
                match &file.from {
                    Some(from) => text.push_str(&format!("  {status} {from} -> {}\n", file.path)),
                    None => text.push_str(&format!("  {status} {}\n", file.path)),
                }
            }
        }
        // No escape sequence reaches the agent: only newlines and tabs.
        let diff: String = changes
            .diff
            .chars()
            .filter(|&c| !c.is_control() || c == '\n' || c == '\t')
            .collect();
        let mut cut = diff.len().min(MAX_DIFF);
        while !diff.is_char_boundary(cut) {
            cut -= 1;
        }
        text.push_str("\nDiff:\n");
        text.push_str(&diff[..cut]);
        if cut < diff.len() || changes.truncated {
            text.push_str(&format!(
                "\n[The diff is cut at {} KB; the whole of it is on the branch.]",
                MAX_DIFF / 1024
            ));
        }
        Ok(text)
    }

    /// Stops a worker's agent, as `s` in the Agents panel does: its session
    /// and worktree stay.
    fn stop_agent(
        &mut self,
        orchestrator: AgentSessionId,
        arguments: &Value,
    ) -> Result<String, String> {
        let session = self.worker(orchestrator, arguments)?;
        if session.state != SessionState::Running {
            return Err(format!("it is not running: {}", self.state(&session)));
        }
        self.agents
            .runtime
            .stop(&self.sessions, session.id)
            .map_err(|e| e.to_string())?;
        let id = session.id;
        self.mark_stopping(
            |kind| matches!(kind, crate::space::Kind::Agent(agent, _) if *agent == id),
        );
        self.refresh_panel();
        Ok("Stopping it. Its session, worktree and branch stay.".to_owned())
    }

    /// Starts a worker for session `orchestrator`'s agent: `agent` on `task`,
    /// in a session of its own made as Enter on its row would make it, in a
    /// pane beside the orchestrator's. Nothing is asked: what is not allowed
    /// already is refused, with the reason.
    fn spawn_agent(
        &mut self,
        orchestrator: AgentSessionId,
        arguments: &Value,
    ) -> Result<String, String> {
        let text = |key: &str| arguments.get(key).and_then(Value::as_str);
        let agent = text("agent")
            .ok_or("agent: which agent to start, as list_agents names it (\"claude-code\")")?;
        let task = text("task").ok_or("task: what it is to do, its first prompt")?;
        let label = text("label").unwrap_or("").trim();
        if label.chars().count() > MAX_LABEL || label.chars().any(char::is_control) {
            return Err(format!(
                "label: at most {MAX_LABEL} characters, on one line"
            ));
        }
        adapter::check_task(task)?;
        let record = self
            .agents
            .runtime
            .get(orchestrator)
            .ok_or("your session is gone")?;
        let root = record.workspace.clone();
        let definition = self
            .agents
            .definition(agent)
            .cloned()
            .ok_or_else(|| format!("there is no agent {agent:?}: list_agents names them"))?;
        if let Some(why) = self.why_not_worker(&definition, &root) {
            return Err(why);
        }
        let crew = self.crews.get(&orchestrator);
        let started = crew.map_or(0, |c| c.workers.len());
        let running = crew.map_or(0, |c| {
            c.workers
                .iter()
                .filter(|w| {
                    self.agents
                        .runtime
                        .get(w.session)
                        .is_some_and(|s| s.state == SessionState::Running)
                })
                .count()
        });
        if running >= MAX_RUNNING {
            return Err(format!(
                "{running} of your workers are running, the most at a time; wait for one to end, or stop one"
            ));
        }
        if started >= MAX_STARTED {
            return Err(format!(
                "you started {MAX_STARTED} workers, the most while alike runs"
            ));
        }
        let (at, beside) = self
            .views
            .iter()
            .enumerate()
            .find_map(|(i, view)| view.agent_pane(orchestrator).map(|pane| (i, pane)))
            .ok_or("your pane is gone")?;

        // The session, as Enter on its row would make it, allowed as it is.
        let draft = self
            .drafts
            .get(&(root.clone(), agent.to_owned()))
            .cloned()
            .unwrap_or_default();
        let mut plan = self.agents.plan_with(
            agent,
            &root,
            draft.model.as_ref(),
            &self.services,
            Key::Present,
        )?;
        let selection = self
            .agents
            .mcp_new(&definition, &root, &draft.mcp, &mut self.services)?;
        let skills =
            self.agents
                .skills_new(&definition, &root, &draft.skills, &mut self.services)?;
        self.spaces
            .authorize(&plan)
            .map_err(|denied| denied.to_string())?;
        let trust = self.spaces.trust_store();
        let approvals = self.services.mcp_approvals();
        alike_mcp::authorize(&root, &selection.prepared, &trust, &approvals)
            .map_err(|denied| denied.to_string())?;
        // Never alike's own server: workers do not start workers.
        plan.mcp = selection.attached.clone();
        plan.skills = skills
            .iter()
            .map(alike_core::skill::Skill::reference)
            .collect();
        let session = self.agents.create(&plan)?;
        let made = self
            .agents
            .runtime
            .get(session)
            .ok_or("its session is gone")?;

        // Below the last of its workers whose pane is there, else beside it
        // or in a tab of their own, as chosen with w.
        let number = started + 1;
        let title = if label.is_empty() {
            format!("{number} · {agent}")
        } else {
            format!("{number} · {agent} · {label}")
        };
        let last = self.crews.get(&orchestrator).and_then(|crew| {
            crew.workers
                .iter()
                .rev()
                .find_map(|w| self.views[at].agent_pane(w.session))
        });
        let place = self
            .crews
            .get(&orchestrator)
            .map_or(Place::Beside, |crew| crew.place);
        let (spot, size) = self.worker_spot(at, beside, last, place);
        let run = Run {
            workers: false,
            task: Some(task),
            title,
            size,
        };
        let slot = match self.start_agent(&made, &definition, &selection, run) {
            Ok(slot) => slot,
            Err(error) => {
                self.agents.runtime.fail(session, error.clone());
                self.refresh_panel();
                return Err(error);
            }
        };
        let view = &mut self.views[at];
        match spot {
            Some((target, axis)) => {
                self.next_split += 1;
                if let Err(slot) = view.split_beside(slot, target, axis, self.next_split) {
                    view.add_tab_behind(*slot);
                }
            }
            None => view.add_tab_behind(slot),
        }
        self.crews
            .entry(orchestrator)
            .or_default()
            .workers
            .push(Worker {
                number,
                session,
                agent: agent.to_owned(),
                label: label.to_owned(),
            });
        self.refresh_panel();
        let answer = json!({
            "worker": number,
            "agent": agent,
            "branch": made.worktree.map(|w| w.branch),
        });
        Ok(serde_json::to_string_pretty(&answer).expect("serializable"))
    }

    /// Where a worker's pane goes in view `at`, and its size: below `last`,
    /// the orchestrator's last worker still there, or else beside the
    /// orchestrator's pane `beside`; in a tab of its own (`None`) when neither
    /// leaves it big enough, or when its workers go in a tab (`place`).
    fn worker_spot(
        &self,
        at: usize,
        beside: PaneId,
        last: Option<PaneId>,
        place: Place,
    ) -> (Option<(PaneId, Axis)>, TerminalSize) {
        let area = self.area();
        let view = &self.views[at];
        let (target, axis) = match (last, place) {
            (Some(last), _) => (last, Axis::Down),
            (None, Place::Beside) => (beside, Axis::Right),
            (None, Place::Tab) => return (None, view.new_pane_size(area)),
        };
        match view.split_size_of(area, target, axis) {
            Some(size) => (Some((target, axis)), size),
            None => (None, view.new_pane_size(area)),
        }
    }

    /// Why `definition`'s agent can't be started as a worker in `root` now, as
    /// its next launch is chosen there; `None` when it can.
    fn why_not_worker(&mut self, definition: &AgentDefinition, root: &Path) -> Option<String> {
        if !self.spaces.is_trusted(root) {
            return Some("this folder is not trusted".to_owned());
        }
        match self.isolation_of(root) {
            Isolated::Worktrees { .. } => {}
            Isolated::NoRepository => {
                return Some(
                    "each worker needs a copy of this folder, made with Git on this Mac, and Git isn't set up here. The user can set it up: g in alike's Agents panel (ctrl-g a); then try again. Nothing is uploaded: it needs no GitHub and no account"
                        .to_owned(),
                );
            }
            Isolated::Shared(reason) | Isolated::Refused(reason) => {
                return Some(format!(
                    "each worker needs a Git worktree of its own, and {reason}"
                ));
            }
        }
        if let Err(reason) = adapter::first_prompt_support(definition.id.as_str()) {
            return Some(format!(
                "{} can't be given its task: {reason}",
                definition.name
            ));
        }
        let draft = self
            .drafts
            .get(&(root.to_owned(), definition.id.to_string()))
            .cloned()
            .unwrap_or_default();
        let plan = match self.agents.plan_with(
            definition.id.as_str(),
            root,
            draft.model.as_ref(),
            &self.services,
            Key::Present,
        ) {
            Ok(plan) => plan,
            Err(error) => return Some(error),
        };
        if !self.spaces.is_approved(&plan) {
            return Some(format!(
                "{} isn't allowed in this folder with its launch choices; the user allows it in alike's Agents panel (Ctrl-g a)",
                definition.name
            ));
        }
        let selection = match self
            .agents
            .mcp_new(definition, root, &draft.mcp, &mut self.services)
        {
            Ok(selection) => selection,
            Err(error) => return Some(error),
        };
        if let Err(error) =
            self.agents
                .skills_new(definition, root, &draft.skills, &mut self.services)
        {
            return Some(error);
        }
        let approvals = self.services.mcp_approvals();
        let missing: Vec<String> = alike_mcp::unapproved(root, &selection.prepared, &approvals)
            .iter()
            .map(|p| p.server.name.clone())
            .collect();
        if !missing.is_empty() {
            return Some(format!(
                "the MCP servers of its next launch aren't allowed in this folder: {}",
                missing.join(", ")
            ));
        }
        None
    }
}

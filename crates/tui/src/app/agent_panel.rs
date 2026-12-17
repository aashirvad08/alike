//! The Agents panel (Ctrl-g a) and what it starts: agents launched in their
//! own sessions after the folder is trusted and the agent allowed there, as the
//! app's dialogs ask (docs/agent-runtime.md); sessions run again, stopped,
//! reviewed and removed (docs/multi-agent.md).
//!
//! Every question is answered in `alike` itself, by the user at their keyboard:
//! nothing a program in a pane prints can answer it, since its output never
//! reaches `alike`'s keys. Trust and approval are checked again, natively, just
//! before an agent runs (`Spaces::authorize`).

use std::fs;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use ratatui::crossterm::event::{KeyCode, KeyEvent};
use std::sync::Arc;

use alike_agents::adapter;
use alike_agents::{AgentSession, LaunchPlan, SessionState};
use alike_core::agent::{AgentDefinition, AgentSessionId, SessionConfiguration};
use alike_core::mcp::{McpEnvSource, McpScope};
use alike_core::model::CredentialState;
use alike_core::skill::SkillScope;
use alike_core::terminal::TerminalExit;
use alike_mcp::{MaterialTransport, McpRuntime, Prepared, Selection};
use alike_pty::{Environment, Program, SessionEvents};

use super::{App, Ask, Dialog, Mode, Msg, Question, Screen, Then};
use crate::agents::{Isolated, Key};
use crate::dialog::{PickFor, PickOption, Picker};
use crate::pane::{Pane, PaneId};
use crate::space::{Focus, Kind, PanelRow, Sidebar, Slot};
use crate::welcome::tilde;
use crate::workers::Place;

/// What a run of an agent gets besides its session's own choices.
pub(super) struct Run<'a> {
    /// `alike`'s own MCP server, to start agents (ADR 0026).
    pub workers: bool,
    /// Its first prompt, for a worker.
    pub task: Option<&'a str>,
    /// Its pane's title.
    pub title: String,
    pub size: alike_core::terminal::TerminalSize,
}

/// Which row stays selected when the panel is read again.
#[derive(PartialEq, Eq)]
enum Selected {
    Agent(String),
    Session(AgentSessionId),
}

impl App {
    /// Ctrl-g a: the Agents panel, with the keys; hidden when it has them.
    pub(super) fn toggle_agents(&mut self) {
        let Some(at) = self.view_at() else {
            return;
        };
        if self.current.root.is_none() {
            self.say(
                "Agents work in a folder: open one with /cd first (ctrl-g h for the Welcome).",
            );
            return;
        }
        self.toggle_sidebar(at, Sidebar::Agents);
        self.refresh_panel();
    }

    /// Reads the open space's agents and sessions again, while the panel shows.
    pub(super) fn refresh_panel(&mut self) {
        let Some(at) = self.view_at() else {
            return;
        };
        let Some(root) = self.views[at].root().map(Path::to_owned) else {
            return;
        };
        if self.views[at].sidebar != Sidebar::Agents {
            return;
        }
        let spaces = &mut self.spaces;
        let agents = &self.agents;
        let mut rows: Vec<PanelRow> = agents
            .rows(&root, |plan| spaces.is_approved_for_any_provider(plan))
            .into_iter()
            .map(|agent| PanelRow::Agent(Box::new(agent)))
            .collect();
        // Each orchestrator's workers under it (ADR 0026).
        let sessions = agents.sessions_in(&root);
        let ids: Vec<AgentSessionId> = sessions.iter().map(|s| s.id).collect();
        let (order, marks) = crate::workers::by_crew(&ids, &self.crews);
        let mut sessions: Vec<Option<AgentSession>> = sessions.into_iter().map(Some).collect();
        rows.extend(
            order
                .into_iter()
                .filter_map(|i| sessions[i].take())
                .map(|s| PanelRow::Session(Box::new(s))),
        );
        let trusted = spaces.is_trusted(&root);
        let isolated = Some(self.isolation_of(&root));
        let drafts = self
            .agents
            .definitions()
            .iter()
            .filter_map(|d| {
                let id = d.id.as_str();
                Some((id.to_owned(), self.draft_summary(id)?))
            })
            .collect();
        self.current.trusted = trusted;
        let view = &mut self.views[at];
        view.info.trusted = trusted;
        let panel = &mut view.panel;
        let was = panel.row().map(selected);
        panel.selected = was
            .and_then(|was| rows.iter().position(|r| selected(r) == was))
            .unwrap_or(panel.selected)
            .min(rows.len().saturating_sub(1));
        panel.rows = rows;
        panel.isolated = isolated;
        panel.drafts = drafts;
        panel.marks = marks;
    }

    /// How agents would work in `root` now.
    pub(super) fn isolation_of(&self, root: &Path) -> Isolated {
        if self.setting_up.as_deref() == Some(root) {
            return Isolated::Refused("Git is being set up here".to_owned());
        }
        self.agents.isolation_of(root)
    }

    /// Keys for the Agents panel.
    pub(super) fn agents_key(&mut self, key: KeyEvent) {
        let (Some(at), Some(layout)) = (self.view_at(), self.space_layout()) else {
            return;
        };
        let height = layout
            .sidebar_rows()
            .map_or(1, |r| usize::from(r.height).max(1));
        let row = self.views[at].panel.row().cloned();
        let session = match &row {
            Some(PanelRow::Session(session)) => Some((**session).clone()),
            _ => None,
        };
        let panel = &mut self.views[at].panel;
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => panel.move_by(-1),
            KeyCode::Down | KeyCode::Char('j') => panel.move_by(1),
            // Only where it is offered: elsewhere g goes to the top.
            KeyCode::Char('g') if panel.isolated == Some(Isolated::NoRepository) => {
                self.ask_set_up_git(None);
            }
            KeyCode::Home | KeyCode::Char('g') => panel.selected = 0,
            KeyCode::End | KeyCode::Char('G') => panel.move_by(isize::MAX),
            KeyCode::Esc | KeyCode::Tab => self.views[at].focus = Focus::Panes,
            KeyCode::Char('t') => self.ask_trust_or_untrust(),
            KeyCode::Enter => match row {
                Some(PanelRow::Agent(agent)) => self.launch(agent.definition.id.as_str()),
                Some(PanelRow::Session(session)) => self.open_session(session.id),
                None => {}
            },
            KeyCode::Char('r') => {
                if let Some(PanelRow::Agent(agent)) = row {
                    self.revoke(agent.definition.id.as_str(), &agent.definition.name);
                }
            }
            KeyCode::Char('m') => {
                if let Some(PanelRow::Agent(agent)) = row {
                    self.pick_model(agent.definition.id.as_str());
                }
            }
            KeyCode::Char('u') => {
                if let Some(PanelRow::Agent(agent)) = row {
                    self.pick_mcp(agent.definition.id.as_str());
                }
            }
            KeyCode::Char('l') => {
                if let Some(PanelRow::Agent(agent)) = row {
                    self.pick_skills(agent.definition.id.as_str());
                }
            }
            KeyCode::Char('w') => {
                if let Some(PanelRow::Agent(agent)) = row {
                    self.toggle_workers(agent.definition.id.as_str());
                }
            }
            KeyCode::Char('c') => {
                if let Some(session) = session {
                    self.review(&session);
                }
            }
            KeyCode::Char('o') => {
                if let Some(session) = session {
                    self.open_shell_in(&session);
                }
            }
            KeyCode::Char('s') => {
                if let Some(session) = session {
                    self.stop_session(&session);
                }
            }
            KeyCode::Char('d') | KeyCode::Delete => {
                if let Some(session) = session {
                    self.ask_remove(&session);
                }
            }
            KeyCode::Char('x') => {
                if let Some(session) = session {
                    self.context_for(session.id);
                }
            }
            KeyCode::Char('X') => {
                if let Some(session) = session {
                    self.context_from(session.id);
                }
            }
            _ => {}
        }
        if let Some(view) = self.views.get_mut(at) {
            view.panel.keep_in_view(height);
        }
    }

    /// A click on line `line` of the panel's rows selects what is there.
    pub(super) fn click_panel_row(&mut self, at: usize, line: usize) {
        let panel = &mut self.views[at].panel;
        if let Some(row) = panel.row_at(line) {
            panel.selected = row;
        }
    }

    // Launching and running

    /// Enter on an agent: a new session for it, with what was chosen for its
    /// next launch (a model, MCP servers, skills), after asking to trust the
    /// folder and to allow what is not allowed there yet.
    fn launch(&mut self, agent: &str) {
        let Some(root) = self.current.root.clone() else {
            return;
        };
        let Some(definition) = self.agents.definition(agent).cloned() else {
            return;
        };
        let draft = self.draft(agent).cloned().unwrap_or_default();
        // Said before anything is asked: allowing it would change nothing.
        let isolated = self.isolation_of(&root);
        if let Isolated::Refused(reason) = &isolated {
            self.complain(format!("{} cannot start here: {reason}.", definition.name));
            return;
        }
        if let Isolated::Shared(reason) = &isolated
            && draft.workers.is_some()
        {
            self.complain(format!(
                "{} can't start agents here: {reason}. w turns that off.",
                definition.name
            ));
            return;
        }
        let then = Then::Launch(agent.to_owned());
        if !self.spaces.is_trusted(&root) {
            self.ask_trust(root, Some(then));
            return;
        }
        // Workers each need a copy of the folder, and so does a second agent:
        // only one at a time works in the folder itself.
        if isolated == Isolated::NoRepository
            && (draft.workers.is_some() || self.runs_in_folder(&root))
        {
            self.ask_set_up_git(Some(then));
            return;
        }
        let plan = match self.agents.plan_with(
            agent,
            &root,
            draft.model.as_ref(),
            &self.services,
            Key::Present,
        ) {
            Ok(plan) => plan,
            Err(error) => {
                self.complain(error);
                return;
            }
        };
        let selection =
            match self
                .agents
                .mcp_new(&definition, &root, &draft.mcp, &mut self.services)
            {
                Ok(selection) => selection,
                Err(error) => {
                    self.complain(error);
                    return;
                }
            };
        let skills =
            match self
                .agents
                .skills_new(&definition, &root, &draft.skills, &mut self.services)
            {
                Ok(skills) => skills,
                Err(error) => {
                    self.complain(error);
                    return;
                }
            };
        let names: Vec<String> = skills.iter().map(|s| s.name.clone()).collect();
        if !self.approved_or_ask(&plan, &selection, &names, draft.workers.is_some(), then) {
            return;
        }
        let trust = self.spaces.trust_store();
        let approvals = self.services.mcp_approvals();
        if let Err(denied) = self.spaces.authorize(&plan) {
            self.complain(denied.to_string());
            return;
        }
        if let Err(denied) = alike_mcp::authorize(&root, &selection.prepared, &trust, &approvals) {
            self.complain(denied.to_string());
            return;
        }
        let mut plan = plan;
        plan.mcp = selection.attached.clone();
        if draft.workers.is_some() {
            plan.mcp.push(crate::workers::server_id());
        }
        plan.skills = skills
            .iter()
            .map(alike_core::skill::Skill::reference)
            .collect();
        match self.agents.create(&plan) {
            Ok(session) => {
                // Where its workers open, for as long as alike runs.
                if let Some(place) = draft.workers {
                    self.crews.entry(session).or_default().place = place;
                }
                self.refresh_panel();
                self.run_session(session, None);
            }
            Err(error) => self.complain(format!("Could not start {}: {error}", plan.name)),
        }
    }

    /// Asks to allow what is not allowed yet in the plan's folder: the
    /// agent's launch (its program, and its provider if a model was chosen),
    /// MCP servers as they would run, and starting agents with `alike`'s own
    /// server if it gets that (`workers`). Returns whether all is allowed.
    fn approved_or_ask(
        &mut self,
        plan: &LaunchPlan,
        selection: &Selection,
        skills: &[String],
        workers: bool,
        then: Then,
    ) -> bool {
        let agent = !self.spaces.is_approved(plan);
        let approvals = self.services.mcp_approvals();
        let servers: Vec<Prepared> =
            alike_mcp::unapproved(&plan.workspace, &selection.prepared, &approvals)
                .into_iter()
                .cloned()
                .collect();
        let workers = workers
            && !approvals.is_built_in_approved(
                &plan.workspace,
                alike_core::mcp::WORKERS_SERVER,
                crate::workers::VERSION,
            );
        if !agent && servers.is_empty() && !workers {
            return true;
        }
        self.ask_approve(plan.clone(), agent, servers, workers, skills, then);
        false
    }

    /// Enter on a session: its agent's pane, or its agent run again.
    fn open_session(&mut self, id: AgentSessionId) {
        let Some(at) = self.view_at() else {
            return;
        };
        match self.views[at].agent_pane(id) {
            Some(pane) => self.views[at].show_pane(pane),
            None => self.run_session(id, None),
        }
    }

    /// Runs session `id`'s agent on a new pane, in a tab of its own or in place
    /// of pane `replace` (its ended agent), with its model, the MCP servers it
    /// still has and its skills as recorded. Trust and approval are checked
    /// again first, and asked for if they are missing.
    pub(super) fn run_session(&mut self, id: AgentSessionId, replace: Option<PaneId>) {
        let Some(at) = self.view_at() else {
            return;
        };
        let Some(record) = self.agents.runtime.get(id) else {
            self.complain("That session is gone.");
            return;
        };
        if self.current.root.as_deref() != Some(record.workspace.as_path()) {
            self.complain("That session belongs to another folder.");
            return;
        }
        let Some(definition) = self.agents.definition(record.agent.as_str()).cloned() else {
            return;
        };
        let root = record.workspace.clone();
        let fail = |app: &mut App, error: String| {
            app.agents.runtime.fail(id, error.clone());
            app.complain(error);
        };
        if !self.spaces.is_trusted(&root) {
            self.ask_trust(root, Some(Then::Run(id)));
            return;
        }
        // What would run, without reading the key, to ask about.
        let asked = match self.agents.plan_with(
            record.agent.as_str(),
            &root,
            record.model.as_ref(),
            &self.services,
            Key::Present,
        ) {
            Ok(plan) => plan,
            Err(error) => return fail(self, error),
        };
        let selection = self
            .agents
            .mcp_run(&definition, &root, &record.mcp, &mut self.services);
        let skill_names: Vec<String> = {
            let all = self.services.skills();
            record
                .skills
                .iter()
                .map(|r| {
                    all.iter()
                        .find(|s| s.id == r.id)
                        .map_or_else(|| r.id.to_string(), |s| s.name.clone())
                })
                .collect()
        };
        let workers = crate::workers::wanted(&record.mcp);
        if !self.approved_or_ask(&asked, &selection, &skill_names, workers, Then::Run(id)) {
            return;
        }
        let size = replace
            .and_then(|old| {
                let layout = self.space_layout()?;
                let body = layout.panes.area_of(old)?.body;
                Some(alike_core::terminal::TerminalSize {
                    cols: body.width.max(1),
                    rows: body.height.max(1),
                })
            })
            .unwrap_or_else(|| self.new_pane_size(at));
        let run = Run {
            workers,
            task: None,
            title: record.name.clone(),
            size,
        };
        match self.start_agent(&record, &definition, &selection, run) {
            Ok(slot) => {
                let pane = slot.pane.id;
                let view = &mut self.views[at];
                match replace.filter(|&old| view.slot(old).is_some()) {
                    Some(old) => {
                        if let Some(ended) = view.replace(old, slot) {
                            let _ = self.sessions.close(ended.pane.session_id());
                        }
                        view.show_pane(pane);
                    }
                    None => view.add_tab(slot),
                }
            }
            Err(error) => fail(self, error),
        }
        self.refresh_panel();
    }

    /// Runs `record`'s agent, already allowed, on a new pane, handed back to
    /// be placed: with its model, the MCP servers of `selection`, its skills
    /// as recorded, and what `run` adds. Trust and approval are checked again
    /// first.
    pub(super) fn start_agent(
        &mut self,
        record: &AgentSession,
        definition: &AgentDefinition,
        selection: &Selection,
        run: Run<'_>,
    ) -> Result<Slot, String> {
        let id = record.id;
        let root = &record.workspace;
        // Its skills exactly as recorded: a removed or changed one stops it here.
        let skills = crate::agents::Agents::skills_run(&mut self.services, &record.skills)?;
        // The session's model, with the key as saved now.
        let plan = self.agents.plan_with(
            record.agent.as_str(),
            root,
            record.model.as_ref(),
            &self.services,
            Key::Read,
        )?;
        let trust = self.spaces.trust_store();
        let approvals = self.services.mcp_approvals();
        alike_mcp::authorize(root, &selection.prepared, &trust, &approvals)
            .map_err(|denied| denied.to_string())?;
        let tools = run.workers.then(|| {
            Arc::new(crate::workers::WorkerTools::new(id, self.tx.clone()))
                as Arc<dyn alike_mcp::builtin::Tools>
        });
        let plan = self.agents.start_mcp(
            &self.services,
            id,
            definition,
            plan,
            &record.cwd,
            selection,
            tools,
            &trust,
            &approvals,
        )?;
        let stop_mcp = |app: &mut App, error: String| {
            app.services.mcp.stop(id.0);
            error
        };
        let plan =
            adapter::attach_skills(plan, &skills).map_err(|e| stop_mcp(self, e.to_string()))?;
        let plan = match run.task {
            Some(task) => adapter::attach_first_prompt(plan, task)
                .map_err(|e| stop_mcp(self, e.to_string()))?,
            None => plan,
        };
        let authorized = self
            .spaces
            .authorize(&plan)
            .map_err(|denied| stop_mcp(self, denied.to_string()))?;
        let pane = PaneId(self.next_pane);
        self.next_pane += 1;
        let events = Arc::new(AgentEvents {
            pane: crate::pane::events(pane, self.tx.clone()),
            mcp: self.services.mcp.clone(),
            session: id.0,
            run: self.services.mcp.run_token(id.0),
        });
        let session = self
            .agents
            .runtime
            .run(&self.sessions, id, authorized, run.size, events)
            .map_err(|error| stop_mcp(self, format!("{} could not start: {error}", record.name)))?;
        if let Some(pid) = session.pid() {
            self.services.mcp.set_owner(id.0, pid);
        }
        Ok(Slot {
            pane: Pane::new(pane, session, run.size),
            kind: Kind::Agent(id, run.title),
        })
    }

    // What the next launch gets

    fn pick_model(&mut self, agent: &str) {
        let Some(definition) = self.agents.definition(agent).cloned() else {
            return;
        };
        let current = self.draft(agent).and_then(|d| d.model.clone());
        let mut options = vec![PickOption {
            value: String::new(),
            label: "Its own configuration".to_owned(),
            detail: "its settings and your shell".to_owned(),
            chosen: false,
        }];
        for provider in self.services.provider_statuses() {
            let Some(found) = self.services.provider(provider.id.as_str()) else {
                continue;
            };
            if adapter::support(agent, found).is_err() {
                continue;
            }
            let key = match provider.credential {
                CredentialState::InKeychain => "key saved",
                CredentialState::Missing => "no key: Ctrl-g m saves one",
                CredentialState::NotNeeded => "no key needed",
            };
            for model in &provider.models {
                options.push(PickOption {
                    value: format!("{}\t{}", provider.id, model.id),
                    label: format!("{} · {}", provider.name, model.id),
                    detail: key.to_owned(),
                    chosen: false,
                });
            }
        }
        let selected = current
            .and_then(|m| {
                options
                    .iter()
                    .position(|o| o.value == format!("{}\t{}", m.provider, m.model))
            })
            .unwrap_or(0);
        self.dialog = Some(Dialog::Picker(Picker {
            title: format!("{}'s model for its next session", definition.name),
            options,
            multi: false,
            selected,
            purpose: PickFor::Model(agent.to_owned()),
        }));
    }

    fn pick_mcp(&mut self, agent: &str) {
        let Some(definition) = self.agents.definition(agent).cloned() else {
            return;
        };
        let transports = &definition.capabilities.mcp_transports;
        if let Err(reason) = adapter::mcp_support(agent, transports) {
            self.say(format!(
                "{} cannot use MCP servers from alike: {reason}",
                definition.name
            ));
            return;
        }
        let chosen = self.draft(agent).map(|d| d.mcp.clone()).unwrap_or_default();
        let options: Vec<PickOption> = self
            .services
            .mcp_servers()
            .into_iter()
            .filter(|s| {
                s.enabled
                    && s.scope == McpScope::Session
                    && transports.contains(&s.transport.kind())
            })
            .map(|s| PickOption {
                chosen: chosen.contains(&s.id),
                value: s.id.as_str().to_owned(),
                label: s.name.clone(),
                detail: s.description.clone(),
            })
            .collect();
        if options.is_empty() {
            // One chosen before may be off now, or attached by itself.
            if let Some(draft) = self.draft_mut(agent) {
                draft.mcp.clear();
            }
            self.refresh_panel();
            self.say("No MCP server is chosen at launch. Ctrl-g u adds one (attached to: chosen at launch); the others attach by themselves.");
            return;
        }
        self.dialog = Some(Dialog::Picker(Picker {
            title: format!(
                "MCP servers for {}'s next session (space ticks)",
                definition.name
            ),
            options,
            multi: true,
            selected: 0,
            purpose: PickFor::Mcp(agent.to_owned()),
        }));
    }

    fn pick_skills(&mut self, agent: &str) {
        let Some(definition) = self.agents.definition(agent).cloned() else {
            return;
        };
        if let Err(reason) = adapter::skills_support(agent) {
            self.say(format!(
                "{} cannot take skills from alike: {reason}",
                definition.name
            ));
            return;
        }
        let chosen = self
            .draft(agent)
            .map(|d| d.skills.clone())
            .unwrap_or_default();
        let options: Vec<PickOption> = self
            .services
            .skills()
            .into_iter()
            .filter(|s| s.scope == SkillScope::Session)
            .map(|s| PickOption {
                chosen: chosen.contains(&s.id),
                value: s.id.as_str().to_owned(),
                label: s.name.clone(),
                detail: s.description.clone(),
            })
            .collect();
        if options.is_empty() {
            if let Some(draft) = self.draft_mut(agent) {
                draft.skills.clear();
            }
            self.refresh_panel();
            self.say("No skill is chosen at launch. Ctrl-g k, then n, writes one.");
            return;
        }
        self.dialog = Some(Dialog::Picker(Picker {
            title: format!(
                "Skills for {}'s next session (space ticks)",
                definition.name
            ),
            options,
            multi: true,
            selected: 0,
            purpose: PickFor::Skills(agent.to_owned()),
        }));
    }

    /// What an agent's next launch gets, in a few words, for its row.
    pub fn draft_summary(&self, agent: &str) -> Option<String> {
        let draft = self.draft(agent)?;
        let mut parts = Vec::new();
        if let Some(model) = &draft.model {
            parts.push(model.model.clone());
        }
        if !draft.mcp.is_empty() {
            parts.push(format!("{} MCP", draft.mcp.len()));
        }
        match draft.skills.len() {
            0 => {}
            1 => parts.push("1 skill".to_owned()),
            n => parts.push(format!("{n} skills")),
        }
        match draft.workers {
            Some(Place::Beside) => parts.push("workers".to_owned()),
            Some(Place::Tab) => parts.push("workers in a tab".to_owned()),
            None => {}
        }
        (!parts.is_empty()).then(|| parts.join(" · "))
    }

    /// `w` on an agent: whether its next session can start agents, with
    /// `alike`'s own MCP server (ADR 0026), and where they open: beside it, then
    /// in a tab of their own (ADR 0028), then none again.
    fn toggle_workers(&mut self, agent: &str) {
        let Some(definition) = self.agents.definition(agent).cloned() else {
            return;
        };
        let transports = &definition.capabilities.mcp_transports;
        let support = adapter::mcp_support(agent, transports).and_then(|()| {
            if transports.contains(&alike_core::mcp::McpTransportKind::Stdio) {
                Ok(())
            } else {
                Err("it takes no stdio MCP servers".to_owned())
            }
        });
        if let Err(reason) = support {
            self.complain(format!(
                "{} cannot start agents: {reason}.",
                definition.name
            ));
            return;
        }
        let Some(draft) = self.draft_mut(agent) else {
            return;
        };
        draft.workers = match draft.workers {
            None => Some(Place::Beside),
            Some(Place::Beside) => Some(Place::Tab),
            Some(Place::Tab) => None,
        };
        let now = draft.workers;
        self.refresh_panel();
        let name = &definition.name;
        let no_git = self
            .view()
            .is_some_and(|v| v.panel.isolated == Some(Isolated::NoRepository));
        self.say(match now {
            Some(_) if no_git => format!(
                "{name}'s next session can start agents, once Git is set up here: g does that, on this Mac only (no GitHub, no account)."
            ),
            Some(Place::Beside) => format!(
                "{name}'s next session can start agents allowed here, each in a pane beside it."
            ),
            Some(Place::Tab) => format!(
                "{name}'s next session can start agents allowed here, in a tab of their own."
            ),
            None => format!("{name}'s next session starts no agents."),
        });
    }

    // Questions

    fn ask_trust_or_untrust(&mut self) {
        let Some(root) = self.current.root.clone() else {
            return;
        };
        if self.spaces.is_trusted(&root) {
            self.question = Some(Question {
                title: format!("Stop trusting “{}”?", self.current.name),
                lines: vec![
                    "Its agents stop, and the approvals given here are removed. Its sessions and worktrees stay.".to_owned(),
                ],
                yes: "stop trusting",
                ask: Ask::Untrust(root),
            });
        } else {
            self.ask_trust(root, None);
        }
    }

    fn ask_trust(&mut self, root: PathBuf, then: Option<Then>) {
        self.question = Some(Question {
            title: format!("Trust “{}”?", self.current.name),
            lines: vec![
                tilde(&root, self.spaces.home()),
                "Agents run only in folders you trust. Trust a folder only if you trust the code in it: a repository can hold files that try to steer an agent.".to_owned(),
                "You can stop trusting it at any time: t in the Agents panel.".to_owned(),
            ],
            yes: "trust",
            ask: Ask::Trust(root, then),
        });
    }

    /// Whether an agent works directly in `root`, without a worktree, now.
    fn runs_in_folder(&self, root: &Path) -> bool {
        self.agents
            .runtime
            .sessions_in(root)
            .iter()
            .any(|s| s.worktree.is_none() && s.state == SessionState::Running)
    }

    /// g in a plain folder, or a launch that needs it: asks to set Git up
    /// there (ADR 0030).
    fn ask_set_up_git(&mut self, then: Option<Then>) {
        let Some(root) = self.current.root.clone() else {
            return;
        };
        if self.setting_up.is_some() {
            self.say("Git is being set up: a moment.");
            return;
        }
        let busy = self.runs_in_folder(&root);
        // What can't be done is not asked about.
        if let Err(reason) = self.agents.git_setup(&root, self.spaces.home()) {
            let why = if busy && then.is_some() {
                "One agent at a time can work in this folder, and one is running. "
            } else {
                ""
            };
            self.complain(format!("{why}Git can't be set up here: {reason}."));
            return;
        }
        let mut lines = vec![format!("Folder: {}", tilde(&root, self.spaces.home()))];
        if busy {
            lines.push(
                "An agent is running in this folder. It goes on as it is, in your own files; another needs a copy of the folder, which Git makes."
                    .to_owned(),
            );
        }
        lines.extend([
            "Git keeps versions of a folder, on this Mac only: nothing is uploaded, and it needs no GitHub and no account.".to_owned(),
            "With it each agent works in a copy of its own, and can start others. Your files change only when you merge an agent's work.".to_owned(),
            "This adds a hidden .git folder, with a first version of every file here but those a .gitignore lists: agents' copies don't have them.".to_owned(),
            "If this folder goes on GitHub one day, that first version goes too: list private files in a .gitignore before you agree.".to_owned(),
        ]);
        self.question = Some(Question {
            title: format!("Set Git up in “{}”?", self.current.name),
            lines,
            yes: "set up",
            ask: Ask::SetUpGit(root, then),
        });
    }

    /// y to "Set Git up …?": done off the loop, as a large folder takes a while.
    pub(super) fn set_up_git(&mut self, root: PathBuf, then: Option<Then>) {
        let run = match self.agents.git_setup(&root, self.spaces.home()) {
            Ok(run) => run,
            Err(reason) => {
                self.complain(format!("Git can't be set up here: {reason}."));
                return;
            }
        };
        self.setting_up = Some(root.clone());
        self.refresh_panel();
        self.say("Setting Git up…");
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = run();
            let _ = tx.send(Msg::GitSetUp(root, result, then));
        });
    }

    /// Git was set up in `root`, or could not be.
    pub(super) fn git_set_up(
        &mut self,
        root: &Path,
        result: Result<usize, String>,
        then: Option<Then>,
    ) {
        self.setting_up = None;
        self.refresh_panel();
        let name = root.file_name().map_or_else(
            || root.display().to_string(),
            |n| n.to_string_lossy().into(),
        );
        match result {
            Ok(files) => self.say(format!(
                "Git is set up in {name}, on this Mac only ({files} file{}). Each agent started now gets a copy of its own.",
                if files == 1 { "" } else { "s" }
            )),
            Err(error) => {
                self.complain(format!("Git was not set up in {name}: {error}."));
                return;
            }
        }
        // What it goes on with may ask something. Only where the user still
        // is, with the keys in the panel: a box that opened while they type in
        // a pane could be answered by a y in the middle of a word.
        let waiting = self.screen == Screen::Space
            && self.mode == Mode::Normal
            && self.question.is_none()
            && self.dialog.is_none()
            && self.current.root.as_deref() == Some(root)
            && self
                .view()
                .is_some_and(|v| v.sidebar == Sidebar::Agents && v.focus == Focus::Sidebar);
        if waiting && then.is_some() {
            self.go_on(then);
        }
    }

    fn ask_approve(
        &mut self,
        plan: LaunchPlan,
        agent: bool,
        servers: Vec<Prepared>,
        workers: bool,
        skills: &[String],
        then: Then,
    ) {
        let name = plan.name.clone();
        let folder = tilde(&plan.workspace, self.spaces.home());
        let mut lines = vec![format!("Folder: {folder}")];
        if agent {
            let command = std::iter::once(plan.program.display().to_string())
                .chain(plan.args.iter().cloned())
                .collect::<Vec<_>>()
                .join(" ");
            lines.push(format!("Program: {command}"));
            lines.push(match &plan.configuration {
                SessionConfiguration::App {
                    provider_name,
                    model,
                    endpoint,
                    credential,
                    ..
                } => format!(
                    "Model: {model} from {provider_name}, at {endpoint}. {name} sends your code and prompts there{}; alike's setting replaces any in your shell for these sessions.",
                    if *credential == CredentialState::InKeychain { ", with your saved key" } else { "" }
                ),
                SessionConfiguration::Agent { .. } => {
                    format!("Model: {name}'s own configuration (its settings and your shell).")
                }
            });
            lines.push(match self.isolation_of(&plan.workspace) {
                Isolated::Worktrees { .. } => {
                    "Each session works in a Git worktree of its own, on its own branch: your working tree and branch are not touched.".to_owned()
                }
                Isolated::Refused(reason) => format!("It cannot start here: {reason}."),
                Isolated::NoRepository => {
                    "Not isolated (this folder has no Git): it works directly in your files, one agent at a time. g in the Agents panel sets Git up, on this Mac only.".to_owned()
                }
                Isolated::Shared(reason) => {
                    format!("Not isolated ({reason}): it works directly in your files, one agent at a time.")
                }
            });
        }
        for prepared in &servers {
            lines.push(describe_server(prepared, &name));
        }
        if workers {
            lines.push(format!(
                "alike (built in): {name} may start agents already allowed in this folder, up to {} at a time, each in a pane beside it and a worktree of its own, and read their screens and changes. Each uses your provider account.",
                crate::workers::MAX_RUNNING
            ));
        }
        if !skills.is_empty() {
            lines.push(format!(
                "Skills: {} (instructions only: they run nothing).",
                skills.join(", ")
            ));
        }
        let (title, last) = if agent {
            (
                format!("Allow {name} to work in “{}”?", self.current.name),
                format!(
                    "{name} runs as you, with access to your files, network and credentials, as if you started it in a terminal yourself. This allows it in this folder only: r in the Agents panel takes it back."
                ),
            )
        } else if servers.is_empty() {
            (
                format!("Allow {name} to start agents in “{}”?", self.current.name),
                "This allows it in this folder only: stopping trusting the folder takes it back."
                    .to_owned(),
            )
        } else {
            let what = match servers.as_slice() {
                [one] => format!("the MCP server {}", one.server.name),
                many => format!("{} MCP servers", many.len()),
            };
            (
                format!("Allow {what} in “{}”?", self.current.name),
                "MCP servers run as you. This allows exactly this configuration in this folder only: a change to a server's command, arguments, URL or variables asks again.".to_owned(),
            )
        };
        lines.push(last);
        self.question = Some(Question {
            title,
            lines,
            yes: "allow",
            ask: Ask::Approve(Box::new(plan), agent, servers, workers, then),
        });
    }

    /// y to "Trust …?": trusts the folder, then goes on.
    pub(super) fn trust(&mut self, root: &Path, then: Option<Then>) {
        if let Err(error) = self.spaces.set_trust(root, true) {
            self.complain(format!("Could not trust it: {error}"));
            return;
        }
        self.refresh_trust(root);
        self.go_on(then);
    }

    /// y to "Stop trusting …?": approvals go and agents stop.
    pub(super) fn untrust(&mut self, root: &Path) {
        // Its trust may be gone though not all of its approvals are: its agents
        // stop all the same.
        let result = self.spaces.set_trust(root, false);
        if self.spaces.is_trusted(root) {
            let error = result.err().unwrap_or_default();
            self.complain(format!("Could not stop trusting it: {error}"));
            return;
        }
        let stopped = self.agents.runtime.stop_in(&self.sessions, root);
        let here: Vec<AgentSessionId> = self
            .agents
            .runtime
            .sessions_in(root)
            .iter()
            .map(|s| s.id)
            .collect();
        self.mark_stopping(|kind| matches!(kind, Kind::Agent(id, _) if here.contains(id)));
        self.refresh_trust(root);
        if let Err(error) = result {
            self.complain(format!(
                "Its agents stopped, but not all of its trust and approvals could be removed: {error}"
            ));
            return;
        }
        self.say(match stopped {
            0 => {
                "No longer trusted: agents cannot run here, and its approvals are gone.".to_owned()
            }
            n => format!(
                "No longer trusted: {n} running agent(s) stopped, and its approvals are gone."
            ),
        });
    }

    /// y to "Allow …?": records the approval, if the folder is still the one
    /// open and still trusted, then goes on.
    pub(super) fn approve(
        &mut self,
        plan: &LaunchPlan,
        agent: bool,
        servers: &[Prepared],
        workers: bool,
        then: Then,
    ) {
        let root = &plan.workspace;
        if self.current.root.as_deref() != Some(root.as_path()) || !self.spaces.is_trusted(root) {
            self.complain("The folder changed while asking; nothing was allowed.");
            return;
        }
        if agent && let Err(error) = self.spaces.approve(plan) {
            self.complain(format!("Could not allow it: {error}"));
            return;
        }
        if !servers.is_empty() {
            let pairs: Vec<(&str, &alike_mcp::Material)> = servers
                .iter()
                .map(|p| (p.server.id.as_str(), &p.material))
                .collect();
            if let Err(error) = self.services.mcp_approvals().approve(root, &pairs) {
                self.complain(format!("Could not allow the MCP servers: {error}"));
                return;
            }
        }
        if workers
            && let Err(error) = self.services.mcp_approvals().approve_built_in(
                root,
                alike_core::mcp::WORKERS_SERVER,
                crate::workers::VERSION,
            )
        {
            self.complain(format!("Could not allow starting agents: {error}"));
            return;
        }
        self.go_on(Some(then));
    }

    fn go_on(&mut self, then: Option<Then>) {
        match then {
            Some(Then::Launch(agent)) => self.launch(&agent),
            Some(Then::Run(id)) => {
                let ended = self.view().and_then(|v| v.agent_pane(id)).filter(|&pane| {
                    self.view()
                        .and_then(|v| v.slot(pane))
                        .is_some_and(|s| s.pane.exit().is_some())
                });
                self.run_session(id, ended);
            }
            None => self.refresh_panel(),
        }
    }

    /// After trust changed: the space as shown, and the panel.
    fn refresh_trust(&mut self, root: &Path) {
        let trusted = self.spaces.is_trusted(root);
        for view in &mut self.views {
            if view.root() == Some(root) {
                view.info.trusted = trusted;
            }
        }
        if self.current.root.as_deref() == Some(root) {
            self.current.trusted = trusted;
        }
        self.refresh_panel();
    }

    fn revoke(&mut self, agent: &str, name: &str) {
        let Some(root) = self.current.root.clone() else {
            return;
        };
        match self.spaces.revoke(&root, agent) {
            Ok(()) => self.say(format!(
                "{name} is no longer allowed here; it asks again next time."
            )),
            Err(error) => self.complain(format!("Could not take it back: {error}")),
        }
        self.refresh_panel();
    }

    // Sessions

    fn stop_session(&mut self, session: &AgentSession) {
        if session.state != SessionState::Running {
            self.say(format!("{} is not running.", session.name));
            return;
        }
        match self.agents.runtime.stop(&self.sessions, session.id) {
            Ok(()) => {
                let id = session.id;
                self.mark_stopping(|kind| matches!(kind, Kind::Agent(agent, _) if *agent == id));
                self.say(format!(
                    "Stopping {}. Its session and worktree stay.",
                    session.name
                ));
            }
            Err(error) => self.complain(error.to_string()),
        }
    }

    /// c: what the agent changed, in a pager, in a tab of its own.
    fn review(&mut self, session: &AgentSession) {
        let Some(at) = self.view_at() else {
            return;
        };
        let changes = match self.agents.changes(session) {
            Ok(changes) => changes,
            Err(error) => {
                self.complain(error);
                return;
            }
        };
        let text = crate::agents::review(&session.name, &changes);
        let file = std::env::temp_dir().join(format!(
            "alike-review-{}-{}.txt",
            std::process::id(),
            session.id.0
        ));
        if let Err(error) = write_private(&file, text.as_bytes()) {
            self.complain(format!("Could not write the review: {error}"));
            return;
        }
        // The user's LESS could make less quit at once on a short review.
        let env = self
            .agents
            .env()
            .iter()
            .filter(|(name, _)| name != "LESS")
            .cloned()
            .collect();
        let program = Program::Exec {
            program: self.agents.program("less", "/usr/bin/less"),
            args: vec!["-R".into(), "-+F".into(), file.into_os_string()],
            cwd: Some(session.cwd.clone()),
            env: Environment::Exactly(env),
        };
        let size = self.new_pane_size(at);
        match self.start(
            &program,
            Kind::Review(session.id, session.name.clone()),
            size,
        ) {
            Ok(slot) => self.views[at].add_tab(slot),
            Err(error) => self.complain(format!("Could not show the changes: {error}")),
        }
    }

    /// o: a shell in the session's workspace, to look around or use Git there.
    fn open_shell_in(&mut self, session: &AgentSession) {
        let Some(at) = self.view_at() else {
            return;
        };
        let program = Program::LoginShell {
            cwd: Some(session.cwd.clone()),
            env: self
                .current
                .id
                .iter()
                .map(|id| ("ALIKE_SPACE".to_owned(), id.clone()))
                .collect(),
        };
        let size = self.new_pane_size(at);
        match self.start(&program, Kind::Shell, size) {
            Ok(slot) => self.views[at].add_tab(slot),
            Err(error) => self.complain(format!("Could not start a shell: {error}")),
        }
    }

    /// d: asks to remove a stopped session, saying what goes and what stays.
    fn ask_remove(&mut self, session: &AgentSession) {
        if session.state == SessionState::Running {
            self.complain(format!(
                "{} is running: stop it first (s here, or ctrl-g x on its pane).",
                session.name
            ));
            return;
        }
        let (lines, discard) = match &session.worktree {
            None => (
                vec!["It worked directly in your folder: nothing there is deleted.".to_owned()],
                false,
            ),
            Some(worktree) => {
                let path = tilde(&worktree.path, self.spaces.home());
                let mut lines = Vec::new();
                // On a branch the agent made itself, or on none, if its HEAD is
                // not on the session's own.
                let mut elsewhere = None;
                let mut read = true;
                let discard = match self.agents.changes(session) {
                    Ok(changes) => {
                        lines.push(format!("Its workspace {path} is deleted."));
                        if changes.uncommitted {
                            lines.push(
                                "Its changes that are not committed are discarded.".to_owned(),
                            );
                        }
                        if changes.submodules {
                            lines.push(
                                "It has Git submodules: commits made inside them are deleted too."
                                    .to_owned(),
                            );
                        }
                        if changes.branch.as_ref() != Some(&worktree.branch) && changes.commits > 0
                        {
                            elsewhere = Some((changes.branch, changes.commits));
                        }
                        changes.uncommitted || changes.submodules
                    }
                    Err(_) if !worktree.path.exists() => {
                        lines.push(format!("Its workspace {path} is gone already."));
                        false
                    }
                    Err(error) => {
                        read = false;
                        lines.push(format!("Its workspace {path} is deleted."));
                        lines.push(format!(
                            "What it changed could not be read ({error}): changes that are not committed are discarded."
                        ));
                        true
                    }
                };
                let branch = &worktree.branch;
                lines.push(match (self.agents.commits(session), elsewhere) {
                    (Ok(0), Some((Some(other), n))) => format!(
                        "The branch {other} keeps its {n} commit(s): nothing committed is deleted."
                    ),
                    (Ok(_), Some((None, n))) => format!(
                        "Its {n} commit(s) are on no branch, and are given one: nothing committed is deleted."
                    ),
                    (Ok(0), None) if read => {
                        format!("Its branch {branch} has no commits, and goes too.")
                    }
                    (Ok(n @ 1..), _) => format!(
                        "Its branch {branch} keeps its {n} commit(s): nothing committed is deleted."
                    ),
                    _ => {
                        "A branch with commits is kept: nothing committed is deleted.".to_owned()
                    }
                });
                (lines, discard)
            }
        };
        self.question = Some(Question {
            title: format!("Remove this {} session?", session.name),
            lines,
            yes: "remove",
            ask: Ask::Remove(session.id, discard),
        });
    }

    /// y to "Remove …?".
    pub(super) fn remove_session(&mut self, id: AgentSessionId, discard: bool) {
        let Some(session) = self.agents.runtime.get(id) else {
            return;
        };
        if session.state == SessionState::Running {
            self.complain(format!("{} is running: stop it first.", session.name));
            return;
        }
        match self.agents.remove(&session, discard) {
            Ok(kept) => {
                // Its ended agent's pane and its review go with it.
                let panes: Vec<PaneId> = self
                    .views
                    .iter()
                    .flat_map(|v| &v.slots)
                    .filter(|slot| {
                        matches!(&slot.kind, Kind::Agent(session, _) | Kind::Review(session, _) if *session == id)
                    })
                    .map(|s| s.pane.id)
                    .collect();
                for pane in panes {
                    self.close(pane);
                }
                match kept {
                    Some((branch, commits)) => self.say(format!(
                        "Removed. Its branch {branch} keeps its {commits} commit(s): `git merge {branch}` brings them into yours."
                    )),
                    None => self.say("Removed."),
                }
            }
            Err(error) => self.complain(format!("Could not remove it: {error}")),
        }
        self.refresh_panel();
    }
}

impl App {
    /// Marks the agent panes `which` picks as hung up from outside, so their
    /// exit is looked for.
    pub(super) fn mark_stopping(&mut self, which: impl Fn(&Kind) -> bool) {
        for slot in self.views.iter_mut().flat_map(|v| &mut v.slots) {
            if which(&slot.kind) {
                slot.pane.mark_stopping();
            }
        }
    }

    /// Brings the panel's sessions up to date with the runtime (running,
    /// ended), without asking Git again. Cheap enough for every frame.
    pub fn refresh_states(&mut self) {
        let Some(at) = self.view_at() else {
            return;
        };
        if self.views[at].sidebar != Sidebar::Agents {
            return;
        }
        for row in &mut self.views[at].panel.rows {
            if let PanelRow::Session(session) = row
                && let Some(now) = self.agents.runtime.get(session.id)
            {
                **session = now;
            }
        }
    }

    /// Whether a pane hung up from outside is still ending.
    pub fn any_stopping(&self) -> bool {
        !self.ending.is_empty()
            || self
                .views
                .iter()
                .flat_map(|v| &v.slots)
                .any(|s| s.pane.is_stopping())
    }

    /// Records the exits of panes hung up from outside that have ended.
    pub fn settle_stopped(&mut self) {
        let mut ended = false;
        for slot in self.views.iter_mut().flat_map(|v| &mut v.slots) {
            ended |= slot.pane.settle();
        }
        let runtime = &self.agents.runtime;
        let before = self.ending.len();
        self.ending.retain(|&id| {
            runtime
                .get(id)
                .is_some_and(|s| s.state == SessionState::Running)
        });
        ended |= self.ending.len() != before;
        if ended {
            self.refresh_panel();
        }
    }
}

/// A running agent's terminal events, and the end of the MCP servers started
/// for this run when it exits.
struct AgentEvents {
    pane: Arc<dyn SessionEvents>,
    mcp: Arc<McpRuntime>,
    session: u32,
    run: Option<u64>,
}

impl SessionEvents for AgentEvents {
    fn output(&self, bytes: Vec<u8>) {
        self.pane.output(bytes);
    }

    fn error(&self, message: String) {
        self.pane.error(message);
    }

    fn exited(&self, exit: TerminalExit) {
        self.pane.exited(exit);
        // Off the terminal's thread: stopping waits for the servers to exit.
        // Only this run's: a restart may have started another already.
        if let Some(token) = self.run {
            let (mcp, session) = (self.mcp.clone(), self.session);
            std::thread::spawn(move || mcp.stop_run(session, token));
        }
    }
}

/// What the approval says about an MCP server: how it runs, exactly.
fn describe_server(prepared: &Prepared, agent: &str) -> String {
    let server = &prepared.server;
    match &prepared.material.transport {
        MaterialTransport::Stdio { program, args } => {
            let command = std::iter::once(program.display().to_string())
                .chain(args.iter().map(|a| {
                    if a.is_empty() || a.contains(char::is_whitespace) {
                        format!("“{a}”")
                    } else {
                        a.clone()
                    }
                }))
                .collect::<Vec<_>>()
                .join(" ");
            let variables: Vec<String> = server
                .env
                .iter()
                .map(|v| match v.source {
                    McpEnvSource::Secret => format!("{} (saved secret)", v.name),
                    McpEnvSource::Inherit => format!("{} (from your shell)", v.name),
                })
                .collect();
            let variables = if variables.is_empty() {
                String::new()
            } else {
                format!(" Variables: {}.", variables.join(", "))
            };
            format!(
                "MCP server {} (stdio): {command}. Started by alike when {agent} connects, with no other variables of yours.{variables}",
                server.name
            )
        }
        MaterialTransport::StreamableHttp { url } => {
            format!(
                "MCP server {} (HTTP): {url}. {agent} connects to it directly.",
                server.name
            )
        }
    }
}

/// The row a panel row is, to find it again when the panel is read again.
fn selected(row: &PanelRow) -> Selected {
    match row {
        PanelRow::Agent(agent) => Selected::Agent(agent.definition.id.as_str().to_owned()),
        PanelRow::Session(session) => Selected::Session(session.id),
    }
}

/// Writes `file` readable only by the user, replacing it.
fn write_private(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let _ = fs::remove_file(file);
    let mut out = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(file)?;
    out.write_all(bytes)
}

#[cfg(test)]
mod tests {
    use alike_core::id::IntegrationId;

    use super::*;
    use crate::spaces::Spaces;

    fn app() -> (tempfile::TempDir, App) {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        std::fs::create_dir(&home).unwrap();
        let spaces = Spaces::new(temp.path().join("data"), home.clone());
        let (tx, _rx) = std::sync::mpsc::channel();
        (temp, App::new(spaces, home, tx, (100, 30)))
    }

    /// Launching with a server that is gone is refused, so there must be a way
    /// to choose again when no other is left to choose.
    #[test]
    fn a_choice_that_is_gone_can_be_taken_back() {
        let (_temp, mut app) = app();
        app.current.root = Some("/a".into());
        let gone = IntegrationId::new("gone").unwrap();
        let draft = app.draft_mut("claude-code").unwrap();
        draft.mcp = vec![gone.clone()];
        draft.skills = vec![gone];
        app.pick_mcp("claude-code");
        assert!(app.dialog.is_none());
        assert!(app.draft("claude-code").unwrap().mcp.is_empty());
        // Skills: the built-in ones can still be chosen, and the one that is
        // gone is not among them.
        app.pick_skills("claude-code");
        match app.dialog.take() {
            Some(Dialog::Picker(picker)) => assert!(picker.values().is_empty()),
            _ => assert!(app.draft("claude-code").unwrap().skills.is_empty()),
        }
    }
}

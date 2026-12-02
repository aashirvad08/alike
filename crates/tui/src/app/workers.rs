//! The answers to an orchestrating agent's tools (ADR 0026, `crate::workers`):
//! asked on the session's own socket, answered here with what the app knows.

use std::path::Path;

use serde_json::json;
use x8ai_core::agent::{AgentDefinition, AgentSessionId};

use super::App;
use crate::agents::{Isolated, Key};
use crate::workers::{Call, MAX_RUNNING};

impl App {
    /// Answers a tool call of a session's agent.
    pub(super) fn answer_tool(&mut self, call: Call) {
        let answer = match call.tool.as_str() {
            _ if !call.arguments.is_object() => Err("the arguments must be an object".to_owned()),
            "list_agents" => self.list_agents(call.session),
            other => Err(format!("unknown tool: {other}")),
        };
        let _ = call.reply.send(answer);
    }

    /// The agents session `session`'s agent may start now, each as Enter on its
    /// row in the Agents panel would start it, and why each other can't be.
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
            "workers": [],
            "maxRunning": MAX_RUNNING,
        });
        Ok(serde_json::to_string_pretty(&answer).expect("serializable"))
    }

    /// Why `definition`'s agent can't be started as a worker in `root` now, as
    /// its next launch is chosen there; `None` when it can.
    fn why_not_worker(&mut self, definition: &AgentDefinition, root: &Path) -> Option<String> {
        if !self.spaces.is_trusted(root) {
            return Some("this folder is not trusted".to_owned());
        }
        match self.agents.isolation_of(root) {
            Isolated::Worktrees { .. } => {}
            Isolated::Shared(reason) | Isolated::Refused(reason) => {
                return Some(format!(
                    "each worker needs a Git worktree of its own, and {reason}"
                ));
            }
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
                "{} isn't allowed in this folder with its launch choices; the user allows it in x8ai's Agents panel (Ctrl-g a)",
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
        let missing: Vec<String> = x8ai_mcp::unapproved(root, &selection.prepared, &approvals)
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

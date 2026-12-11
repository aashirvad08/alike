//! Giving another space what this one has (ADR 0027): its add-ons, its agents'
//! launch choices, and copies of its folder's MCP servers, with their saved
//! secrets, and of its folder's skills. The user ticks what goes, a question
//! says exactly what, and only `y` copies. Never trust, approvals, sessions or
//! worktrees.

use std::path::{Path, PathBuf};

use alike_core::mcp::{McpScope, McpScopeKind, McpServer, McpServerTransport};
use alike_core::skill::{Skill, SkillInput, SkillScope};

use super::{App, Ask, Dialog, Draft, Question};
use crate::dialog::{PickFor, PickOption, Picker};

/// What the open space has to give: its add-ons, its agents' launch choices,
/// and its folder's MCP servers and skills. The last three only to a space
/// with a folder.
struct Offer {
    addons: Vec<String>,
    /// Each agent's launch choices, by its id.
    drafts: Vec<(String, Draft)>,
    servers: Vec<McpServer>,
    skills: Vec<Skill>,
}

impl App {
    fn offer(&mut self, to_folder: bool) -> Offer {
        let root = self.current.root.clone();
        let addons = self
            .spaces
            .space(root.as_deref())
            .map(|s| s.addons)
            .unwrap_or_default();
        let (Some(root), true) = (root, to_folder) else {
            return Offer {
                addons,
                drafts: Vec::new(),
                servers: Vec::new(),
                skills: Vec::new(),
            };
        };
        let mut drafts: Vec<(String, Draft)> = self
            .drafts
            .iter()
            .filter(|((r, _), draft)| *r == root && !is_default(draft))
            .map(|((_, agent), draft)| (agent.clone(), draft.clone()))
            .collect();
        drafts.sort_by(|a, b| a.0.cmp(&b.0));
        let here = |scope: &str| Path::new(scope) == root;
        let servers = self
            .services
            .mcp_servers()
            .into_iter()
            .filter(|s| matches!(&s.scope, McpScope::Workspace { root } if here(root)))
            .collect();
        let skills = self
            .services
            .skills()
            .into_iter()
            .filter(|s| matches!(&s.scope, SkillScope::Workspace { root } if here(root)))
            .collect();
        Offer {
            addons,
            drafts,
            servers,
            skills,
        }
    }

    /// Whether the open space has anything to give.
    pub(super) fn has_anything_to_share(&mut self) -> bool {
        let offer = self.offer(true);
        !(offer.addons.is_empty()
            && offer.drafts.is_empty()
            && offer.servers.is_empty()
            && offer.skills.is_empty())
    }

    /// The space `to` is chosen: what goes to it, all ticked.
    pub(super) fn choose_what_to_share(&mut self, to: &str) {
        let Some((name, folder)) = self.space_named(to) else {
            self.complain("That space is gone.");
            return;
        };
        let offer = self.offer(folder.is_some());
        let mut options = Vec::new();
        let mut option = |value: String, label: String, detail: String| {
            options.push(PickOption {
                value,
                label,
                detail,
                chosen: true,
            });
        };
        if !offer.addons.is_empty() {
            option(
                "addons".to_owned(),
                "Add-ons".to_owned(),
                offer.addons.join(", "),
            );
        }
        if !offer.drafts.is_empty() {
            let detail = offer
                .drafts
                .iter()
                .map(|(agent, _)| self.agent_name(agent))
                .collect::<Vec<_>>()
                .join(", ");
            option("launch".to_owned(), "Launch choices".to_owned(), detail);
        }
        for server in &offer.servers {
            option(
                format!("mcp:{}", server.id),
                format!("MCP server {}", server.name),
                transport_name(&server.transport).to_owned(),
            );
        }
        for skill in &offer.skills {
            option(
                format!("skill:{}", skill.id),
                format!("Skill {}", skill.name),
                String::new(),
            );
        }
        if options.is_empty() {
            self.say(if folder.is_some() {
                "This space has nothing to give: no add-ons, launch choices, or MCP servers or skills of its own folder."
            } else {
                "This space has no add-ons to give; launch choices, MCP servers and skills go only to a space with a folder."
            });
            return;
        }
        self.dialog = Some(Dialog::Picker(Picker {
            title: format!("What goes to “{name}”? (space ticks)"),
            options,
            multi: true,
            selected: 0,
            purpose: PickFor::ShareWhat(to.to_owned()),
        }));
    }

    /// What goes is chosen: ask, saying exactly what.
    pub(super) fn ask_share_what(&mut self, to: &str, items: Vec<String>) {
        if items.is_empty() {
            self.say("Nothing was chosen, so nothing is given.");
            return;
        }
        let Some((name, folder)) = self.space_named(to) else {
            self.complain("That space is gone.");
            return;
        };
        let offer = self.offer(folder.is_some());
        let mut lines = Vec::new();
        if items.iter().any(|i| i == "addons") {
            lines.push(format!("Add-ons: {}.", offer.addons.join(", ")));
        }
        if items.iter().any(|i| i == "launch") {
            let each: Vec<String> = offer
                .drafts
                .iter()
                .map(|(agent, _)| {
                    let summary = self.draft_summary(agent).unwrap_or_default();
                    format!("{} → {summary}", self.agent_name(agent))
                })
                .collect();
            lines.push(format!(
                "Launch choices, replacing those there: {}.",
                each.join("; ")
            ));
        }
        for server in offer
            .servers
            .iter()
            .filter(|s| items.contains(&format!("mcp:{}", s.id)))
        {
            let secrets: Vec<&str> = server.secret_names().collect();
            lines.push(format!(
                "A copy of the MCP server {} ({}): {}.{}",
                server.name,
                transport_name(&server.transport),
                command(&server.transport),
                if secrets.is_empty() {
                    String::new()
                } else {
                    format!(" Its saved secrets are copied too: {}.", secrets.join(", "))
                }
            ));
        }
        for skill in offer
            .skills
            .iter()
            .filter(|s| items.contains(&format!("skill:{}", s.id)))
        {
            lines.push(format!("A copy of the skill {}.", skill.name));
        }
        lines.push(
            "These are copies: changing one later leaves the other as it is. Trust and approvals are not given: a copied MCP server is asked about at its first launch there."
                .to_owned(),
        );
        self.question = Some(Question {
            title: format!("Give “{name}” these?"),
            lines,
            yes: "give",
            ask: Ask::Share {
                to: to.to_owned(),
                items,
            },
        });
    }

    /// `y`: copies what was chosen to space `to`.
    pub(super) fn share(&mut self, to: &str, items: &[String]) {
        let Some((name, folder)) = self.space_named(to) else {
            self.complain("That space is gone.");
            return;
        };
        let offer = self.offer(folder.is_some());
        let mut given = Vec::new();
        let mut problems = Vec::new();
        if items.iter().any(|i| i == "addons") && !offer.addons.is_empty() {
            let ids: Vec<&str> = offer.addons.iter().map(String::as_str).collect();
            match self.spaces.add_addons_to(to, &ids) {
                Ok(_) => given.push("its add-ons".to_owned()),
                Err(error) => problems.push(error),
            }
        }
        if let Some(folder) = &folder {
            if items.iter().any(|i| i == "launch") && !offer.drafts.is_empty() {
                for (agent, draft) in &offer.drafts {
                    self.drafts
                        .insert((folder.clone(), agent.clone()), draft.clone());
                }
                given.push("its launch choices".to_owned());
            }
            for server in &offer.servers {
                if !items.contains(&format!("mcp:{}", server.id)) {
                    continue;
                }
                match self.services.mcp_copy(server.id.as_str(), folder) {
                    Ok((copy, missing)) => {
                        given.push(format!("the MCP server {}", copy.name));
                        if !missing.is_empty() {
                            problems.push(format!(
                                "{}'s {} had no saved value, so the copy has none either: s in the MCP panel saves one",
                                server.name,
                                missing.join(", ")
                            ));
                        }
                    }
                    Err(error) => problems.push(format!("{}: {error}", server.name)),
                }
            }
            for skill in &offer.skills {
                if !items.contains(&format!("skill:{}", skill.id)) {
                    continue;
                }
                let input = SkillInput {
                    name: skill.name.clone(),
                    description: skill.description.clone(),
                    instructions: skill.instructions.clone(),
                    allowed_tools: skill.allowed_tools.clone(),
                    scope: McpScopeKind::Workspace,
                };
                match self.services.skill_add(&input, Some(folder)) {
                    Ok(copy) => given.push(format!("the skill {}", copy.name)),
                    Err(error) => problems.push(format!("{}: {error}", skill.name)),
                }
            }
        }
        self.refresh_list();
        self.refresh_panel();
        let given = if given.is_empty() {
            "nothing".to_owned()
        } else {
            given.join(", ")
        };
        if problems.is_empty() {
            self.say(format!("“{name}” now has {given}."));
        } else {
            self.complain(format!(
                "“{name}” now has {given}. But: {}.",
                problems.join("; ")
            ));
        }
    }

    /// Space `id`'s name, as the lists show it, and its folder.
    fn space_named(&mut self, id: &str) -> Option<(String, Option<PathBuf>)> {
        let space = self.spaces.all_spaces().into_iter().find(|s| s.id == id)?;
        let name = space.root.as_deref().map_or_else(
            || "Home".to_owned(),
            |r| {
                r.file_name().map_or_else(
                    || r.display().to_string(),
                    |n| n.to_string_lossy().into_owned(),
                )
            },
        );
        Some((name, space.root))
    }

    fn agent_name(&self, agent: &str) -> String {
        self.agents
            .definition(agent)
            .map_or_else(|| agent.to_owned(), |d| d.name.clone())
    }
}

/// Launch choices that choose nothing.
fn is_default(draft: &Draft) -> bool {
    draft.model.is_none()
        && draft.mcp.is_empty()
        && draft.skills.is_empty()
        && draft.workers.is_none()
}

fn transport_name(transport: &McpServerTransport) -> &'static str {
    match transport {
        McpServerTransport::Stdio { .. } => "stdio",
        McpServerTransport::StreamableHttp { .. } => "Streamable HTTP",
    }
}

/// What a server runs, or where it is, as the approval shows it.
fn command(transport: &McpServerTransport) -> String {
    match transport {
        McpServerTransport::Stdio { command, args } => std::iter::once(command.clone())
            .chain(args.iter().cloned())
            .collect::<Vec<_>>()
            .join(" "),
        McpServerTransport::StreamableHttp { url } => url.clone(),
    }
}

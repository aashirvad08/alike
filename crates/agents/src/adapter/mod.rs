//! Agent adapters: how one agent is pointed at a provider and a model
//! (docs/models.md, ADR 0015, ADR 0016).
//!
//! The provider layer (`alike-providers`) knows providers and models and nothing
//! about agents. An adapter knows one agent: which providers it can use and
//! through which of their endpoints, the documented variables and flags that
//! configure it, and which variables of the user's shell would otherwise decide
//! its provider, model or credentials. Agents are looked up by id in one table
//! ([`adapter`]); nothing else in the app tells agents apart.
//!
//! [`configure`] applies an adapter to a launch. The precedence rule (ADR 0015):
//! when the app configures a session's provider, every variable the adapter
//! controls is removed from the inherited environment and the adapter's are set,
//! so the agent sees the app's provider configuration and nothing else; the rest
//! of the environment is unchanged. When the app configures nothing, the
//! environment is inherited as it is. The two are never mixed.
//!
//! An adapter can also give its agent MCP servers for one session
//! (docs/mcp.md, ADR 0017): [`attach_mcp`] adds, through the agent's documented
//! per-session mechanism, where each server is. The app starts stdio servers
//! itself; the agent is told to run the app's bridge to reach them, so it never
//! sees their command, their variables or their secrets. An agent whose adapter
//! does not implement it, or that has no adapter, gets no MCP servers.
//!
//! Skills (docs/catalog.md) work the same way: [`attach_skills`] gives the
//! agent a session's skill instructions through its documented per-session
//! mechanism, or refuses. A skill is text; it changes nothing else.

mod claude_code;
mod codex;
mod opencode;

use std::fmt;
use std::path::PathBuf;

use alike_core::agent::SessionConfiguration;
use alike_core::id::IntegrationId;
use alike_core::mcp::McpTransportKind;
use alike_core::model::{
    CredentialState, MODEL_ID_RULE, ModelProviderDefinition, ModelSelection, ProviderAuth,
    ProviderEndpoint, is_model_id,
};
use alike_core::skill::SkillRef;
use alike_secrets::SecretValue;

pub use claude_code::ClaudeCode;
pub use codex::Codex;
pub use opencode::OpenCode;

use crate::runtime::{LaunchPlan, ProviderRoute};

/// What an adapter sets up for one session.
#[derive(Clone, PartialEq, Eq)]
pub struct Configuration {
    /// Variables to set. May hold the credential.
    pub env: Vec<(String, String)>,
    /// Arguments added after the definition's own, such as `--model <id>`.
    pub args: Vec<String>,
    /// Where the agent will send its model requests, and the credential.
    pub endpoint: String,
}

impl fmt::Debug for Configuration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Configuration")
            .field("env", &names(&self.env))
            .field("args", &self.args)
            .field("endpoint", &self.endpoint)
            .finish()
    }
}

/// The names of `env`, for anything printed: values may be credentials.
pub(crate) fn names(env: &[(String, String)]) -> Vec<&str> {
    env.iter().map(|(name, _)| name.as_str()).collect()
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConfigureError {
    #[error("{agent} cannot use {provider}: {reason}")]
    Unsupported {
        agent: String,
        provider: String,
        reason: String,
    },
    #[error("the app cannot configure {0}'s model; run it with its own configuration")]
    NoAdapter(String),
    #[error("no API key for {0} is saved; add one in Models")]
    MissingCredential(String),
    #[error("model id {0:?} {MODEL_ID_RULE}")]
    InvalidModel(String),
    #[error("{agent} cannot use MCP servers from the app: {reason}")]
    McpUnsupported { agent: String, reason: String },
    #[error("{agent} cannot take skills from the app: {reason}")]
    SkillsUnsupported { agent: String, reason: String },
    #[error("the skills attached are too long together (at most {MAX_SKILLS_TEXT} bytes)")]
    SkillsTooLong,
    #[error("{agent} cannot be given a first prompt: {reason}")]
    FirstPrompt { agent: String, reason: String },
}

/// Most skill text passed to an agent for one session.
pub const MAX_SKILLS_TEXT: usize = 64 * 1024;

/// A skill as an agent is given it for one session: exactly as recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentSkill {
    pub reference: SkillRef,
    pub name: String,
    pub instructions: String,
}

/// An MCP server as an agent is told about it for one session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentMcpServer {
    pub id: IntegrationId,
    pub transport: AgentMcpTransport,
}

impl AgentMcpServer {
    /// The name the agent shows it under: prefixed, so it cannot collide with
    /// servers in the agent's own configuration. `alike`'s own server is
    /// `alike`, which no other gets (ADR 0026).
    pub fn name(&self) -> String {
        if self.id.as_str() == alike_core::mcp::WORKERS_SERVER {
            return "alike".to_owned();
        }
        format!("alike-{}", self.id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentMcpTransport {
    /// The app's bridge to the server's socket: a program and its arguments.
    /// Never the server's own command.
    Stdio {
        command: PathBuf,
        args: Vec<String>,
    },
    StreamableHttp {
        url: String,
    },
}

impl AgentMcpTransport {
    pub fn kind(&self) -> McpTransportKind {
        match self {
            Self::Stdio { .. } => McpTransportKind::Stdio,
            Self::StreamableHttp { .. } => McpTransportKind::StreamableHttp,
        }
    }
}

/// What an adapter adds so its agent uses a session's MCP servers.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct McpConfiguration {
    pub env: Vec<(String, String)>,
    pub args: Vec<String>,
}

impl fmt::Debug for McpConfiguration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("McpConfiguration")
            .field("env", &names(&self.env))
            .field("args", &self.args)
            .finish()
    }
}

/// One agent's knowledge of how it is configured. Every implementation cites the
/// agent's documentation for what it sets; nothing is guessed.
pub trait AgentAdapter: Send + Sync {
    /// The agent definition's id.
    fn agent(&self) -> &'static str;
    /// The endpoint of `provider` the agent would use, or why it cannot.
    fn endpoint<'p>(
        &self,
        provider: &'p ModelProviderDefinition,
    ) -> Result<&'p ProviderEndpoint, String>;
    /// Whether `variable` decides the agent's provider, endpoint, credentials or
    /// model. These are what an app-configured session replaces.
    fn controls(&self, variable: &str) -> bool;
    /// The variables and arguments that make the agent use `model` from
    /// `provider` at `endpoint`, authenticating with `credential` if the provider
    /// needs one. `model` is a checked model id.
    fn configure(
        &self,
        provider: &ModelProviderDefinition,
        endpoint: &ProviderEndpoint,
        model: &str,
        credential: Option<&SecretValue>,
    ) -> Configuration;
    /// Whether the app can give the agent MCP servers for one session, and why
    /// not. Unsupported unless the adapter implements it.
    fn mcp(&self) -> Result<(), String> {
        Err(
            "the app does not know a documented way to give it MCP servers for one session"
                .to_owned(),
        )
    }
    /// The variables and arguments that give the agent `servers` for this session
    /// only. `env` is the launch's environment so far. Called only when
    /// [`mcp`](Self::mcp) says it is supported.
    fn configure_mcp(
        &self,
        servers: &[AgentMcpServer],
        env: &[(String, String)],
    ) -> McpConfiguration {
        let _ = (servers, env);
        McpConfiguration::default()
    }
    /// Whether the app can give the agent skill instructions for one session,
    /// and why not. Unsupported unless the adapter implements it.
    fn skills(&self) -> Result<(), String> {
        Err(
            "the app does not know a documented way to give it instructions for one session"
                .to_owned(),
        )
    }
    /// The variables and arguments that give the agent `text` (the session's
    /// skills) for this session only. Called only when [`skills`](Self::skills)
    /// says it is supported.
    fn configure_skills(&self, text: &str) -> McpConfiguration {
        let _ = text;
        McpConfiguration::default()
    }
    /// The arguments that start the agent's interactive mode with `task` as
    /// its first prompt, already checked by [`check_task`]; `None` when no
    /// documented way is known (ADR 0026).
    fn first_prompt(&self, task: &str) -> Option<Vec<String>> {
        let _ = task;
        None
    }
}

/// Most bytes of a worker's task (ADR 0026).
pub const MAX_TASK: usize = 16 * 1024;

/// Whether `task` may be an agent's first prompt, an argument of its own: at
/// most [`MAX_TASK`] bytes, no control characters but newlines and tabs, and
/// never read as one of its subcommands (`claude update`, `codex login`) or
/// options, so it holds a space and does not begin with `-`.
pub fn check_task(task: &str) -> Result<(), String> {
    if task.trim().is_empty() {
        return Err("the task is empty".to_owned());
    }
    if task.len() > MAX_TASK {
        return Err(format!("the task is longer than {MAX_TASK} bytes"));
    }
    if task
        .chars()
        .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err(
            "the task has control characters; only newlines and tabs may be in it".to_owned(),
        );
    }
    if task.starts_with('-') {
        return Err(
            "the task must not begin with '-', which the agent would read as an option".to_owned(),
        );
    }
    if !task.trim().contains(char::is_whitespace) {
        return Err("the task must be more than one word, so the agent never reads it as one of its commands".to_owned());
    }
    Ok(())
}

/// Whether the agent (by id) can be started with a first prompt, and why not.
pub fn first_prompt_support(agent: &str) -> Result<(), String> {
    adapter(agent)
        .and_then(|a| a.first_prompt("a task"))
        .map(|_| ())
        .ok_or_else(|| "alike knows no documented way to give it a first prompt".to_owned())
}

/// Starts the agent of `plan` on `task`: its first prompt, as an argument
/// before every other the app adds, so no option that takes several values
/// (`--mcp-config <configs...>`) can take it too.
pub fn attach_first_prompt(mut plan: LaunchPlan, task: &str) -> Result<LaunchPlan, ConfigureError> {
    let refused = |reason: String| ConfigureError::FirstPrompt {
        agent: plan.name.clone(),
        reason,
    };
    check_task(task).map_err(refused)?;
    let args = adapter(plan.agent.as_str())
        .and_then(|a| a.first_prompt(task))
        .ok_or_else(|| refused("alike knows no documented way to give it one".to_owned()))?;
    plan.extra_args.splice(0..0, args);
    Ok(plan)
}

static ADAPTERS: [&dyn AgentAdapter; 3] = [&ClaudeCode, &OpenCode, &Codex];

/// The adapter for the agent with this id. Agents without one run with their own
/// configuration only.
pub fn adapter(agent: &str) -> Option<&'static dyn AgentAdapter> {
    ADAPTERS.iter().copied().find(|a| a.agent() == agent)
}

/// Whether the agent can use `provider`, and why not.
pub fn support(agent: &str, provider: &ModelProviderDefinition) -> Result<(), String> {
    let adapter = adapter(agent).ok_or_else(|| {
        "the app cannot configure this agent's model yet; it uses its own configuration".to_owned()
    })?;
    adapter.endpoint(provider).map(|_| ())
}

/// The names of variables in `env` that the agent would read for its provider
/// configuration, sorted. For sessions that use the agent's own configuration.
pub fn shell_variables(agent: &str, env: &[(String, String)]) -> Vec<String> {
    let Some(adapter) = adapter(agent) else {
        return Vec::new();
    };
    let mut found: Vec<String> = env
        .iter()
        .filter(|(name, _)| adapter.controls(name))
        .map(|(name, _)| name.clone())
        .collect();
    found.sort();
    found.dedup();
    found
}

/// Whether the agent (by id, declaring `transports` in its definition) can be
/// given MCP servers by the app, and why not.
pub fn mcp_support(agent: &str, transports: &[McpTransportKind]) -> Result<(), String> {
    let adapter = adapter(agent).ok_or_else(|| {
        "the app has no adapter for this agent, so it gets no MCP servers from the app".to_owned()
    })?;
    if transports.is_empty() {
        return Err("its definition declares no MCP transports".to_owned());
    }
    adapter.mcp()
}

/// Gives the agent of `plan` these MCP servers, for this launch only, through its
/// adapter. The agent's own and project MCP configuration are left as they are.
/// Refused if the agent cannot use them; nothing is added then. `transports`
/// are the MCP transports the agent's definition declares.
pub fn attach_mcp(
    mut plan: LaunchPlan,
    transports: &[McpTransportKind],
    servers: &[AgentMcpServer],
) -> Result<LaunchPlan, ConfigureError> {
    if servers.is_empty() {
        return Ok(plan);
    }
    let unsupported = |reason: String| ConfigureError::McpUnsupported {
        agent: plan.name.clone(),
        reason,
    };
    mcp_support(plan.agent.as_str(), transports).map_err(unsupported)?;
    if let Some(server) = servers
        .iter()
        .find(|s| !transports.contains(&s.transport.kind()))
    {
        return Err(unsupported(format!(
            "{} needs a transport it does not support",
            server.id
        )));
    }
    let adapter = adapter(plan.agent.as_str()).expect("supported");
    let configuration = adapter.configure_mcp(servers, &plan.env);
    for (name, value) in configuration.env {
        plan.env.retain(|(n, _)| *n != name);
        plan.env.push((name, value));
    }
    plan.extra_args.extend(configuration.args);
    plan.mcp = servers.iter().map(|s| s.id.clone()).collect();
    Ok(plan)
}

/// Whether the agent (by id) can be given skills by the app, and why not.
pub fn skills_support(agent: &str) -> Result<(), String> {
    adapter(agent)
        .ok_or_else(|| {
            "the app has no adapter for this agent, so it gets no skills from the app".to_owned()
        })?
        .skills()
}

/// Gives the agent of `plan` these skills, for this launch only, through its
/// adapter, and records exactly which. Refused if the agent cannot take them.
pub fn attach_skills(
    mut plan: LaunchPlan,
    skills: &[AgentSkill],
) -> Result<LaunchPlan, ConfigureError> {
    if skills.is_empty() {
        return Ok(plan);
    }
    skills_support(plan.agent.as_str()).map_err(|reason| ConfigureError::SkillsUnsupported {
        agent: plan.name.clone(),
        reason,
    })?;
    let mut text = String::from(
        "The user attached these skills to this session in alike. Follow them \
         together with your other instructions.\n",
    );
    for skill in skills {
        text.push_str(&format!(
            "\n## Skill: {}\n\n{}\n",
            skill.name,
            skill.instructions.trim()
        ));
    }
    if text.len() > MAX_SKILLS_TEXT {
        return Err(ConfigureError::SkillsTooLong);
    }
    let adapter = adapter(plan.agent.as_str()).expect("supported");
    let configuration = adapter.configure_skills(&text);
    for (name, value) in configuration.env {
        plan.env.retain(|(n, _)| *n != name);
        plan.env.push((name, value));
    }
    plan.extra_args.extend(configuration.args);
    plan.skills = skills.iter().map(|s| s.reference.clone()).collect();
    Ok(plan)
}

/// Points `plan` at `model` from `provider`. `credential` is the provider's saved
/// key; it is required when the provider authenticates with one. The inherited
/// environment loses every variable the agent's adapter controls, and gains the
/// adapter's (the precedence rule above). The provider and endpoint become part of
/// what the user approves; the model does not.
pub fn configure(
    mut plan: LaunchPlan,
    provider: &ModelProviderDefinition,
    model: &str,
    credential: Option<&SecretValue>,
) -> Result<LaunchPlan, ConfigureError> {
    let (adapter, endpoint) = prepare(plan.agent.as_str(), &plan.name, provider, model)?;
    let (credential, state) = match &provider.auth {
        ProviderAuth::None => (None, CredentialState::NotNeeded),
        ProviderAuth::ApiKey { .. } => match credential {
            Some(credential) => (Some(credential), CredentialState::InKeychain),
            None => return Err(ConfigureError::MissingCredential(provider.name.clone())),
        },
    };
    let configuration = adapter.configure(provider, endpoint, model, credential);

    let overridden = shell_variables(adapter.agent(), &plan.env);
    plan.env.retain(|(name, _)| !adapter.controls(name));
    for (name, value) in configuration.env {
        plan.env.retain(|(n, _)| *n != name);
        plan.env.push((name, value));
    }
    plan.extra_args = configuration.args;
    plan.provider = Some(ProviderRoute {
        provider: provider.id.clone(),
        endpoint: configuration.endpoint.clone(),
    });
    plan.model = Some(ModelSelection {
        provider: provider.id.clone(),
        model: model.to_owned(),
    });
    plan.configuration =
        app_configuration(provider, model, configuration.endpoint, state, overridden);
    Ok(plan)
}

/// `plan` pointed at `model` from `provider` as far as approving and recording
/// a session need: the provider, its endpoint and the model. The key is not read
/// (only [`configure`], when the agent starts, reads it, so the user is asked for
/// it no more often than that); `saved` says whether there is one, and a provider
/// that needs one and has none is refused, as `configure` would. The environment
/// and arguments are left as they are: this plan is never run.
pub fn route(
    mut plan: LaunchPlan,
    provider: &ModelProviderDefinition,
    model: &str,
    saved: CredentialState,
) -> Result<LaunchPlan, ConfigureError> {
    let (adapter, endpoint) = prepare(plan.agent.as_str(), &plan.name, provider, model)?;
    let state = match &provider.auth {
        ProviderAuth::None => CredentialState::NotNeeded,
        ProviderAuth::ApiKey { .. } if saved == CredentialState::InKeychain => saved,
        ProviderAuth::ApiKey { .. } => {
            return Err(ConfigureError::MissingCredential(provider.name.clone()));
        }
    };
    let endpoint = adapter.configure(provider, endpoint, model, None).endpoint;
    let overridden = shell_variables(adapter.agent(), &plan.env);
    plan.provider = Some(ProviderRoute {
        provider: provider.id.clone(),
        endpoint: endpoint.clone(),
    });
    plan.model = Some(ModelSelection {
        provider: provider.id.clone(),
        model: model.to_owned(),
    });
    plan.configuration = app_configuration(provider, model, endpoint, state, overridden);
    Ok(plan)
}

/// What a session of `agent` using `model` from `provider` would be configured
/// with, without touching its credential: for showing a session that has not run
/// yet in this run of the app. `env` is the inherited environment.
pub fn describe(
    agent: &str,
    provider: &ModelProviderDefinition,
    model: &str,
    env: &[(String, String)],
    credential: CredentialState,
) -> Result<SessionConfiguration, ConfigureError> {
    let (adapter, endpoint) = prepare(agent, agent, provider, model)?;
    let endpoint = adapter.configure(provider, endpoint, model, None).endpoint;
    Ok(app_configuration(
        provider,
        model,
        endpoint,
        credential,
        shell_variables(agent, env),
    ))
}

fn prepare<'p>(
    agent: &str,
    agent_name: &str,
    provider: &'p ModelProviderDefinition,
    model: &str,
) -> Result<(&'static dyn AgentAdapter, &'p ProviderEndpoint), ConfigureError> {
    let adapter = adapter(agent).ok_or_else(|| ConfigureError::NoAdapter(agent_name.to_owned()))?;
    if !is_model_id(model) {
        return Err(ConfigureError::InvalidModel(model.to_owned()));
    }
    let endpoint = adapter
        .endpoint(provider)
        .map_err(|reason| ConfigureError::Unsupported {
            agent: agent_name.to_owned(),
            provider: provider.name.clone(),
            reason,
        })?;
    Ok((adapter, endpoint))
}

fn app_configuration(
    provider: &ModelProviderDefinition,
    model: &str,
    endpoint: String,
    credential: CredentialState,
    overridden_shell_variables: Vec<String>,
) -> SessionConfiguration {
    SessionConfiguration::App {
        provider: provider.id.clone(),
        provider_name: provider.name.clone(),
        model: model.to_owned(),
        endpoint,
        credential,
        overridden_shell_variables,
    }
}

/// The endpoint of `provider` that speaks one of `apis`, in the order given.
fn endpoint_for<'p>(
    provider: &'p ModelProviderDefinition,
    apis: &[alike_core::model::ProviderApi],
) -> Option<&'p ProviderEndpoint> {
    apis.iter()
        .find_map(|api| provider.endpoints.iter().find(|e| e.api == *api))
}

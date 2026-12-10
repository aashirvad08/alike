//! OpenCode, configured only through its documented mechanisms
//! (opencode.ai/docs/config, /providers): the provider's API key in the
//! environment variable OpenCode reads for it, and the model and provider options
//! in `OPENCODE_CONFIG_CONTENT`, the inline configuration that takes precedence
//! over the global and the project's `opencode.json`. OpenCode's own files are
//! never written.
//!
//! The inline configuration also pins the provider's endpoint (`baseURL`, in the
//! form the AI SDK packages OpenCode uses expect), so a project's `opencode.json`
//! cannot send the key the app supplies to another host. Ollama has no built-in
//! OpenCode provider; it is declared inline as OpenCode's documentation shows
//! (`@ai-sdk/openai-compatible`, which OpenCode fetches itself on first use).
//!
//! MCP servers (opencode.ai/docs/mcp-servers): an `mcp` key in the same inline
//! configuration, `{name: {"type": "local", "command": [program, args…],
//! "enabled": true} | {"type": "remote", "url", "enabled": true}}`, merged into
//! the configuration the session already has (the app's, or the shell's
//! `OPENCODE_CONFIG_CONTENT`), for this session only.
//!
//! Skills are not supported: OpenCode reads extra instructions only from files
//! named in its configuration, and the app writes no files for it.
//!
//! Not verified against a running OpenCode yet (docs/models.md).

use alike_core::model::{ModelProviderDefinition, ProviderApi, ProviderEndpoint};
use alike_secrets::SecretValue;
use serde_json::json;

use super::{
    AgentAdapter, AgentMcpServer, AgentMcpTransport, Configuration, McpConfiguration, endpoint_for,
};

pub struct OpenCode;

/// OpenCode's provider id, the variable it reads the key from, and the APIs of
/// ours its provider package speaks, per provider of ours.
struct Route {
    id: &'static str,
    key: Option<&'static str>,
    apis: &'static [ProviderApi],
}

fn route(provider: &str) -> Option<Route> {
    let route = |id, key, apis| Some(Route { id, key, apis });
    match provider {
        "anthropic" => route(
            "anthropic",
            Some("ANTHROPIC_API_KEY"),
            &[ProviderApi::AnthropicMessages],
        ),
        "openai" => route(
            "openai",
            Some("OPENAI_API_KEY"),
            &[ProviderApi::OpenAiResponses],
        ),
        "google" => route(
            "google",
            Some("GOOGLE_GENERATIVE_AI_API_KEY"),
            &[ProviderApi::Gemini],
        ),
        "openrouter" => route(
            "openrouter",
            Some("OPENROUTER_API_KEY"),
            &[ProviderApi::OpenAiChatCompletions],
        ),
        "ollama" => route("ollama", None, &[ProviderApi::OpenAiChatCompletions]),
        _ => None,
    }
}

const CONTROLLED: &[&str] = &[
    "OPENCODE_CONFIG_CONTENT",
    "ANTHROPIC_API_KEY",
    "OPENAI_API_KEY",
    "GOOGLE_GENERATIVE_AI_API_KEY",
    "OPENROUTER_API_KEY",
];

/// The `baseURL` OpenCode's provider package takes for `endpoint`: the Anthropic
/// package expects the versioned prefix (`…/v1`); the others take the endpoint as
/// it is.
fn base_url(endpoint: &ProviderEndpoint) -> String {
    let base = endpoint.base_url.trim_end_matches('/');
    match endpoint.api {
        ProviderApi::AnthropicMessages => format!("{base}/v1"),
        _ => base.to_owned(),
    }
}

impl AgentAdapter for OpenCode {
    fn agent(&self) -> &'static str {
        "opencode"
    }

    fn endpoint<'p>(
        &self,
        provider: &'p ModelProviderDefinition,
    ) -> Result<&'p ProviderEndpoint, String> {
        let route = route(provider.id.as_str()).ok_or_else(|| {
            "the app does not know how to configure OpenCode for this provider".to_owned()
        })?;
        endpoint_for(provider, route.apis).ok_or_else(|| {
            "this provider does not serve an API OpenCode's provider for it uses".to_owned()
        })
    }

    fn controls(&self, variable: &str) -> bool {
        CONTROLLED.contains(&variable)
    }

    fn configure(
        &self,
        provider: &ModelProviderDefinition,
        endpoint: &ProviderEndpoint,
        model: &str,
        credential: Option<&SecretValue>,
    ) -> Configuration {
        // `endpoint` was chosen by `endpoint`, so the route exists.
        let route = route(provider.id.as_str()).expect("a supported provider");
        let base = base_url(endpoint);
        let mut options = json!({ "options": { "baseURL": base } });
        if route.key.is_none() {
            options["npm"] = json!("@ai-sdk/openai-compatible");
            options["name"] = json!(provider.name);
            options["models"] = json!({ model: { "name": model } });
        }
        let config = json!({
            "$schema": "https://opencode.ai/config.json",
            "model": format!("{}/{model}", route.id),
            "provider": { route.id: options },
        });
        let mut env = vec![("OPENCODE_CONFIG_CONTENT".to_owned(), config.to_string())];
        if let (Some(variable), Some(credential)) = (route.key, credential) {
            env.push((variable.to_owned(), credential.expose().to_owned()));
        }
        Configuration {
            env,
            args: Vec::new(),
            endpoint: base,
        }
    }

    fn mcp(&self) -> Result<(), String> {
        Ok(())
    }

    fn skills(&self) -> Result<(), String> {
        Err(
            "OpenCode reads extra instructions only from files, and the app writes no files for it"
                .to_owned(),
        )
    }

    fn configure_mcp(
        &self,
        servers: &[AgentMcpServer],
        env: &[(String, String)],
    ) -> McpConfiguration {
        let current = env
            .iter()
            .find(|(n, _)| n == "OPENCODE_CONFIG_CONTENT")
            .and_then(|(_, v)| serde_json::from_str::<serde_json::Value>(v).ok())
            .filter(serde_json::Value::is_object);
        let mut config =
            current.unwrap_or_else(|| json!({ "$schema": "https://opencode.ai/config.json" }));
        if !config["mcp"].is_object() {
            config["mcp"] = json!({});
        }
        for server in servers {
            config["mcp"][server.name()] = match &server.transport {
                AgentMcpTransport::Stdio { command, args } => {
                    let mut argv = vec![command.display().to_string()];
                    argv.extend(args.iter().cloned());
                    json!({ "type": "local", "command": argv, "enabled": true })
                }
                AgentMcpTransport::StreamableHttp { url } => {
                    json!({ "type": "remote", "url": url, "enabled": true })
                }
            };
        }
        McpConfiguration {
            env: vec![("OPENCODE_CONFIG_CONTENT".to_owned(), config.to_string())],
            args: Vec::new(),
        }
    }
}

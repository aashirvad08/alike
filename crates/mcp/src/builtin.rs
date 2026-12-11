//! `alike`'s own MCP server (ADR 0026): answered in this process, on a socket
//! of the session's run, so no program is started for it. The tools are the
//! host's (`Tools`); this is only MCP's JSON-RPC over stdio, one message per
//! line: `initialize`, `ping`, `tools/list` and `tools/call`. Notifications are
//! read and ignored, and any other method is answered "method not found".

use std::io::{BufRead, BufReader, Read, Write};

use serde_json::{Value, json};

/// The protocol versions answered as asked; any other is answered with the
/// first, the latest.
pub const PROTOCOL_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// A longer line closes the connection.
pub const MAX_LINE: usize = 1024 * 1024;

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

/// A tool, as `tools/list` describes it.
#[derive(Debug, Clone)]
pub struct Tool {
    pub name: &'static str,
    pub description: &'static str,
    /// A JSON Schema of its arguments.
    pub input_schema: Value,
}

/// What the server offers, and how its tools are answered.
pub trait Tools: Send + Sync {
    /// Said to the agent when it connects: what the tools are for.
    fn instructions(&self) -> String;
    fn list(&self) -> Vec<Tool>;
    /// Calls tool `name`, one of [`list`](Self::list)'s. `Ok` is its answer;
    /// `Err` says why it could not do it, to the agent.
    fn call(&self, name: &str, arguments: &Value) -> Result<String, String>;
}

/// Answers the agent on `reader` and `writer` until it hangs up, or sends a
/// line longer than [`MAX_LINE`].
pub fn serve(
    reader: impl Read,
    mut writer: impl Write,
    name: &str,
    version: &str,
    tools: &dyn Tools,
) {
    let mut reader = BufReader::new(reader);
    let mut line = Vec::new();
    loop {
        line.clear();
        match (&mut reader)
            .take(MAX_LINE as u64 + 1)
            .read_until(b'\n', &mut line)
        {
            Ok(0) | Err(_) => return,
            Ok(_) if line.len() > MAX_LINE => return,
            Ok(_) => {}
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let Some(answer) = answer(&line, name, version, tools) else {
            continue;
        };
        let mut bytes = serde_json::to_vec(&answer).expect("serializable");
        bytes.push(b'\n');
        if writer
            .write_all(&bytes)
            .and_then(|()| writer.flush())
            .is_err()
        {
            return;
        }
    }
}

/// The answer to one line, or `None` for a notification or a response.
fn answer(line: &[u8], name: &str, version: &str, tools: &dyn Tools) -> Option<Value> {
    let message: Value = match serde_json::from_slice(line) {
        Ok(message) => message,
        Err(_) => return Some(error(&Value::Null, PARSE_ERROR, "not JSON")),
    };
    let Some(object) = message.as_object() else {
        return Some(error(&Value::Null, INVALID_REQUEST, "not a request"));
    };
    let method = object.get("method").and_then(Value::as_str)?;
    // A request has an id; without one it is a notification, and gets nothing.
    let id = object.get("id").filter(|id| !id.is_null())?;
    let params = object.get("params").cloned().unwrap_or(Value::Null);
    Some(match method {
        "initialize" => {
            let asked = params.get("protocolVersion").and_then(Value::as_str);
            let protocol = asked
                .filter(|v| PROTOCOL_VERSIONS.contains(v))
                .unwrap_or(PROTOCOL_VERSIONS[0]);
            result(
                id,
                json!({
                    "protocolVersion": protocol,
                    "capabilities": { "tools": { "listChanged": false } },
                    "serverInfo": { "name": name, "version": version },
                    "instructions": tools.instructions(),
                }),
            )
        }
        "ping" => result(id, json!({})),
        "tools/list" => {
            let list: Vec<Value> = tools
                .list()
                .into_iter()
                .map(|tool| {
                    json!({
                        "name": tool.name,
                        "description": tool.description,
                        "inputSchema": tool.input_schema,
                    })
                })
                .collect();
            result(id, json!({ "tools": list }))
        }
        "tools/call" => {
            let Some(tool) = params.get("name").and_then(Value::as_str) else {
                return Some(error(id, INVALID_PARAMS, "no tool named"));
            };
            if !tools.list().iter().any(|t| t.name == tool) {
                return Some(error(id, INVALID_PARAMS, &format!("unknown tool: {tool}")));
            }
            let arguments = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let (text, failed) = match tools.call(tool, &arguments) {
                Ok(text) => (text, false),
                Err(text) => (text, true),
            };
            result(
                id,
                json!({
                    "content": [{ "type": "text", "text": text }],
                    "isError": failed,
                }),
            )
        }
        _ => error(id, METHOD_NOT_FOUND, &format!("method not found: {method}")),
    })
}

fn result(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn error(id: &Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Echo;

    impl Tools for Echo {
        fn instructions(&self) -> String {
            "Echoes.".to_owned()
        }
        fn list(&self) -> Vec<Tool> {
            vec![Tool {
                name: "echo",
                description: "Says it back.",
                input_schema: json!({ "type": "object" }),
            }]
        }
        fn call(&self, _name: &str, arguments: &Value) -> Result<String, String> {
            match arguments.get("text").and_then(Value::as_str) {
                Some(text) => Ok(text.to_owned()),
                None => Err("no text".to_owned()),
            }
        }
    }

    /// The answers to `lines`, one per line written.
    fn talk(lines: &[&str]) -> Vec<Value> {
        let input = lines.iter().map(|l| format!("{l}\n")).collect::<String>();
        let mut output = Vec::new();
        serve(input.as_bytes(), &mut output, "alike", "1.2.3", &Echo);
        String::from_utf8(output)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    #[test]
    fn it_introduces_itself_and_lists_its_tools() {
        let answers = talk(&[
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#,
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            r#"{"jsonrpc":"2.0","id":"three","method":"ping"}"#,
        ]);
        assert_eq!(answers.len(), 3, "the notification gets no answer");
        let hello = &answers[0]["result"];
        assert_eq!(answers[0]["id"], 1);
        assert_eq!(hello["protocolVersion"], "2025-06-18");
        assert_eq!(
            hello["serverInfo"],
            json!({ "name": "alike", "version": "1.2.3" })
        );
        assert_eq!(hello["instructions"], "Echoes.");
        assert_eq!(hello["capabilities"]["tools"]["listChanged"], false);
        assert_eq!(answers[1]["result"]["tools"][0]["name"], "echo");
        assert_eq!(
            answers[1]["result"]["tools"][0]["inputSchema"]["type"],
            "object"
        );
        assert_eq!(
            answers[2],
            json!({ "jsonrpc": "2.0", "id": "three", "result": {} })
        );
    }

    #[test]
    fn an_unknown_version_is_answered_with_the_latest() {
        let answers = talk(&[
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"1999-01-01"}}"#,
        ]);
        assert_eq!(
            answers[0]["result"]["protocolVersion"],
            PROTOCOL_VERSIONS[0]
        );
    }

    #[test]
    fn tools_answer_or_say_why_not() {
        let answers = talk(&[
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"echo","arguments":{"text":"hi"}}}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"echo","arguments":{}}}"#,
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"rm"}}"#,
        ]);
        assert_eq!(
            answers[0]["result"],
            json!({ "content": [{ "type": "text", "text": "hi" }], "isError": false })
        );
        assert_eq!(answers[1]["result"]["isError"], true);
        assert_eq!(answers[1]["result"]["content"][0]["text"], "no text");
        assert_eq!(answers[2]["error"]["code"], INVALID_PARAMS);
    }

    #[test]
    fn what_it_does_not_know_is_refused() {
        let answers = talk(&[
            "not json",
            "[1, 2]",
            r#"{"jsonrpc":"2.0","id":1,"method":"resources/list"}"#,
            r#"{"jsonrpc":"2.0","id":2,"result":{}}"#,
        ]);
        assert_eq!(answers.len(), 3, "a response gets no answer");
        assert_eq!(answers[0]["error"]["code"], PARSE_ERROR);
        assert_eq!(answers[1]["error"]["code"], INVALID_REQUEST);
        assert_eq!(answers[2]["error"]["code"], METHOD_NOT_FOUND);
        assert_eq!(answers[2]["id"], 1);
    }

    #[test]
    fn a_line_too_long_ends_the_connection() {
        let long = "x".repeat(MAX_LINE + 10);
        let answers = talk(&[&long, r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#]);
        assert!(answers.is_empty());
    }
}

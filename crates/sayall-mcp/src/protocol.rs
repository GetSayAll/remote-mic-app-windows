//! 下线后的最小 MCP stdio 协议面（对齐 Mac `SayAllMCPRetiredServer`）。
//!
//! 刻意不访问文件系统或环境变量：保留已发布的工具名与 Windows Schema，但
//! `initialize` 返回下线说明、`tools/list` 标记已下线、每次 `tools/call` 都只
//! 返回删除配置提示，不返回任何历史数据。

use serde_json::{json, Value};
use std::io::{BufRead, Write};

pub const RETIRED_MESSAGE: &str =
    "此 MCP 已经下线，请删除 sayall_history 配置。\nThis MCP is retired. Remove the sayall_history configuration from your AI client.";
pub const TOOL_RETIRED_MESSAGE: &str =
    "此 MCP 已经下线，请删除 sayall_history 配置。删除后请重新打开当前客户端。\nThis MCP is retired. Remove the sayall_history configuration, then reopen this client.";

const LATEST_PROTOCOL_VERSION: &str = "2025-11-25";
const SUPPORTED_PROTOCOL_VERSIONS: [&str; 5] = [
    "2025-11-25",
    "2025-06-18",
    "2025-03-26",
    "2024-11-05",
    "2024-10-07",
];

const TOOL_LIST_APPLICATIONS: &str = "list_transcript_apps";
const TOOL_QUERY_TRANSCRIPTS: &str = "query_transcripts";

pub fn run_stdio() -> std::io::Result<()> {
    eprintln!("sayall_history is retired; no local history access is available.");
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut stdout = std::io::BufWriter::new(stdout.lock());
    let mut protocol_version = LATEST_PROTOCOL_VERSION.to_owned();
    for line in stdin.lock().lines() {
        let line = line?;
        let line = line.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        if let Some(response) = response_for_line(line, &mut protocol_version) {
            let text = serde_json::to_string(&response).unwrap_or_else(|_| "{}".to_owned());
            stdout.write_all(text.as_bytes())?;
            stdout.write_all(b"\n")?;
            stdout.flush()?;
        }
    }
    Ok(())
}

fn response_for_line(line: &str, protocol_version: &mut String) -> Option<Value> {
    let request: Value = match serde_json::from_str(line) {
        Ok(value) => value,
        Err(_) => return Some(parse_error()),
    };
    let object = match request.as_object() {
        Some(object) => object,
        None => return Some(parse_error()),
    };
    let identifier = object.get("id")?;
    let jsonrpc_ok = object.get("jsonrpc").and_then(Value::as_str) == Some("2.0");
    let method = match object.get("method").and_then(Value::as_str) {
        Some(method) if jsonrpc_ok => method,
        _ => return Some(error_response(identifier, -32600, "Invalid Request")),
    };
    let parameters = object
        .get("params")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    match method {
        "initialize" => {
            if let Some(requested) = parameters.get("protocolVersion").and_then(Value::as_str) {
                if SUPPORTED_PROTOCOL_VERSIONS.contains(&requested) {
                    *protocol_version = requested.to_owned();
                }
            }
            Some(respond(
                identifier,
                json!({
                    "protocolVersion": protocol_version,
                    "capabilities": {"tools": {"listChanged": false}},
                    "serverInfo": {"name": "sayall-remote-mic-history", "version": env!("CARGO_PKG_VERSION")},
                    "instructions": RETIRED_MESSAGE
                }),
            ))
        }
        "ping" => Some(respond(identifier, json!({}))),
        "tools/list" => Some(respond(identifier, json!({"tools": tools()}))),
        "tools/call" => Some(respond(
            identifier,
            json!({
                "isError": true,
                "content": [{"type": "text", "text": TOOL_RETIRED_MESSAGE}]
            }),
        )),
        _ => Some(error_response(identifier, -32601, "Method not found")),
    }
}

fn respond(identifier: &Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": identifier, "result": result})
}

fn error_response(identifier: &Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": identifier, "error": {"code": code, "message": message}})
}

fn parse_error() -> Value {
    error_response(&Value::Null, -32700, "Parse error")
}

/// 已发布工具名与 Windows Schema 保持不变，只把标题与描述标成已下线。
/// 两处与 Mac 的差异仍是平台事实：exe 主名 `applicationKey`、`utcOffsetMinutes`。
fn tools() -> Value {
    json!([
        {
            "name": TOOL_LIST_APPLICATIONS,
            "title": "List 无线麦 transcript applications (retired)",
            "description": "此工具已下线，调用会返回删除提示。This tool is retired and returns removal instructions.",
            "inputSchema": {"type": "object", "additionalProperties": false},
            "outputSchema": {
                "type": "object",
                "additionalProperties": false,
                "required": ["applications", "skippedFileCount"],
                "properties": {
                    "applications": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "additionalProperties": false,
                            "required": ["applicationName", "applicationKey", "recordCount", "earliestEndedAt", "latestEndedAt"],
                            "properties": {
                                "applicationName": {"type": "string"},
                                "applicationKey": {"type": "string"},
                                "recordCount": {"type": "integer", "minimum": 0},
                                "earliestEndedAt": {"type": "string", "format": "date-time"},
                                "latestEndedAt": {"type": "string", "format": "date-time"}
                            }
                        }
                    },
                    "skippedFileCount": {"type": "integer", "minimum": 0}
                }
            },
            "annotations": read_only_annotations()
        },
        {
            "name": TOOL_QUERY_TRANSCRIPTS,
            "title": "Query 无线麦 transcripts (retired)",
            "description": "此工具已下线，调用会返回删除提示。This tool is retired and returns removal instructions.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "startedAtOrAfter": {"type": "string", "format": "date-time"},
                    "endedAtBefore": {"type": "string", "format": "date-time"},
                    "applicationKeys": {
                        "type": "array",
                        "maxItems": 100,
                        "items": {"type": "string", "minLength": 1, "maxLength": 500}
                    },
                    "order": {"type": "string", "enum": ["ascending", "descending"]},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 500},
                    "cursor": {"type": "string", "maxLength": 2048}
                }
            },
            "outputSchema": {
                "type": "object",
                "additionalProperties": false,
                "required": ["records", "nextCursor", "hasMore", "skippedFileCount"],
                "properties": {
                    "records": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "additionalProperties": false,
                            "required": [
                                "id", "startedAt", "endedAt", "localDateKey", "utcOffsetMinutes",
                                "applicationName", "applicationKey", "source", "text"
                            ],
                            "properties": {
                                "id": {"type": "string"},
                                "startedAt": {"type": "string", "format": "date-time"},
                                "endedAt": {"type": "string", "format": "date-time"},
                                "localDateKey": {"type": "string", "pattern": "^\\d{4}-\\d{2}-\\d{2}$"},
                                "utcOffsetMinutes": {"type": "integer"},
                                "applicationName": {"type": "string"},
                                "applicationKey": {"type": "string"},
                                "source": {"type": "string"},
                                "text": {"type": "string"}
                            }
                        }
                    },
                    "nextCursor": {"type": ["string", "null"]},
                    "hasMore": {"type": "boolean"},
                    "skippedFileCount": {"type": "integer", "minimum": 0}
                }
            },
            "annotations": read_only_annotations()
        }
    ])
}

fn read_only_annotations() -> Value {
    json!({
        "readOnlyHint": true,
        "destructiveHint": false,
        "idempotentHint": true,
        "openWorldHint": false
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Map;

    fn request(method: &str, params: Value, id: Option<i64>) -> String {
        let mut object = Map::new();
        object.insert("jsonrpc".to_owned(), json!("2.0"));
        object.insert("method".to_owned(), json!(method));
        object.insert("params".to_owned(), params);
        if let Some(id) = id {
            object.insert("id".to_owned(), json!(id));
        }
        serde_json::to_string(&Value::Object(object)).unwrap()
    }

    fn response(line: &str) -> Value {
        let mut version = LATEST_PROTOCOL_VERSION.to_owned();
        response_for_line(line, &mut version).expect("response")
    }

    #[test]
    fn initialize_returns_retired_instructions() {
        let line = request(
            "initialize",
            json!({"protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": {"name": "test"}}),
            Some(1),
        );
        let response = response(&line);
        let result = &response["result"];
        assert_eq!(result["protocolVersion"], json!("2024-11-05"));
        let instructions = result["instructions"].as_str().expect("instructions");
        assert!(instructions.contains("已经下线"));
        assert!(instructions.contains("sayall_history"));
        assert_eq!(
            result["serverInfo"]["name"],
            json!("sayall-remote-mic-history")
        );
        assert!(result["capabilities"]["tools"].is_object());
    }

    #[test]
    fn tools_list_keeps_published_names_but_marks_them_retired() {
        let response = response(&request("tools/list", json!({}), Some(2)));
        let tools = response["result"]["tools"].as_array().expect("tools");
        let names: Vec<&str> = tools
            .iter()
            .filter_map(|tool| tool["name"].as_str())
            .collect();
        assert_eq!(names.len(), 2);
        assert!(names.contains(&"list_transcript_apps"));
        assert!(names.contains(&"query_transcripts"));
        for tool in tools {
            let description = tool["description"].as_str().expect("description");
            assert!(description.contains("已经下线") || description.contains("retired"));
        }
    }

    #[test]
    fn tool_calls_return_removal_instructions() {
        for name in ["list_transcript_apps", "query_transcripts", "unknown_tool"] {
            let line = request(
                "tools/call",
                json!({"name": name, "arguments": {}}),
                Some(3),
            );
            let response = response(&line);
            let result = &response["result"];
            assert_eq!(result["isError"], json!(true));
            assert!(result.get("structuredContent").is_none());
            let text = result["content"][0]["text"].as_str().expect("text");
            assert!(text.contains("已经下线"));
            assert!(text.contains("sayall_history"));
        }
    }

    #[test]
    fn notifications_are_ignored() {
        let line = request("notifications/initialized", json!({}), None);
        let mut version = LATEST_PROTOCOL_VERSION.to_owned();
        assert!(response_for_line(&line, &mut version).is_none());
        let mut version = LATEST_PROTOCOL_VERSION.to_owned();
        assert!(response_for_line(r#"{"jsonrpc":"2.0"}"#, &mut version).is_none());
    }

    #[test]
    fn ping_returns_an_empty_result() {
        let response = response(&request("ping", json!({}), Some(4)));
        assert_eq!(response["result"], json!({}));
    }

    #[test]
    fn unknown_methods_return_method_not_found() {
        let response = response(&request("resources/list", json!({}), Some(5)));
        assert_eq!(response["error"]["code"], json!(-32601));
    }

    #[test]
    fn malformed_lines_return_parse_error() {
        let response = response("{");
        assert_eq!(response["error"]["code"], json!(-32700));
        assert!(response["id"].is_null());
    }

    #[test]
    fn invalid_requests_return_invalid_request() {
        let response = response(r#"{"id":1}"#);
        assert_eq!(response["error"]["code"], json!(-32600));
        assert_eq!(response["id"], json!(1));
    }

    #[test]
    fn retired_helper_source_has_no_file_or_environment_access() {
        let main_source = include_str!("main.rs");
        let protocol_source = include_str!("protocol.rs");
        // 只看实现部分：测试模块里写有被禁止的字符串字面量本身。
        let production = protocol_source
            .split("#[cfg(test)]")
            .next()
            .unwrap_or_default();
        assert!(main_source.contains("arguments != [\"serve\"]"));
        assert!(!main_source.contains("SAYALL_MCP_"));
        assert!(!main_source.contains("std::fs"));
        for forbidden in [
            "std::env::var",
            "std::env::vars",
            "std::env::home_dir",
            "std::env::current_dir",
            "std::env::current_exe",
            "std::env::temp_dir",
            "include!",
            "include_str!",
            "include_bytes!",
        ] {
            assert!(
                !main_source.contains(forbidden),
                "main.rs must not contain {forbidden}"
            );
        }
        assert!(!production.contains("std::fs"));
        assert!(!production.contains("std::env"));
        assert!(!production.contains("include!"));
        assert!(!production.contains("include_str!"));
        assert!(!production.contains("include_bytes!"));
        assert!(!production.contains("SAYALL_MCP_"));
        assert!(!production.contains("access.json"));
        assert!(!production.contains("read_archive"));
        assert!(!production.contains("Transcripts"));
        assert!(production.contains("此 MCP 已经下线，请删除 sayall_history 配置。"));
    }
}

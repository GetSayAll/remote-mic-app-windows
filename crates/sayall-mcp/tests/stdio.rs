//! 真实进程的 stdio 契约测试：起一个真的 `sayall-mcp.exe`，按行发 JSON-RPC。
//!
//! 下线后它只剩墓碑职责：保留已发布工具名与 Windows Schema，只返回删除配置
//! 提示；即使把旧数据目录/授权文件摆在环境变量指向的位置，也不读取、不返回。

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let root = scratch_dir();
        // 刻意在旧数据根下放授权文件与回眸记录：墓碑必须完全不读取它们。
        let transcripts = root.join("transcripts/v1/chrome");
        std::fs::create_dir_all(&transcripts).expect("transcripts dir");
        std::fs::write(
            transcripts.join("2026-11-05.json"),
            r#"{"formatVersion":1,"applicationKey":"chrome","applicationName":"Chrome","localDateKey":"2026-11-05","records":[{"schemaVersion":1,"id":"r1","sessionId":"s1","startedAtMs":1,"endedAtMs":2,"localDateKey":"2026-11-05","utcOffsetMinutes":480,"applicationKey":"chrome","applicationName":"Chrome","source":"bluetooth_remote","originalTranscript":"SECRET-LEGACY-TRANSCRIPT","captureMethodVersion":1}]}"#,
        )
        .expect("write transcript");
        std::fs::create_dir_all(root.join("mcp/v1")).expect("mcp dir");
        std::fs::write(
            root.join("mcp/v1/access.json"),
            r#"{"schemaVersion":1,"enabled":true,"authorizations":[{"clientId":"c1","displayName":"Test","scope":"transcripts.read.all","tokenHash":"00","createdAtMs":1}]}"#,
        )
        .expect("write access state");
        Self { root }
    }

    fn spawn(&self) -> Session {
        let mut child = Command::new(env!("CARGO_BIN_EXE_sayall-mcp"))
            .arg("serve")
            .env("SAYALL_MCP_DATA_ROOT", self.root.join("mcp"))
            .env(
                "SAYALL_MCP_TRANSCRIPT_ROOT",
                self.root.join("transcripts/v1"),
            )
            .env("SAYALL_MCP_CLIENT_ID", "c1")
            .env("SAYALL_MCP_ACCESS_TOKEN", "legacy-token")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn sayall-mcp");
        let stdin = child.stdin.take().expect("stdin");
        let stdout = BufReader::new(child.stdout.take().expect("stdout"));
        Session {
            child,
            stdin,
            stdout,
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.root).ok();
    }
}

struct Session {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Session {
    fn send_raw(&mut self, text: &str) {
        self.stdin.write_all(text.as_bytes()).expect("write");
        self.stdin.flush().expect("flush");
    }

    fn request(&mut self, payload: Value) -> Value {
        let mut text = serde_json::to_string(&payload).expect("serialize");
        text.push('\n');
        self.send_raw(&text);
        self.read_response()
    }

    fn read_response(&mut self) -> Value {
        let mut line = String::new();
        self.stdout.read_line(&mut line).expect("read line");
        assert!(
            !line.trim().is_empty(),
            "服务器没有返回响应（客户端会一直等）"
        );
        serde_json::from_str(&line).expect("parse response")
    }

    fn initialize(&mut self) -> Value {
        self.request(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test"}}
        }))
    }

    fn call(&mut self, id: i64, name: &str, arguments: Value) -> Value {
        self.request(json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": {"name": name, "arguments": arguments}
        }))
    }

    fn finish(mut self) -> (Option<i32>, String) {
        drop(self.stdin);
        let mut stderr = String::new();
        if let Some(mut pipe) = self.child.stderr.take() {
            use std::io::Read;
            let _ = pipe.read_to_string(&mut stderr);
        }
        let code = self.child.wait().ok().and_then(|status| status.code());
        (code, stderr)
    }
}

fn scratch_dir() -> PathBuf {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or_default();
    std::env::temp_dir().join(format!("sayall-mcp-stdio-{}-{nanos}", std::process::id()))
}

fn assert_no_legacy_data(value: &Value) {
    let text = serde_json::to_string(value).unwrap_or_default();
    assert!(
        !text.contains("SECRET-LEGACY-TRANSCRIPT"),
        "墓碑返回了旧回眸正文：{text}"
    );
    assert!(!text.contains("legacy-token"), "墓碑回显了旧令牌：{text}");
}

#[test]
fn retired_helper_returns_removal_instructions_and_never_history() {
    let fixture = Fixture::new();
    let mut session = fixture.spawn();

    let initialized = session.initialize();
    assert_no_legacy_data(&initialized);
    let result = &initialized["result"];
    assert_eq!(result["protocolVersion"], json!("2025-06-18"));
    let instructions = result["instructions"].as_str().expect("instructions");
    assert!(instructions.contains("已经下线"));
    assert!(instructions.contains("sayall_history"));
    assert_eq!(
        result["serverInfo"]["name"],
        json!("sayall-remote-mic-history")
    );
    assert!(result["capabilities"]["tools"].is_object());

    let listed = session.request(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}));
    let tools = listed["result"]["tools"].as_array().expect("tools");
    let names: Vec<&str> = tools
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    assert!(names.contains(&"list_transcript_apps"));
    assert!(names.contains(&"query_transcripts"));
    for tool in tools {
        let description = tool["description"].as_str().unwrap_or_default();
        assert!(description.contains("已经下线") || description.contains("retired"));
    }

    for (index, name) in ["list_transcript_apps", "query_transcripts", "unknown_tool"]
        .iter()
        .enumerate()
    {
        let called = session.call(index as i64 + 10, name, json!({}));
        assert_no_legacy_data(&called);
        let result = &called["result"];
        assert_eq!(result["isError"], json!(true));
        assert!(result.get("structuredContent").is_none());
        let text = result["content"][0]["text"].as_str().expect("text");
        assert!(text.contains("已经下线"));
        assert!(text.contains("sayall_history"));
    }

    let ping = session.request(json!({"jsonrpc": "2.0", "id": 20, "method": "ping"}));
    assert_eq!(ping["result"], json!({}));

    let unknown = session.request(json!({"jsonrpc": "2.0", "id": 21, "method": "resources/list"}));
    assert_eq!(unknown["error"]["code"], json!(-32601));

    let (code, stderr) = session.finish();
    assert_eq!(code, Some(0));
    assert!(stderr.contains("retired"), "stderr: {stderr}");
    assert!(!stderr.contains("SECRET-LEGACY-TRANSCRIPT"));
}

#[test]
fn retired_helper_handles_malformed_lines_and_ignores_notifications() {
    let fixture = Fixture::new();
    let mut session = fixture.spawn();

    session.send_raw("{\n");
    let parse_error = session.read_response();
    assert_eq!(parse_error["error"]["code"], json!(-32700));
    assert!(parse_error["id"].is_null());

    session.send_raw("{\"id\":1}\n");
    let invalid = session.read_response();
    assert_eq!(invalid["error"]["code"], json!(-32600));
    assert_eq!(invalid["id"], json!(1));

    // 通知（无 id）不产生响应：下一条读到的必须是随后 ping 的响应。
    session.send_raw("{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\r\n");
    session.send_raw("{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}\r\n");
    let ping = session.read_response();
    assert_eq!(ping["id"], json!(2));
    assert_eq!(ping["result"], json!({}));

    let (code, _stderr) = session.finish();
    assert_eq!(code, Some(0));
}

#[test]
fn usage_error_exits_with_code_two() {
    let status = Command::new(env!("CARGO_BIN_EXE_sayall-mcp"))
        .arg("--help")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .status()
        .expect("spawn usage");
    assert_eq!(status.code(), Some(2));
}

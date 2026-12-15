//! `sayall-mcp`：本地 Agent 访问已经下线，这里只保留最小 MCP stdio 墓碑。
//!
//! 旧客户端配置仍可能拉起 `sayall-mcp.exe serve`；它只处理 JSON-RPC 并返回
//! 「此 MCP 已经下线，请删除 sayall_history 配置」的提示。它不读取回眸历史、
//! 授权状态、客户端配置或任何用户文件，也不读取任何环境变量。

mod protocol;

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if arguments != ["serve"] {
        eprintln!("Usage:\n  sayall-mcp serve\n");
        std::process::exit(2);
    }
    if let Err(error) = protocol::run_stdio() {
        eprintln!("sayall-mcp: {error}");
        std::process::exit(1);
    }
}

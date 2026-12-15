# 回眸本地 Agent 访问与 MCP 下线迁移

## 升级行为

2026-12-15 起回眸页不再提供本地 Agent 访问功能：移除「允许访问」开关、AI 工具连接入口、授权列表、手动配置生成与凭据复制，也不再改写 Codex、Claude Code、Cursor、OpenCode 的客户端配置。回眸只通过「允许保存历史的 App」列表授权本机记录与显示，未添加的 App 不读取、不保存、不显示。

安装目录中的 `sayall-mcp.exe` 仅保留为墓碑：被旧客户端拉起时返回「此 MCP 已经下线，请删除 sayall_history 配置」，不读取回眸历史、授权状态、客户端配置或任何用户文件。旧客户端中的 `sayall_history` MCP 配置不会自动删除，需要用户手动移除；旧版本写入的授权文件与回眸归档、录音保留在原位，不自动清理。

既有回眸配置从旧 schema 升级时一次性迁移为关闭且允许列表为空：读取时不改写旧 `settings.json`，下一次正常保存时写入当前 schema。旧归档默认不显示，重新开启并添加对应 App 后仍可查看；不受允许列表管理的历史可通过「全部删除」清理。

## 删除范围

本次有意删除 11 个本地 Agent 访问与 MCP 实现文件：

- `crates/sayall-core/src/agent_access.rs`、`crates/sayall-core/src/mcp_config.rs`：授权状态、访问令牌与 MCP 配置生成。
- `crates/sayall-mcp/src/audit.rs`、`crates/sayall-mcp/src/paths.rs`、`crates/sayall-mcp/src/service.rs`：MCP stdio 服务、历史查询与审计实现；`crates/sayall-mcp` 保留墓碑入口。
- `src-tauri/src/agent_access.rs` 与 `src-tauri/src/agent_access/tests.rs`：授权文件读写、客户端探测与配置写入、相关 Tauri 命令。
- `src/lib/agent-access.ts`、`src/pages/ReflectionsAgentAccess.vue`、`src/pages/ReflectionsAgentAccess.test.ts`、`src/pages/reflections-agent-access-view.ts`：回眸页本地 Agent 访问界面与前端状态。

允许列表、受限应用排除、文字捕获与录音仍由 `sayall-windows`、`sayall-core`、`src-tauri` 和回眸页现有模块提供；回眸数据、个人中心统计与语音输入、按键链路不受影响。

## 安装与回退

升级安装后验证回眸页无本地 Agent 访问入口、旧 `sayall_history` 客户端被拉起时收到下线提示，并复查允许列表与旧归档显示。升级或卸载不删除 `%LOCALAPPDATA%\SayAll\transcripts` 中的历史与录音。

若需回退，整套安装上个兼容版本，并复查旧 Agent 授权与 MCP 客户端配置是否需要重新启用或撤销。

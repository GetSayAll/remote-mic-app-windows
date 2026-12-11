# 1.9.19 预览版发布后 CDN 同步失败与稳定通道漂移

- 发现日期：2026-12-03
- 状态：已补 stable feed 对账；stable feed 已通过手动重试恢复到 1.9.19，等待下一次发布/转正式版复验自动路径
- 影响范围：Windows 1.9.19；预览发布后 preview feed 停留在 1.9.13；转正式版后 stable feed 停留在 1.9.7
- 功能点：`sync-windows-cdn-after-release` / `Sync Windows update feeds`
- 现象：v1.9.19 于 2026-12-02T16:18:33Z 发布为 prerelease；自动 release run 启动但失败。2026-12-03 把 v1.9.19 从 prerelease 转为正式版后，没有产生新的同步 run，stable feed 仍是 1.9.7。
- 复现条件：自动 release 触发官网同步；官网 run 在 GitHub API releases 请求超时时失败。之后通过 GitHub UI 修改 prerelease 标志，未产生新的 `sync-windows-cdn-after-release` run；旧 reconcile 只比较 preview feed，因此 stable 漂移未被发现。
- 正常预期：发布后自动 dispatch 官网 `sync-windows-update-feeds`，并等待成功；预发布转正式版后 stable feed 必须跟上。
- 证据：自动 release run 46925646958 为 `failure`；官网 run 46926261227 报 `Channel request timed out: https://api.github.com/repos/GetSayAll/remote-mic-app-windows/releases`；手动重试 46925457780 / 46925486885 成功，preview feed 更新为 1.9.19。转正式版后 v1.9.19 Release `prerelease=false`、`updated_at=2026-12-03T04:27:34Z`，stable feed 仍为 1.9.7；旧 reconcile run 46926708187 因 preview 已是 1.9.19 而无操作。之后两次 stable 手动同步：47035671596 失败（staging feed bytes changed），47035953735 / 47035970673 重试成功，stable feed 与 preview 均为 1.9.19。
- 根因：第一次失败是官网同步的上游 GitHub API 超时；转正式版没有触发新的同步（`released`/编辑事件未被可靠投递或未被工作流覆盖）；旧 reconcile 只检查 preview，遗漏 stable。
- 修复：`sync-windows-cdn-after-release` 事件类型增至 `published`、`prereleased`、`released`；`reconcile-windows-cdn` 同时比较最新预览版/正式版 Release 与 preview/stable 两个 feed，任一落后时直接用 `SAYALL_FEED_SYNC_TOKEN` dispatch 官网 `Sync Windows update feeds`，不依赖 `GITHUB_TOKEN` 触发第二个 workflow。
- 验证：手动同步 v1.9.19 在官网重试成功后 preview feed 为 1.9.19，stable 重试后也为 1.9.19；稳定版安装包 URL 仍指向 v1.9.19，feed 签名与 Release `.sig` 一致。新版 reconcile 的 stable 漂移检测与首次定时/转正式版自动路径待本次修复合并后复验。
- 隐私检查：本文不含 token、设备身份、个人路径或语音内容。

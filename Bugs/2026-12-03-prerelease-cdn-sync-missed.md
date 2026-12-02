# 1.9.19 预览版发布后未自动触发 CDN 同步

- 发现日期：2026-12-03
- 状态：已补自动兜底，等待下一次预览版发布复验
- 影响范围：Windows 1.9.19 预览版；preview feed 在发布后仍停留在 1.9.13
- 功能点：`sync-windows-cdn-after-release` / `Sync Windows update feeds`
- 现象：v1.9.19 于 2026-12-02T16:18:33Z 发布为 prerelease；Windows 仓没有产生 `release` 事件的 CDN 同步 run，preview/stable feed 仍为 1.9.13/1.9.7。
- 复现条件：Release 由 `github-actions` 创建/发布（draft 由 Release workflow 使用 GitHub Actions token 创建），随后发布；工作流原只声明 `release: types: [published]`。
- 正常预期：发布后自动 dispatch 官网 `sync-windows-update-feeds`，并等待成功。
- 证据：v1.9.19 Release 的 `author=github-actions[bot]`、`prerelease=true`、`published_at=2026-12-02T16:18:33Z`；`gh run list --event release` 无记录；手动 dispatch v1.9.19 的 Windows run 46924776820 失败，官网 run 46924798119 在 staging 构建阶段因 Mac `appcast.xml` 请求超时失败；重试 run 46925457780 / 46925486885 均成功，preview feed 更新为 1.9.19，安装包 CDN 302 -> R2 200，签名与 Release `.sig` 一致。
- 根因：已确认没有产生 release 事件 run；GitHub Actions 对由 `GITHUB_TOKEN` 触发的 release 事件不会创建新 run。事件类型补全只能覆盖部分发布动作，不能解决 token 抑制，因此增加定时对账兜底。
- 修复：`sync-windows-cdn-after-release` 事件类型增至 `published`、`prereleased`、`released`；新增 `reconcile-windows-cdn`，每 30 分钟比较最新已发布 Release 与 preview feed，落后时直接用 `SAYALL_FEED_SYNC_TOKEN` dispatch 官网 `Sync Windows update feeds`，不依赖 `GITHUB_TOKEN` 触发第二个 workflow。
- 验证：手动同步 v1.9.19 在官网重试成功后 preview feed 为 1.9.19、stable 为 1.9.7；Windows run 46925457780 与官网 run 46925486885 均成功，feed/安装包/CDN 签名已核对。自动 `release` 事件路径与定时对账的首次真实运行仍为 `deferred`，等下一次发布/定时 run。
- 隐私检查：本文不含 token、设备身份、个人路径或语音内容。

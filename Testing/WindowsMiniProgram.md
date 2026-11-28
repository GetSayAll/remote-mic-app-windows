# Windows 微信小程序连接：测试手册

日期：2026-11-28。对应改动：`feat/windows-miniapp-connect-20261128`。

## 自动化

在公开宿主：

```powershell
corepack pnpm test
corepack pnpm build
```

覆盖点：

- `MobileRemoteSection.test.ts`：打开弹窗即生成二维码；等待扫码显示二维码和相对过期时间；等待确认使用 `webApproval` 的独立 request id；未登录不生成二维码；未开通 Plus 仍显示二维码和开通入口；断开只结束小程序会话。
- `i18n.test.ts`：新增中文文案都有英文翻译。
- 私有注入后 `cargo check -p sayall-windows-app`：公开 `WebRemoteState` 新增
  `sign_in_required` / `plus_required` / `rejected`，私有 hook 按真实会话状态映射。

## 本机 UI 走查（已做）

1. 安装注入构建，打开「连接」页。
2. 点「微信小程序」行的「连接」。
3. 约 5 秒后（会员服务建会话 + 中继连接）弹窗进入「等待扫码」，显示小程序码和「二维码将在 5 分钟后过期。」。
4. 点「断开」：弹窗关闭，行状态回到「尚未开启 / 连接」。

该走查证明公开 UI、IPC、会员建会话与中继连接已连通；**不等于**真实微信扫描、审批、按键和语音通过。

## 真机待验收

- 真实微信扫描小程序码，确认扫码后进入确认态并显示 4 位校验码。
- 在 Windows 弹窗点「允许连接」，确认小程序进入已连接，按键与按住说话可用。
- 拒绝、取消等待、二维码过期后重新生成。
- iPhone/Android 小程序与电脑不同网络（走中继）的连接。
- 未登录、未开通 Plus 两种门禁状态。
- Windows 防火墙拦截、睡眠唤醒、退出重开。

## 边界

- 本机 UI 走查使用 WebView2 远程调试驱动真实安装版；截图和 DOM 文本只作公开界面证据。
- 小程序扫码、微信账号状态和真实音频链路必须在真机复测后才能写 `passed`。

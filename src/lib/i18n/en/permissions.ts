// English strings for permissions. Key = exact Chinese source passed to t().
export default {
  // 页面标题 / 设置分组
  "权限": "Permissions",
  "诊断与日志": "Diagnostics & Logs",

  // 权限状态
  "语音链路已就绪": "Voice ready",
  "待验证": "Pending verification",
  "当前电脑不支持": "Not supported on this PC",
  "已运行": "Running",
  "已就绪": "Ready",
  "待选择设备": "Select a device",

  // 权限列表
  "蓝牙": "Bluetooth",
  "读取已配对的遥控器并建立连接。": "Read paired remotes and establish a connection.",
  "按键监听与映射": "Button Listening & Mapping",
  "只监听小米遥控器的按键；只有你为按键配置了动作时，才会向电脑发送按键。":
    "Only listens to Xiaomi remote buttons. Keys are sent to the PC only when you have assigned an action to a button.",
  "音频设备": "Audio Device",
  "语音设备由你明确选择，不改动系统默认设备。":
    "You explicitly choose the voice device. System default devices are not changed.",

  // 诊断摘要
  "诊断摘要": "Diagnostic Summary",
  "摘要不含设备地址、语音内容等隐私信息，可放心复制发给开发者排查问题。":
    "The summary contains no device addresses, voice content, or other private information. You can safely copy it to a developer for troubleshooting.",
  "复制诊断摘要": "Copy Diagnostic Summary",
  "正在复制…": "Copying…",
  "正在打开…": "Opening…",
  "打开日志目录": "Open Log Folder",
  "日志记录本机运行细节，供支持排查；平时不会自动上传；只有你主动发送时才会发送安全诊断事件。":
    "Logs record local runtime details for troubleshooting. They are not uploaded automatically; secure diagnostic events are sent only when you choose to send them.",
  "日志加密后供支持排查；平时不会自动上传；只有你主动发送时才会发送安全诊断事件。":
    "Logs are encrypted for support. They are not uploaded automatically; secure diagnostic events are sent only when you choose to send them.",
  "应用日志": "Application Logs",
  "打开本机诊断日志，或复制脱敏诊断摘要。":
    "Open the local diagnostic log or copy a redacted diagnostic summary.",
  "打开加密支持日志，或复制脱敏诊断摘要。":
    "Open encrypted support logs or copy a redacted diagnostic summary.",
  "除非你主动发送诊断信息，否则不会上传。":
    "Nothing is uploaded unless you choose to send diagnostic information.",
  "日志记录本机运行细节，遇到问题时连同摘要一起发给开发者。":
    "Logs record local runtime details. If you run into a problem, send them to a developer together with the summary.",
  "当前环境不支持剪贴板写入。": "Clipboard writing is not supported in this environment.",
  "正在读取当前运行状态…": "Reading the current app status…",
  "诊断摘要已复制到剪贴板": "Diagnostic summary copied to the clipboard.",
  "正在打开日志目录…": "Opening the log folder…",
  "已打开日志目录：{directory}": "Log folder opened: {directory}",
  "导出诊断包": "Export Diagnostic Bundle",
  "正在打包…": "Packaging…",
  "正在打包诊断包…": "Packaging the diagnostic bundle…",
  "已导出诊断包：{path}（日志 {logs} 份、服务日志 {service} 份，把该文件发给支持人员即可）":
    "Diagnostic bundle exported: {path} (app logs: {logs}, service logs: {service}). Send this file to support.",

  // 失败文案（原始错误只进日志）
  "无法复制诊断摘要，请稍后重试。": "Couldn't copy the diagnostic summary. Please try again later.",
  "无法打开日志目录，请稍后重试。": "Couldn't open the log folder. Please try again later.",
  "无法导出诊断包，请稍后重试。":
    "Couldn't export the diagnostic bundle. Please try again later.",

  // 发送诊断信息（仅私有构建出现）
  "发送诊断信息": "Send Diagnostic Information",
  "正在发送诊断信息…": "Sending diagnostic information…",
  "已发送 {count} 条诊断信息": "Sent {count} diagnostic items",
  "没有可发送的诊断信息。": "There is no diagnostic information to send.",
  "发送诊断信息失败，请稍后重试。":
    "Couldn't send the diagnostic information. Please try again later.",
  "正在发送…": "Sending…",
  "诊断服务尚未配置，无法发送。": "The diagnostic service is not configured, so nothing can be sent.",
  "诊断服务配置无效，无法发送。": "The diagnostic service configuration is invalid, so nothing can be sent.",
} as Record<string, string>;

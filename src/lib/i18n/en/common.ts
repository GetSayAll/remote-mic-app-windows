// English strings for common. Key = exact Chinese source passed to t().
export default {
  // 产品名
  "无线麦 SayAll": "SayAll",
  "设置页面": "Page navigation",
  // 通用动作
  "取消": "Cancel",
  "关闭": "Close",
  "好": "OK",
  "查看": "View",
  "忽略此提醒": "Dismiss this notice",
  // 自定义标题栏
  "最小化": "Minimize",
  "最大化或还原": "Maximize / Restore",
  // 「自定义按键」确认弹窗
  "开启“自定义按键”？": "Turn on “Custom button”?",
  "打开后，下面这些按键只执行你设置的动作，不再执行它们原本的按键效果：": "Once on, these buttons run only your action and no longer perform their original key effects:",
  "方向键（上、下、左、右）、确定键、主页键、菜单键、TV 键。": "the arrow keys (Up, Down, Left, Right), OK, Home, Menu, and TV.",
  "这 8 个键共用同一个开关：打开后一起生效，关闭后一起恢复原来。物理键盘上的同名按键不受影响。打开时会弹出 Windows 授权窗口，请选择“是”。": "All 8 buttons share one switch: they turn on together and return to their original behavior together. Same-named keys on a physical keyboard are unaffected. Windows asks for authorization when you turn it on — choose Yes.",
  "个别杀毒软件可能把这个功能当成风险，拦截或关闭它，导致按键失灵、开启失败。":
    "Some antivirus apps may treat this feature as a risk and block or turn it off, which can make the keys stop working or prevent it from turning on.",
  "个别游戏带有防作弊保护，可能和这个功能合不来：表现为按键失灵、游戏打不开等。玩这类游戏前，建议先把「自定义按键」关掉。":
    "Some games use anti-cheat protection that may conflict with this feature, causing keys to stop working or the game to fail to open. Turn off “Custom button” before playing these games.",
  "无线麦只读取这个遥控器的按键，不收集、不上传任何其他信息。随时可以关闭，关闭后一切恢复原样。":
    "SayAll only reads this remote's keys. It does not collect or upload any other information. You can turn it off at any time; everything returns to normal.",
  "开启": "Enable",
  // 电量指示与会员锁标
  "电量未知": "Battery level unknown",
  "遥控器未连接": "Remote not connected",
  "暂时读不到遥控器电量": "Battery level is temporarily unavailable",
  "遥控器电量 {level}%": "Remote battery {level}%",
  "需要 Plus 会员": "Requires Plus membership",
  // 主界面
  "无法读取运行状态，请稍后重试。": "Couldn't read the app status. Please try again later.",
  "发现新版本 {version}": "Update available: {version}",
  // 更新完成提示（对齐 Mac update.completed.*）
  "无线麦 SayAll 已更新": "SayAll Updated",
  "已成功更新到版本 {version}。": "Successfully updated to version {version}.",
  // 覆盖升级/应用内升级后的按键待重启全局横幅（2026-12-10）。
  "如果还要用语音输入，请先安装 VB-CABLE，装好后重启一次电脑；语音和遥控器按键都会准备好，只需要重启这一次。重启前普通按键仍可正常使用。（用开始菜单里的「重启」，不要选「关机」）":
    "If you also use voice input, install VB-CABLE first, then restart the computer once. Voice and the remote buttons will both be ready after that single restart. Regular buttons still work before the restart. (Use Restart in the Start menu; do not choose Shut down.)",
  "已打开官方下载页；安装完成后重启一次电脑（用开始菜单里的「重启」，不要选「关机」）":
    "The official download page is open. Restart the computer once after installation. (Use Restart in the Start menu; do not choose Shut down.)",
  "VB-CABLE 已经装好": "VB-CABLE is installed",
  // 应用选择器（单一选择）
  "选择应用": "Choose App",
  "从本机扫描或手动选择程序。一次只能选择一个应用。":
    "Scan this PC or choose a program. You can select one app.",
  "本机扫描": "Local Scan",
  "程序选择": "Program",
  "手动": "Manual",
  "{count} 个应用": "{count} apps",
  "支持 .exe 和 .lnk": "Supports .exe and .lnk",
  "适用于便携应用，或扫描列表里没有的程序。":
    "For portable apps, or apps not in the scan list.",
  "已选择应用。要重新选择，请先取消下方已选择的应用。":
    "App selected. To choose another, cancel the selected app below first.",
  "尚未选择应用。请从上方两个入口中选择一个。":
    "No app selected. Choose one from the two sections above.",
  "已选择": "Selected",
  "还没有选择应用": "No app selected",
  "取消选择": "Clear Selection",
  "正在保存…": "Saving…",
  "添加应用": "Add App",
  "已选择：{name}": "Selected: {name}",
  "关闭应用选择": "Close app picker",
  "搜索本机应用": "Search installed apps",
  "搜索应用": "Search apps",
  "重新扫描": "Scan Again",
  "正在扫描…": "Scanning…",
  "正在检查应用…": "Checking app…",
  "未找到匹配的应用": "No matching apps found",
  "已添加": "Added",
  "选择程序或快捷方式": "Choose a program or shortcut",
  "扫描本机应用，或选择任意程序或快捷方式":
    "Scan installed apps, or choose any program or shortcut",
  "无法读取本机应用列表，请稍后重试。": "Couldn't read the list of installed apps. Please try again later.",
  // 兼容旧选择器的词条；当前界面不再使用。
  "本机应用": "Installed Apps",
  "全选当前结果": "Select all results",
  "{count} 个应用 · 已选 {selected}": "{count} apps · {selected} selected",
  "正在添加…": "Adding…",
  "添加所选": "Add Selected",
  "（{count}）": " ({count})",
} as Record<string, string>;

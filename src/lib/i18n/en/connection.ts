// English strings for connection. Key = exact Chinese source passed to t().
export default {
  // 通用操作失败（原始 IPC/后端错误只进控制台）
  "未捕获到按键，请重新录入。": "No keys captured. Try recording again.",
  "检测中…": "Checking…",
  "请确保语音输入工具使用相同的快捷键，并避免与其他应用冲突。": "Use the same shortcut in your voice input tool and avoid conflicts with other apps.",
  "如果使用输入法进行语音输入，请先手动切换到该输入法，或在它的设置里打开「全局快捷键」或「全局唤起语音」。":
    "If you use an input method for voice input, switch to it manually first, or turn on its global shortcut or global voice activation in its settings.",
  "如果多个输入法使用同一个快捷键，按下语音键可能被另一个输入法抢走，甚至切回另一个输入法；请给它们设置不同的快捷键。":
    "If several input methods use the same shortcut, pressing the voice button may be taken over by another input method and even switch back to it. Give them different shortcuts.",
  "Vokie 没有运行：按住遥控器语音键不会唤起它。打开 Vokie 后再试。": "Vokie is not running. Open Vokie and try again.",
  "Vokie 没有运行": "Vokie is not running",
  "Typeless 没有运行": "Typeless is not running",
  "按住遥控器语音键不会唤起它。打开 Vokie 后再试。": "Pressing the remote voice button will not open it. Open Vokie and try again.",
  "打开 Typeless 后再试。": "Open Typeless and try again.",
  "操作没有完成，请稍后重试": "The action did not complete. Try again later.",
  "连接出现问题，请稍后重试。": "There is a connection problem. Try again later.",
  "遥控器没有响应这台电脑": "The remote is not responding to this PC",
  "如果这支遥控器最近在别的电脑、手机或电视上配对过，这台电脑里的配对记录已经失效，它不会自己连回来。":
    "If this remote was recently paired with another computer, phone, or TV, the pairing stored on this PC is no longer valid and the remote will not reconnect on its own.",
  "先按一下遥控器的任意键唤醒它，等 10 秒看是否自动恢复。":
    "Press any button on the remote to wake it, then wait 10 seconds to see if it reconnects.",
  "在 Windows 蓝牙设置里先删除这支遥控器 → 同时长按「主页」+「菜单」重置蓝牙，重新配对连接":
    "Remove this remote in Windows Bluetooth settings first → then hold Home + Menu together to reset Bluetooth and pair it again",
  "语音键无法使用": "The voice button cannot be used",
  "Windows 拒绝了这台电脑访问遥控器的语音服务（普通按键不受影响）。删除配对并重新配对可以恢复；如果之后重启电脑又出现，需要再次重新配对。":
    "Windows refused this PC access to the remote's voice service (the regular buttons are not affected). Removing the pairing and pairing the remote again will restore it; if the same problem comes back after a PC restart, pair it again.",
  "在 Windows 蓝牙设置里先删除这支遥控器。":
    "Remove this remote in Windows Bluetooth settings first.",
  "同时长按「主页」+「菜单」重置蓝牙，重新配对连接":
    "Then hold Home + Menu together to reset Bluetooth and pair it again",
  "语音设备出现问题，请稍后重试。": "There is an audio device problem. Try again later.",

  // 输入工具卡片与状态胶囊
  "按住语音键说话，松开出字": "Hold the voice button, speak, then release to insert text",
  "用默认语音键，最省事": "Uses the default voice trigger key; simplest option",
  "Vokie": "Vokie",
  "遥控器按住说话，移动端支持点按": "Remote: hold to talk; mobile: tap support",
  "按一下遥控器语音键": "Tap the remote's voice button",
  "语音键怎么用": "How to use the voice button",
  "遥控器：": "Remote:",
  "按住语音键说话，松开结束。": "Hold the voice button while speaking, then release.",
  "移动端：": "Mobile:",
  "长按：按住说话，松开结束。": "Hold: press and hold while speaking, then release.",
  "点按：按一下开始，说完再点一下结束。": "Tap: tap once to start, then tap again when you finish.",
  "Typeless 本身只认点按；用遥控器时，按住说话就行，无线麦会自动转换。":
    "Typeless only accepts taps. With the remote, just press and hold; SayAll converts it automatically.",
  "Vokie 的触发方式": "How Vokie is triggered",
  "Typeless 的触发方式": "How Typeless is triggered",
  "Vokie 使用默认的右 Alt，SayAll 与它保持一致":
    "Vokie uses the default Right Alt; SayAll matches it",
  "SayAll 会把按住说话转成两次右 Alt 点按":
    "SayAll turns hold-to-talk into two Right Alt taps",
  "固定触发；保持 Vokie 默认的右 Alt 即可。":
    "Fixed trigger; keep Vokie's default Right Alt.",
  "只认点按；用遥控器时按住说话，SayAll 会自动转换。":
    "Tap-only; with the remote, hold to talk and SayAll converts it automatically.",
  "使用默认的右 Alt；SayAll 会把遥控器语音键转成右 Alt":
    "Uses the default Right Alt; SayAll turns the remote's voice button into Right Alt",
  "在 Vokie 的麦克风里选 CABLE Output": "Select CABLE Output as Vokie's microphone",
  "Vokie 的按住说话快捷键保持默认的右 Alt":
    "Keep Vokie's hold-to-talk shortcut at the default Right Alt",
  "SayAll 的语音键已自动设为右 Alt，不用再改":
    "SayAll's voice button is already set to Right Alt; no change needed",
  "在要写字的地方按住遥控器语音键": "In the text field, hold the remote's voice button",
  "只认点按；SayAll 会把遥控器按住转换成两次右 Alt 点按":
    "Tap-only; SayAll turns holding the remote into two Right Alt taps",
  "在 Typeless 的麦克风里选 CABLE Output": "Select CABLE Output as Typeless's microphone",
  "将 Typeless 的「语音输入」快捷键改为右 Alt":
    "Change Typeless's Voice Input shortcut to Right Alt",
  "遥控器：按住语音键说话，松开结束":
    "Remote: hold the voice button while speaking, then release",
  "移动端长按：按住说话，松开结束":
    "Mobile hold: press and hold while speaking, then release",
  "移动端点按：按一下开始，说完再点一下结束":
    "Mobile tap: tap once to start, tap again when finished",
  "Typeless 没有运行时不会响应；请先打开 Typeless 并保持它在后台运行。":
    "Typeless does not respond while it is not running. Open Typeless and leave it running in the background.",
  "Typeless 麦克风选 CABLE Output": "Set Typeless's microphone to CABLE Output",
  "Typeless 的“语音输入”快捷键改为 右 Alt":
    "Change Typeless's Voice Input shortcut to Right Alt",
  "Right Alt": "Right Alt",
  "语音功能已就绪，按一下遥控器语音键就能说话":
    "Voice is ready. Tap the remote's voice button to speak.",
  "设置一次，之后按一下遥控器语音键开始，说完再按一下。":
    "Set it up once. After that, tap the remote's voice button to start and tap again when you finish.",
  "检测到 Vokie 正在运行：它和 Typeless 都用右 Alt，请先退出 Vokie。":
    "Vokie is running. It and Typeless both use Right Alt, so quit Vokie first.",
  "退出 Vokie": "Quit Vokie",
  "退出 Typeless": "Quit Typeless",
  "确认退出": "Quit",
  "退出 Vokie 会立即结束它，未保存的内容可能丢失。":
    "Quitting Vokie ends it immediately. Unsaved content may be lost.",
  "退出 Typeless 会立即结束它，未保存的内容可能丢失。":
    "Quitting Typeless ends it immediately. Unsaved content may be lost.",
  "正在退出 Vokie…": "Quitting Vokie…",
  "正在退出 Typeless…": "Quitting Typeless…",
  "已退出 Vokie。": "Vokie has quit.",
  "已退出 Typeless。": "Typeless has quit.",
  "没有权限退出，请从任务栏或任务管理器手动退出。":
    "SayAll does not have permission to quit it. Quit it from the taskbar or Task Manager.",
  "若退出后仍在运行，请从任务栏或任务管理器手动退出。":
    "If it is still running after quitting, quit it from the taskbar or Task Manager.",
  "没有找到正在运行的应用；请点“重新检测”。":
    "No running app was found. Click “Check again”.",
  "退出失败，请从任务栏或任务管理器手动退出。":
    "Could not quit it. Quit it from the taskbar or Task Manager.",
  "检测到 Typeless 正在运行：它和 Vokie 都用右 Alt，Vokie 收不到语音键。要用 Vokie，请先退出 Typeless。":
    "Typeless is running. It and Vokie both use Right Alt, so Vokie cannot receive the voice button. Quit Typeless before using Vokie.",
  "Typeless 本身只认“按一下开始、再按一下结束”，无线麦会替你发两次右 Alt 点按；请先把 Typeless 的“语音输入”改为右 Alt。用遥控器时按住说话即可。":
    "Typeless itself only supports “tap once to start, tap again to stop”. SayAll sends two Right Alt taps for you; first change Typeless's Voice Input to Right Alt. With the remote, just press and hold to talk.",
  "流式显示，智能整理，不占用输入法":
    "Shows text live, organizes speech intelligently, does not replace your input method",
  "语音输入工具": "Voice Input Tool",
  "语音输入": "Voice Input",
  "开口即文字：按住说，松开停，让表达快一步":
    "Speak and it becomes text: hold to talk, release to stop, and express yourself faster",
  "测试一下": "Try it out",
  "鼠标放到这里，按住语音键说话，比如说：按住语音键说话会自动转成文字":
    "Put the cursor here and hold the voice key to speak. For example: hold the voice key and your speech becomes text automatically",
  "自己指定按键": "Choose the key yourself",
  "已自动设置": "Set up automatically",
  "未同步，点左侧卡片重设": "Out of sync. Click the card on the left to reset.",

  // 快捷键录入
  "已切换输入工具，已取消录入": "Input tool switched. Recording cancelled.",
  "已取消录入": "Recording cancelled.",
  "窗口失去焦点，已取消录入": "The window lost focus. Recording cancelled.",
  "录入已超时，请重新录入": "Recording timed out. Record again.",
  "按住说话快捷键已设为 {chord}": "Voice trigger key set to {chord}",
  "按住说话快捷键已关闭，语音键仅输出语音":
    "Voice trigger key is off. The voice button only sends voice.",
  "检测到仍有按住的按键，请先松开所有按键；松开后即可按新组合，录入将自动开始":
    "Some keys are still held down. Release all keys first; recording starts automatically once they are released.",
  "选与你输入工具里一致的语音键：":
    "Choose the voice trigger key that matches your input tool:",
  "请按下你输入工具当前设置的语音键（也可单独按一个修饰键）；按 Esc 取消":
    "Press the voice trigger key currently set in your input tool (a single modifier key also works). Press Esc to cancel.",
  "按“自定义组合键”时仍按着键的组合不会完整录入，先松手即可。":
    "If keys are still held when you click “Custom shortcut”, the combination is not recorded completely. Release them first.",
  "录入中…（按 Esc 取消）": "Recording… (Esc to cancel)",
  "自定义组合键": "Custom shortcut",
  "自定义组合键（暂未开放）": "Custom shortcut (not available yet)",
  "按键录入": "Record keys",
  "手动选择": "Choose manually",
  "手动修改": "Edit manually",
  "重新录入": "Record again",
  "搜索按键": "Search keys",
  "当前组合：{chord}": "Current combination: {chord}",
  "当前快捷键：{chord}": "Current shortcut: {chord}",
  "录入结果：{chord}": "Recorded: {chord}",
  "请选择修饰键或一个功能键": "Choose modifier keys or a function key",
  "先选 Alt、Ctrl、Win 这类修饰键，再选一个按键；最多 4 个键。":
    "Choose Alt, Ctrl, Win, or similar modifier keys, then one key; up to 4 keys.",
  "常见语音快捷键": "Common voice shortcuts",
  "常见语音输入快捷键（仅供参考）": "Common voice input shortcuts (reference only)",
  "单修饰键（尤其右 Alt）": "Single modifier (especially Right Alt)",
  "右 Alt、右 Ctrl、左 Alt；左右区分很重要（右 Alt ≠ 左 Alt，右 Ctrl ≠ 左 Ctrl）。":
    "Right Alt, Right Ctrl, Left Alt. Left and right matter (Right Alt ≠ Left Alt, Right Ctrl ≠ Left Ctrl).",
  "2–3 个修饰键的组合": "Combinations of 2–3 modifiers",
  "Ctrl + Win、Ctrl + Win + Space、Ctrl + Space、Alt + Space。":
    "Ctrl + Win, Ctrl + Win + Space, Ctrl + Space, Alt + Space.",
  "单个功能键": "Single function key",
  "F6；以及系统级的 Win + H。": "F6; and the system shortcut Win + H.",
  "不建议设置的组合": "Combinations not recommended",
  "Ctrl + Shift、Alt + Shift 及其与其他键的组合（如 Ctrl + Shift + K），容易被 Windows 当作切换输入法；Win + Space 也属于系统切换输入法快捷键。":
    "Ctrl + Shift, Alt + Shift, and combinations with other keys (e.g. Ctrl + Shift + K) are easily treated by Windows as input-method switch shortcuts; Win + Space is also a system input-method switch shortcut.",
  "这里只是常见参考，请以你输入工具里实际设置的语音键为准；多个输入法设置同一个快捷键时容易被互相抢占。":
    "This is only a reference; use the shortcut actually set in your tool. When several input methods share the same shortcut, one may take over the other.",
  "未完整录入，请重试或手动选择": "Incomplete recording. Try again or choose keys manually.",
  "请至少选择一个按键。": "Choose at least one key.",
  "最多只能选 4 个按键。": "You can choose up to 4 keys.",
  "同一个按键不能重复选择。": "The same key cannot be selected twice.",
  "除了 Ctrl、Shift、Alt、Win 这类键，最多只能再选一个按键。":
    "Besides Ctrl, Shift, Alt, or Win, you can choose only one other key.",
  "音量键和媒体键不能用作语音键。": "Volume and media keys cannot be used as the voice trigger key.",
  "单独一个键目前只支持 F1–F12 或 Esc；其他按键需要再配一个修饰键。":
    "A single key currently supports only F1–F12 or Esc; pair other keys with a modifier.",
  "不能只选 Win 键，它会被系统开始菜单占用。":
    "The Win key alone cannot be used because it opens the Start menu.",
  "Win + L 和 Ctrl + Alt + Del 被系统占用，不能用作语音键。":
    "Win + L and Ctrl + Alt + Del are reserved by Windows and cannot be used as the voice trigger key.",
  "已打开 Vokie 官网；安装后点“重新检测”。":
    "Opened the Vokie website. After installing, click “Check again”.",
  "Vokie 已在运行。": "Vokie is running.",
  "还没检测到 Vokie 在运行；如果它已经打开，点“重新检测”。":
    "Vokie is not running yet. If you have already opened it, click “Check again”.",
  "已打开 Vokie；正在等待它启动…": "Opened Vokie. Waiting for it to start…",
  "没有检测到 Vokie。先安装，再回来设置。":
    "Vokie was not found. Install it, then come back to set it up.",
  "打开官网 vokie.com": "Open vokie.com",
  "打开 Vokie": "Open Vokie",
  "Vokie 正在运行，会抢走 Typeless 的语音键。请先退出 Vokie。":
    "Vokie is running and will take over Typeless's voice button. Quit Vokie first.",
  "没有检测到 Typeless。先安装，再回来设置。":
    "Typeless was not found. Install it, then come back to set it up.",
  "打开官网 typeless.com": "Open typeless.com",
  "Typeless 没有运行。打开它后再试。":
    "Typeless is not running. Open it and try again.",
  "打开 Typeless": "Open Typeless",
  "Typeless 已在运行。": "Typeless is running.",
  "已打开 Typeless 官网；安装后点“重新检测”。":
    "Opened the Typeless website. After installing, click “Check again”.",
  "已打开 Typeless；正在等待它启动…": "Opened Typeless. Waiting for it to start…",
  "还没检测到 Typeless 在运行；如果它已经打开，点“重新检测”。":
    "Typeless is not running yet. If you have already opened it, click “Check again”.",
  "最近一次语音可能不完整": "The last voice session may have been incomplete",
  "可以换一个 USB 接口再试": "Try another USB port",
  "如果遥控器是通过外接 USB 蓝牙适配器连接的，换一个 USB 2.0 接口再试（通常是黑色接口）；部分 USB 3.0 接口会干扰蓝牙。换好后重新插拔适配器，应用会继续自动重试。":
    "If the remote uses an external USB Bluetooth adapter, try a USB 2.0 port (usually black). Some USB 3.0 ports can interfere with Bluetooth. Reconnect the adapter and SayAll will keep retrying.",
  "连接": "Connect",
  "已连接": "Connected",
  "未连接": "Not connected",
  "实体遥控器": "Physical remote",
  "可选": "Optional",
  "当前由移动端控制": "Controlled from mobile",
  "需要时再配对，不影响当前移动端使用":
    "Pair it when needed; mobile control keeps working",
  "连接实体遥控器": "Connect physical remote",
  "遥控器连接": "Remote connection",
  "设备": "Devices",
  "连接新的设备": "Connect a new device",
  "连接新的设备，或切换已配对的遥控器": "Connect a new device or switch paired remotes",
  "重新扫描已配对的蓝牙遥控器": "Scan for paired Bluetooth remotes again",
  "连接后显示对应型号的遥控器": "The matching remote photo appears after you connect",
  "遥控器已连接": "Remote connected",
  "语音已就绪，按住麦克风键即可说话": "Voice is ready. Hold the microphone button and speak.",
  "{model} 示意图": "{model} illustration",
  "扫描中…": "Scanning…",
  "扫描已配对设备": "Scan for paired devices",
  "断开中…": "Disconnecting…",
  "断开": "Disconnect",
  "正在连接遥控器…": "Connecting to the remote…",
  "没找到遥控器，按一下遥控器任意键唤醒。":
    "Remote not found. Press any button on the remote to wake it.",
  "遥控器未连接。": "Remote not connected.",
  "连接中…": "Connecting…",
  "语音按键已就绪": "Voice button ready",
  "正在确认语音功能": "Confirming voice support",
  "睡眠唤醒后自动重连": "Reconnects after sleep",
  "语音功能已就绪，按住遥控器语音键就能说话":
    "Voice is ready. Hold the remote's voice button and speak.",
  "正在寻找小米遥控器…": "Looking for Xiaomi remotes…",
  "正在寻找遥控器…": "Looking for remotes…",
  "找到 {count} 个已配对的遥控器": "Paired remotes found: {count}",
  "没有找到已配对的遥控器": "No paired remote found",
  "找到 {count} 个已配对的小米遥控器":
    "Paired Xiaomi remotes found: {count}",
  "没有找到已配对的小米遥控器": "No paired Xiaomi remote found",
  "已连接，正在确认语音功能": "Connected. Confirming voice support…",
  "遥控器连接已释放，本次运行已停止自动重连":
    "Remote connection released. Automatic reconnection is off for this session.",

  // 语音设备
  "语音设备": "Voice devices",
  "读取中…": "Reading…",
  "刷新设备列表": "Refresh device list",
  "收起列表": "Hide list",
  "更换设备": "Change device",
  "选择设备": "Choose device",
  "共 {count} 个设备可选": "Devices available: {count}",
  "推荐": "Recommended",
  "其他音频设备": "Other audio device",
  "正在启用…": "Enabling…",
  "当前设备": "Current device",
  "选择": "Choose",
  "语音会写入选中的设备": "Voice is written to the selected device.",
  "不会自动改动系统默认设备，需要在这里明确选择":
    "Your system default device is not changed automatically. Choose a device here.",
  "正在读取语音设备…": "Reading audio devices…",
  "已检测到 {count} 个 VB-CABLE 语音设备":
    "VB-CABLE audio devices found: {count}",
  "未检测到 VB-CABLE；安装完成后需要重启电脑，再重新检测（用开始菜单里的「重启」，不要选「关机」）":
    "VB-CABLE was not found. After installing it, restart your computer and check again. (Use Restart in the Start menu; do not choose Shut down.)",
  "重启一次电脑后，语音设备就会出现在列表里；重启后再点「重新检测」。（用开始菜单里的「重启」，不要选「关机」）":
    "After one computer restart, the voice device will appear in the list. Then select Rescan. (Use Restart in the Start menu; do not choose Shut down.)",
  "正在打开语音设备…": "Opening audio device…",
  "已自动选择 {name}": "Selected {name} automatically",
  "已选择 {name}": "Selected {name}",
  "已自动改用 {name}（{previous} 暂时打不开）":
    "Switched to {name} automatically ({previous} could not be opened for now).",
  "已打开 VB-CABLE 官方下载页面；安装时需要管理员权限，完成后请重启电脑（用开始菜单里的「重启」，不要选「关机」）":
    "Opened the official VB-CABLE download page. Installation requires administrator permission; restart your computer when it finishes. (Use Restart in the Start menu; do not choose Shut down.)",
  "需要安装 VB-CABLE": "VB-CABLE is required",
  "由 VB-Audio 提供的免费虚拟声卡。安装需要管理员权限，完成后需重启电脑。（用开始菜单里的「重启」，不要选「关机」）":
    "A free virtual audio device from VB-Audio. Installation requires administrator permission; restart your computer when it finishes. (Use Restart in the Start menu; do not choose Shut down.)",
  "正在打开…": "Opening…",
  "打开官方下载页": "Open official download page",
  "重新检测": "Check again",
  "语音设备已就绪。": "Audio device ready.",
  "已检测到 VB-CABLE。在下面列表里选择带「推荐」标记的 CABLE 设备；输入法的麦克风请选择 CABLE Output。":
    "VB-CABLE detected. Choose the CABLE device marked “Recommended” in the list below; set your input tool's microphone to CABLE Output.",
  "正在检测 VB-CABLE…": "Detecting VB-CABLE…",

  // 增益
  "增益": "Gain",
  "0 dB 保持原始音量；数值越大声音越响，也会放大环境噪声。建议先从 6–12 dB 开始。":
    "0 dB keeps the original volume. Higher values make the voice louder and also amplify background noise. Start with 6–12 dB.",
  "增益没有保存，已恢复到上一次的值。":
    "Gain was not saved. Restored the previous value.",

  // 语音输入设置
  "语音输入设置": "Voice input setup",
  "设置一次，之后按住遥控器语音键说话，松开就出字。":
    "Set this up once. After that, hold the remote's voice button to speak and release to insert text.",
  "选择你在用的输入工具": "Choose the input tool you use",
  "选择语音工具": "Choose voice tool",
  "选择要用的语音工具": "Choose the voice tool you want to use",
  "语音输入工具的触发方式": "How the voice input tool is triggered",
  "「语音输入工具」与 SayAll 使用同一个语音键":
    "Voice Input Tool and SayAll use the same voice trigger key",
  "语音触发键": "Voice trigger",
  "遥控器语音键替你按哪个键": "Which key the remote's voice button presses",
  "按住遥控器语音键": "Hold the remote's voice button",
  "右 Alt": "Right Alt",
  "左 Ctrl": "Left Ctrl",
  "左 Win": "Left Win",
  "Ctrl + Win": "Ctrl + Win",
  "左 Alt": "Left Alt",
  "不按键": "No key",
  "自动切换输入法": "Switch input method automatically",
  "目标输入法": "Target input method",
  "请选择输入法": "Choose an input method",
  "已保存的输入法（当前不可用）": "Saved input method (currently unavailable)",
  "语音输入结束后恢复原输入法": "Restore the previous input method after voice input",
  "切换到正确的输入法能加快语音响应。":
    "Switching to the correct input method can speed up voice responses.",
  "照着做": "Follow these steps",
  "按住发送；沿用当前语音键": "Hold to send; uses the same voice trigger key",
  "请在语音输入工具中设置与上方相同的语音键":
    "Set the same voice trigger key in Voice Input Tool as shown above",
  "一次性设置": "One-time setup",
  "在工具的麦克风里选 CABLE Output": "Select CABLE Output as the microphone in the tool",
  "SayAll 的语音键与第 2 步选的键一致":
    "SayAll's voice trigger key matches the one chosen in step 2",
  "每次使用": "Every time you use it",
  "说一句话": "Say a sentence",
  "说完松开即可": "Release when you finish",

  // 照着做
  "照着做（只做一次）": "Follow these steps (once)",
  "Vokie 麦克风选 CABLE Output": "Set Vokie's microphone to CABLE Output",
  "Vokie 快捷键保持默认的 右 Alt": "Keep Vokie's default shortcut, Right Alt",
  "在要写字的地方按住遥控器语音键说话":
    "Hold the remote's voice button where you want to type and speak",
  "输入工具麦克风选 CABLE Output":
    "Set your input tool's microphone to CABLE Output",
  "语音键与第 2 步选的键一致":
    "The voice trigger key matches the key you chose in step 2",
  "按住遥控器语音键说话":
    "Hold the remote's voice button and speak",

  // 语音输入页对齐 Mac 2026-12-19/20
  "流式显示": "Streaming display",
  "语音键": "Voice Button",
  "操作没有完成，请稍后重试。": "The action did not complete. Try again later.",
  "按住说，松开停；目标工具用同一个键":
    "Hold to speak, release to stop; use the same key in your target tool",
  "「{tool}」的触发方式": "How {tool} is triggered",
  "「{tool}」与 SayAll 使用同一个语音键":
    "{tool} and SayAll use the same voice trigger key",
  "检查并修改": "Check and edit",
  "官网": "Website",
  "未安装": "Not installed",
  "未打开": "Not opened",
  "已打开": "Opened",
  "已安装": "Installed",
  "清空": "Clear",
  "请先安装「{tool}」": "Install {tool} first",
  "Typeless 只支持点按触发": "Typeless only supports tap-to-talk",
  "「{tool}」按住说话即可": "Hold the voice button to use {tool}",
  "先安装语音工具": "Install a voice tool first",
  "先处理连接问题": "Fix the connection first",
  "按住触发 · 自动模拟 {key}": "Hold to trigger · simulates {key}",
  "按住语音键": "Hold the voice button",
  "在**「{tool}」**里选 **CABLE Output**":
    "Choose **CABLE Output** as the microphone in **{tool}**",
  "在**工具麦克风**里选 **CABLE Output**":
    "Choose **CABLE Output** as the microphone in your tool",
  "SayAll 的语音键也设为 **{key}**":
    "Also set SayAll's voice trigger key to **{key}**",
  "将 Typeless 的「语音输入」快捷键改为**右 Alt**":
    "Change Typeless's “Voice Input” shortcut to **Right Alt**",
  "SayAll 的语音键已自动设为**右 Alt**，不用再改":
    "SayAll's voice trigger key is already set to **Right Alt**; no change needed",
  "前往下载": "Download",
  "「{tool}」未安装": "{tool} is not installed",
  "安装后才能打开并使用「{tool}」": "Install {tool} before opening and using it",
  "需要时点「打开 {tool}」": "Click “Open {tool}” when needed",
  "设置请在 Vokie 里打开": "Open Vokie to change its settings",
  "未能打开 {tool}，请稍后重试": "Could not open {tool}. Try again later.",
  "已打开官网，安装后会自动检测。":
    "Opened the official website. Installation will be detected automatically.",
  "还没检测到 Vokie 在运行；如果它已经打开，请在本页稍候。":
    "Vokie is not running yet. If it is already open, wait on this page for a moment.",
  "还没检测到 Typeless 在运行；如果它已经打开，请在本页稍候。":
    "Typeless is not running yet. If it is already open, wait on this page for a moment.",
  "还没有连接遥控器": "No remote connected yet",
  "语音输入需要遥控器的麦克风和按键能力":
    "Voice input needs the remote's microphone and button",
  "当前输入法": "Current input method",
  "未知输入法": "Unknown input method",
  "语音输入法": "Voice input method",
  "开启后可选择": "Available after turning on",
  "选择输入法": "Choose an input method",
  "所选输入法不可用": "Selected input method unavailable",
  "没有可用的系统输入法": "No system input methods available",
  "请选择需要自动切换的输入法": "Choose an input method to switch to",
  "所选输入法当前不可用，请重新选择":
    "The selected input method is unavailable. Choose another one.",
  "未能确认语音输入法已选中，请重试":
    "Could not confirm the voice input method was selected. Try again.",
  "关闭时不影响当前输入法": "When off, the current input method is not affected",
  "开始语音输入时自动切换": "Switch automatically when voice input starts",
  "所选语音输入法": "Selected voice input method",
  "{name}按住说话快捷键需要是{key}，且{key}不能被其他应用使用":
    "{name}'s hold-to-talk shortcut must be {key}, and {key} must not be used by other apps",
  "之前的输入法": "Previous input method",
  "查看步骤": "View steps",
  "收起步骤": "Hide steps",
  "关闭提示": "Close hint",
  "先关闭 Vokie 的 {key} 快捷键": "Turn off Vokie's {key} shortcut first",
  "如果 Vokie 仍用 {key} 触发语音，请先关闭或改掉它。":
    "If Vokie still uses {key} to start voice input, turn it off or change it first.",
  "打开 Vokie，进入它的设置。": "Open Vokie and open its settings.",
  "把语音快捷键改为未设置或不冲突的按键。":
    "Change the voice shortcut to unset or a key that does not conflict.",
  "先关闭 Typeless 的 {key} 快捷键": "Turn off Typeless's {key} shortcut first",
  "如果 Typeless 仍用 {key} 触发语音，请先关闭或改掉它。":
    "If Typeless still uses {key} to start voice input, turn it off or change it first.",
  "打开 Typeless，进入快捷键设置。":
    "Open Typeless and open its shortcut settings.",
  "先取消之前工具的 {key} 快捷键":
    "Cancel the previous tool's {key} shortcut first",
  "如果你在之前使用的语音输入工具里绑定了 {key}，请先取消。":
    "If the voice input tool you used before is bound to {key}, cancel it first.",
  "打开之前使用的语音输入工具。": "Open the voice input tool you used before.",
  "取消绑定到 {key} 的语音快捷键。":
    "Remove the voice shortcut bound to {key}.",
  "先关闭「{name}」的 {key} 快捷键":
    "Turn off the {key} shortcut of “{name}” first",
  "如果「{name}」仍用 {key} 触发语音，请先关闭或改掉它。":
    "If “{name}” still uses {key} to start voice input, turn it off or change it first.",
  "打开「{name}」对应的语音工具设置。":
    "Open the voice tool settings for “{name}”.",
  "语音输入进行中，请结束后再修改。":
    "Voice input is in progress. Change this after it ends.",
  "快捷键一致": "Same shortcut",
  "语音输入工具的快捷键与上方保持一致。":
    "Use the same shortcut in your voice input tool as shown above.",
  "输入法语音": "IME voice input",
  "使用输入法的语音输入时，在输入法设置里打开「全局快捷键」或「全局唤起语音」。":
    "For IME voice input, enable “Global hotkey” or “Global voice activation” in the IME settings.",
  "避免冲突": "Avoid conflicts",
  "避免冲突：{conflict}": "Avoid conflicts: {conflict}",
  "多个输入法不要设同一个快捷键，否则可能被抢走。":
    "Do not assign the same shortcut to multiple input methods, or another IME may take it over.",

  // 语音输入页四步重设计 2026-12-20
  "选择语音输入工具": "Choose voice input tool",
  "选择要用的语音输入工具": "Choose the voice input tool you want to use",
  "语音键模式": "Voice Button Mode",
  "按一次说话": "Press Once to Talk",
  "按一下开始收音，再按一下结束；适合豆包「免按模式」等点按式语音工具。":
    "Press once to start recording, then again to stop. Fits tap-style voice tools such as Doubao Hands-Free mode.",
  "按住语音键收音，松开即结束；适合豆包「长按模式」等按住式语音工具。":
    "Hold the voice button to record and release to stop. Fits hold-style voice tools such as Doubao Hold mode.",
  "点一下语音键开始，再点一下结束，比如说：按一下语音键说话会自动转成文字":
    "Tap the voice button to start and tap again to stop, for example: tap the voice button to turn speech into text.",
  "按一下开始，再按一下结束，让表达更轻松":
    "Tap once to start, tap once to stop — speak with ease.",
  "设置前的提示": "Before you set up",
  "提前确认，避免快捷键冲突": "Check these first to avoid shortcut conflicts",
  "下载安装后打开语音输入工具": "Download, install, then open your voice input tool",
  "下载安装后打开 Vokie": "Download, install, then open Vokie",
  "下载安装后打开 Typeless": "Download, install, then open Typeless",
  "下载安装后切换语音输入法": "Download, install, then switch to that input method",
  "下载安装": "Download and install",
  "下载并安装你喜欢的语音输入工具，装好后打开它。":
    "Download and install your favorite voice input tool, then open it.",
  "下载并安装你喜欢的语音输入工具，装好后切换到该输入法。":
    "Download and install your favorite voice input tool, then switch to that input method.",
  "请前往官网下载并安装「{tool}」":
    "Download and install “{tool}” from its official website",
  "使用时先打开 {tool}": "Open {tool} before using it",
  "重新检查": "Check again",
  "退出 {tool}": "Quit {tool}",
  "正在退出 {tool}…": "Quitting {tool}…",
  "退出 {tool} 会立即结束它，未保存的内容可能丢失。":
    "Quitting {tool} ends it immediately; unsaved changes may be lost.",
  "语音快捷键已设为 {chord}": "Voice shortcut set to {chord}",
  "语音快捷键设置": "Voice shortcut settings",
  "语音输入工具设置": "Voice input tool settings",
  "选择常用或自定义语音快捷键": "Choose a common shortcut or add your own",
  "选择常用或自定义的语音快捷键": "Choose a common shortcut or add your own",
  "固定使用语音快捷键，无需修改": "Fixed voice shortcut; no change needed",
  "固定快捷键，无需修改": "Fixed shortcut; no change needed",
  "常用语音快捷键": "Common voice shortcuts",
  "语音快捷键": "Voice shortcut",
  "自定义": "Custom",
  "此语音工具固定使用上面的快捷键。":
    "This voice tool always uses the shortcut shown above.",
  "此语音工具固定使用上面的快捷键；自带输入法设置，无需自动切换。":
    "This voice tool always uses the shortcut shown above; it handles its own input method, so automatic switching is not needed.",
  "遥控器按住说话时，会自动转换成两次点按。":
    "Holding the remote's voice button is converted into two taps automatically.",
  "此语音工具自带输入法设置，无需自动切换。":
    "This voice tool handles its own input method, so automatic switching is not needed.",
  "删除 {chord}": "Delete {chord}",
  "设置语音输入工具的快捷键，保存后会加入常用快捷键。":
    "Set the shortcut for Voice Input Tool. Saved shortcuts are added to Common shortcuts.",
  "麦克风": "Microphone",
  "点按触发": "Tap to trigger",
  "语音工具的快捷键要与第 3 步一致。":
    "The voice tool's shortcut must match the one selected in step 3.",
  "Vokie 的语音快捷键要与第 3 步一致。":
    "Vokie's voice shortcut must match the one selected in step 3.",
  "在 Vokie 里把麦克风选为 CABLE Output。":
    "Set Vokie's microphone to CABLE Output.",
  "不要和其他语音工具使用同一个快捷键。":
    "Do not use the same shortcut as another voice tool.",
  "Typeless 的「语音输入」快捷键要与第 3 步一致。":
    "Typeless's “Voice Input” shortcut must match the one selected in step 3.",
  "Typeless 使用点按触发，无线麦会自动把遥控器按键转换成点按。":
    "Typeless uses tap-to-talk; SayAll converts the remote's voice button into two taps automatically.",
  "多个语音工具不要设同一个快捷键。":
    "Do not assign the same shortcut to multiple voice tools.",
  "完成语音工具内设置": "Finish setting up the voice tool",
  "完成语音工具内语音输入设置": "Finish setting up voice input in the voice tool",
  "{name}按住说话快捷键需要与已设置的语音快捷键一致，且不能被其他应用使用":
    "{name}'s hold-to-talk shortcut must match the selected voice shortcut and must not be used by other apps",
  "**快捷键一致**：Vokie 的语音快捷键要与第 3 步一致":
    "**Same shortcut**: Vokie's voice shortcut must match the one selected in step 3",
  "**设置麦克风**：在 Vokie 里选 **CABLE Output**":
    "**Set the microphone**: select **CABLE Output** in Vokie",
  "**按住说话**：Vokie 保持按住说话":
    "**Hold to talk**: keep Vokie in hold-to-talk mode",
  "**快捷键一致**：将 Typeless 的「语音输入」快捷键改为与第 3 步一致":
    "**Same shortcut**: change Typeless's “Voice Input” shortcut to match the one selected in step 3",
  "**设置麦克风**：在 Typeless 里选 **CABLE Output**":
    "**Set the microphone**: select **CABLE Output** in Typeless",
  "**保持运行**：Typeless 运行时才能响应语音键":
    "**Keep it running**: Typeless only responds to the voice button while it is running",
  "**快捷键一致**：语音工具的快捷键要与第 3 步一致":
    "**Same shortcut**: the voice tool's shortcut must match the one selected in step 3",
  "**快捷键一致**：Vokie 的语音快捷键要与第 2 步一致":
    "**Same shortcut**: Vokie's voice shortcut must match the one selected in step 2",
  "**快捷键一致**：将 Typeless 的「语音输入」快捷键改为与第 2 步一致":
    "**Same shortcut**: change Typeless's “Voice Input” shortcut to match the one selected in step 2",
  "**快捷键一致**：语音工具的快捷键要与第 2 步一致":
    "**Same shortcut**: the voice tool's shortcut must match the one selected in step 2",
  "**设置麦克风**：在语音工具里把麦克风选为 **CABLE Output**":
    "**Set the microphone**: select **CABLE Output** as the microphone in your voice tool",
  "**输入法设置**：在输入法设置里打开「全局快捷键」或「全局唤起语音」":
    "**IME settings**: enable “Global hotkey” or “Global voice activation” in the input method settings",
  "睡眠后自动重连": "Reconnects automatically after sleep",
  "正在寻找遥控器": "Looking for the remote",
  "已连接 · 语音已就绪": "Connected · Voice ready",
  "已连接 {count} 台": "{count} connected",
  "当前": "Current",
  "按哪支遥控器（按键或语音），哪支就会成为「当前」设备；「断开」只断这一支，其他遥控器继续工作。":
    "Press a button or the voice key on a remote to make it the Current device. Disconnect only affects that remote; the others keep working.",
  "设备未连接": "No device connected",
  "设备配置会保留。": "Your device settings are kept.",
  "查找设备": "Find device",
  "连接过的设备": "Previously connected devices",
  "这些设备均已连接": "These devices are connected",
  "还没有连接过的设备。连接后会显示在这里。":
    "No previously connected devices. New devices will appear here.",
  "系统名称未知": "System name unknown",
  "立即重新连接": "Reconnect now",

} as Record<string, string>;

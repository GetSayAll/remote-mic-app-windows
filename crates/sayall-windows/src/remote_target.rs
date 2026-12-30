//! 「应用正在用的遥控器」的单一来源（2026-10-13 现场；2026-12-24 多遥控器）。
//!
//! 现场：同一台电脑上同时有两支同型号遥控器在线时，链路**拒绝盲选**——
//! Raw Input 枚举到多个候选直接判失败（`DevicePathError::Ambiguous`）。
//! 结果是普通按键全断、界面没有任何解释；用户以为是自己刚更新的版本坏了
//! （2026-10-13 报障原话）。
//!
//! 但应用**自己明确知道**正在用哪一支（BLE 会话持有的 `BluetoothLEDevice`），
//! 所以歧义是可消解的：把它的蓝牙地址发布给消费者——
//! 1. 进程内：Raw Input 绑定与审计按地址过滤候选（[`matches_address`]）；
//! 2. 进程外：D2 意图管道把目标地址发给 SayAllService（见 `d2_binding`）；
//!    [`TARGET_FILE_NAME`] 保留给本机诊断/开发工具读取。
//!
//! 多遥控器（2026-12-24，对齐 Mac 同时连接多只小米遥控器）：
//! - `addresses` = 已连接/在用的全部遥控器地址（Raw Input、语音优先按集合匹配）；
//! - `active` = 当前活动设备（最近按键/语音操作的那支；界面跟随、D2/助手目标）；
//! - 目标文件升 `version=2`（`active=` + 多行 `address=`），`version=1` 仍可解析。
//!
//! 隐私：地址**不进日志**（日志只记"有没有值"与结果），文件落在
//! `%LOCALAPPDATA%\SayAll\`，不进仓库、不进用户可见文案、不进诊断摘要。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

/// 目标文件：与桥接描述文件同目录（`%LOCALAPPDATA%\SayAll`）。
pub const TARGET_FILE_NAME: &str = "rc003-target.ini";

#[derive(Debug, Default)]
struct TargetState {
    /// 当前活动设备（最近连接/按键/语音操作的那支）。
    active: Option<u64>,
    /// 已连接/在用的全部遥控器地址（Raw Input 过滤与报告接受、语音优先排除）。
    addresses: BTreeSet<u64>,
}

static TARGET_STATE: Mutex<TargetState> = Mutex::new(TargetState {
    active: None,
    addresses: BTreeSet::new(),
});
/// 最近一次发布的时间（Unix ms）：会话切换时判定“预期刚变”。
static TARGET_UPDATED_MS: AtomicU64 = AtomicU64::new(0);

fn lock() -> MutexGuard<'static, TargetState> {
    TARGET_STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn normalize(address: Option<u64>) -> Option<u64> {
    address
        .filter(|value| *value != 0)
        .map(|value| value & 0xFFFF_FFFF_FFFF)
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_millis() as u64)
        .unwrap_or(0)
}

/// 活动设备切换后让键位方案覆盖层按新设备的基础映射重算（异步：调用方可能
/// 仍持有其它锁）。未注入私有键位方案组件时零开销。
fn schedule_profile_overlay_refresh() {
    if !crate::button_profiles::is_button_profile_host_available() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("sayall-profile-overlay".to_owned())
        .spawn(|| crate::button_profiles::refresh_button_profile_overlay());
}

/// 发布/清除「正在用的遥控器」（旧单设备语义）：`Some` = 活动设备 = 唯一地址；
/// `None` = 清空。多设备路径请用 [`set_active`] / [`add_connected`] /
/// [`remove_connected`]。
pub fn set(address: Option<u64>) {
    let next = normalize(address);
    let mut state = lock();
    // 旧行为：每次调用都记录发布时间（会话切换窗口判据）。
    TARGET_UPDATED_MS.store(now_ms(), Ordering::Relaxed);
    let changed = state.active != next
        || state.addresses.len() != usize::from(next.is_some())
        || next.is_some_and(|value| !state.addresses.contains(&value));
    if !changed {
        return;
    }
    let active_changed = state.active != next;
    state.active = next;
    state.addresses.clear();
    if let Some(value) = next {
        state.addresses.insert(value);
    }
    announce_and_persist(
        &state,
        if next.is_some() {
            "published"
        } else {
            "cleared"
        },
    );
    drop(state);
    if active_changed {
        schedule_profile_overlay_refresh();
    }
}

/// 切换当前活动设备（按键/语音操作自动切换时调用）。不移除其他已连接地址。
/// `Some(address)` 不在集合里时补进集合；`None` = 暂无活动设备（保留集合）。
pub fn set_active(address: Option<u64>) {
    let next = normalize(address);
    let mut state = lock();
    let active_changed = state.active != next;
    let mut changed = active_changed;
    if let Some(value) = next {
        if state.addresses.insert(value) {
            changed = true;
        }
    }
    if !changed {
        return;
    }
    state.active = next;
    announce_and_persist(&state, "active");
    drop(state);
    if active_changed {
        schedule_profile_overlay_refresh();
    }
}

/// 会话就绪/用户选择连接：把地址加入「已连接」集合（多设备并存）。
pub fn add_connected(address: u64) {
    let Some(value) = normalize(Some(address)) else {
        return;
    };
    let mut state = lock();
    if !state.addresses.insert(value) {
        return;
    }
    announce_and_persist(&state, "connected");
}

/// 设备被显式移除（断开且不再使用）：从集合移除；若它正是活动设备则清空活动。
pub fn remove_connected(address: u64) {
    let Some(value) = normalize(Some(address)) else {
        return;
    };
    let mut state = lock();
    let removed = state.addresses.remove(&value);
    let cleared_active = state.active == Some(value);
    if cleared_active {
        state.active = None;
    }
    if !removed && !cleared_active {
        return;
    }
    announce_and_persist(&state, "disconnected");
    drop(state);
    if cleared_active {
        schedule_profile_overlay_refresh();
    }
}

/// 已连接/在用的全部遥控器地址（升序）。空 = 尚未连接任何一支（沿用旧行为）。
pub fn addresses() -> Vec<u64> {
    lock().addresses.iter().copied().collect()
}

/// 地址 token（12 位十六进制）是否仍属于已连接设备集合。
/// ETW 派发用它拦住“应用里已断开、但系统 HOGP 链路还在发键”的旧设备。
pub fn is_connected_token(token: &str) -> bool {
    let text = token.trim();
    if text.len() != 12 || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return false;
    }
    u64::from_str_radix(text, 16)
        .ok()
        .is_some_and(|address| lock().addresses.contains(&address))
}

/// 文本（设备路径 / 设备实例 id）是否属于**任一**已连接/在用遥控器。
pub fn matches_any(text: &str) -> bool {
    lock()
        .addresses
        .iter()
        .any(|address| matches_address(text, *address))
}

/// 多遥控器（2026-12-24）：文本命中的设备 token（BLE 地址 12 位十六进制）；
/// 未命中返回 None。供 Raw Input 给按键边沿打设备标识（手势按设备隔离）。
pub fn match_token(text: &str) -> Option<String> {
    lock()
        .addresses
        .iter()
        .find(|address| matches_address(text, **address))
        .map(|address| address_token(*address))
}

/// 多遥控器（2026-12-24，对齐 Mac「操作实体遥控器时页面自动切到对应设备」）：
/// 报文/报道路径命中集合里的某一支 ⇒ 把它切为当前活动设备。返回命中的地址；
/// 没命中或未变化时返回当前活动（或 None）。
pub fn activate_matching(text: &str) -> Option<u64> {
    let mut state = lock();
    let matched = state
        .addresses
        .iter()
        .copied()
        .find(|address| matches_address(text, *address))?;
    if state.active == Some(matched) {
        return Some(matched);
    }
    state.active = Some(matched);
    announce_and_persist(&state, "active");
    drop(state);
    schedule_profile_overlay_refresh();
    Some(matched)
}

/// 诊断日志（与其它平台模块同一个载体；非 Windows 上没有该载体，直接丢弃）。
fn note(message: String) {
    #[cfg(windows)]
    crate::ble::gatt_note(message);
    #[cfg(not(windows))]
    let _ = message;
}

fn announce_and_persist(state: &TargetState, action: &str) {
    TARGET_UPDATED_MS.store(now_ms(), Ordering::Relaxed);
    // 只记"有没有值"与操作——地址本身是设备身份，不进日志（LOGGING.md 隐私红线）。
    note(format!(
        "remote_target action={action} source=ble_session addresses={} active={}",
        state.addresses.len(),
        state.active.is_some()
    ));
    match write_file(state) {
        Ok(()) => {}
        Err(error) => note(format!(
            "remote_target action=write phase=completed terminal_result=failed reason={error}"
        )),
    }
}

/// 预期地址是否在最近 `window` 内刚发布（会话切换窗口）。
pub fn updated_recently(window: std::time::Duration) -> bool {
    let updated = TARGET_UPDATED_MS.load(Ordering::Relaxed);
    if updated == 0 {
        return false;
    }
    now_ms().saturating_sub(updated) <= window.as_millis() as u64
}

/// 当前活动设备（`None` = 未知/无活动设备）。
pub fn get() -> Option<u64> {
    lock().active
}

/// 地址的 12 位十六进制小写形态——与 Raw Input 设备路径里的写法一致
/// （`…_dev_vid&012717_pid&32b8_rev&00a4_c05d39c2d9db#…`）。
pub fn address_token(address: u64) -> String {
    format!("{address:012x}")
}

/// 文本（设备路径 / 设备实例 id）是否属于这支遥控器。不区分大小写：
/// Raw Input 路径是小写、注册表实例 id 是大写。
pub fn matches_address(text: &str, address: u64) -> bool {
    text.to_ascii_lowercase().contains(&address_token(address))
}

/// 目标文件的解析结果（v1/v2 统一形态）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TargetFile {
    pub active: Option<u64>,
    pub addresses: Vec<u64>,
}

/// 目标文件正文（`version=2`，助手侧解析同源；`version` 变化时两边都要改）。
/// 兼容旧调用方：单地址 → active = 该地址 + 一条 address。
pub fn file_body(address: u64) -> String {
    format!(
        "version=2\nactive={}\naddress={}\n",
        address_token(address),
        address_token(address)
    )
}

fn state_file_body(state: &TargetState) -> String {
    let mut body = String::from("version=2\n");
    if let Some(active) = state.active {
        body.push_str(&format!("active={}\n", address_token(active)));
    }
    for address in &state.addresses {
        body.push_str(&format!("address={}\n", address_token(*address)));
    }
    body
}

fn parse_address(value: &str) -> Option<u64> {
    let value = value.trim().to_ascii_lowercase();
    if value.len() != 12 || !value.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    u64::from_str_radix(&value, 16).ok()
}

/// 解析目标文件正文：`version=1`（单 `address=`）与 `version=2`（`active=` +
/// 多行 `address=`）。任何一段坏值一律 `None`，不猜——旧版本或半截文件都不该
/// 把过滤条件带歪。
pub fn parse_target_file(text: &str) -> Option<TargetFile> {
    let mut version: Option<u32> = None;
    let mut active: Option<u64> = None;
    let mut addresses: Vec<u64> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(value) = line.strip_prefix("version=") {
            version = value.trim().parse::<u32>().ok();
        } else if let Some(value) = line.strip_prefix("active=") {
            let address = parse_address(value)?;
            active = (address != 0).then_some(address);
        } else if let Some(value) = line.strip_prefix("address=") {
            let address = parse_address(value)?;
            if address == 0 {
                return None;
            }
            if !addresses.contains(&address) {
                addresses.push(address);
            }
        }
    }
    match version {
        Some(1) => {
            // v1 严格：必须有一条有效 address（旧行为）。
            let address = addresses.first().copied()?;
            Some(TargetFile {
                active: Some(address),
                addresses: vec![address],
            })
        }
        Some(2) => {
            // v2：active 与 address 至少一项有效；active 缺失/零值时取第一台，
            // 不猜"活跃"——只作为兼容读取方的兜底目标。
            if active.is_none() && addresses.is_empty() {
                return None;
            }
            let active = active.or_else(|| addresses.first().copied());
            Some(TargetFile { active, addresses })
        }
        _ => None,
    }
}

/// 解析目标文件正文（旧调用方形态）：返回活动地址（v1 = 唯一地址）。
pub fn parse_file_body(text: &str) -> Option<u64> {
    let file = parse_target_file(text)?;
    file.active.or_else(|| file.addresses.first().copied())
}

/// 从磁盘读目标（测试与排查用；运行期进程内直接读 [`get`]）。
pub fn read_file(path: &Path) -> Option<u64> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| parse_file_body(&text))
}

/// 从磁盘读目标文件（多地址形态）。
pub fn read_target_file(path: &Path) -> Option<TargetFile> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| parse_target_file(&text))
}

pub fn target_file_path() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| {
        let home = std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".to_string());
        format!("{home}\\AppData\\Local")
    });
    PathBuf::from(base).join("SayAll").join(TARGET_FILE_NAME)
}

/// 测试专用：把目标文件重定向到临时路径，绝不覆盖本机真实的
/// `%LOCALAPPDATA%\SayAll\rc003-target.ini`（真实文件供助手/看门狗读取）。
#[cfg(test)]
static TEST_FILE_PATH: Mutex<Option<PathBuf>> = Mutex::new(None);

fn write_target_path() -> PathBuf {
    #[cfg(test)]
    {
        if let Some(path) = TEST_FILE_PATH
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
        {
            return path;
        }
    }
    target_file_path()
}

/// 写目标文件；没有任何地址与活动设备时删除（未知 = 没有过滤条件）。
fn write_file(state: &TargetState) -> Result<(), String> {
    let path = write_target_path();
    if state.addresses.is_empty() && state.active.is_none() {
        match std::fs::remove_file(&path) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(format!("remove_failed:{error}")),
        }
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("mkdir_failed:{error}"))?;
    }
    std::fs::write(&path, state_file_body(state)).map_err(|error| format!("write_failed:{error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex as TestMutex;

    /// 全局状态测试串行化（纯函数测试不取这把锁，互不影响）。
    static STATE_TEST_LOCK: TestMutex<()> = TestMutex::new(());

    /// 路径匹配：Raw Input 路径小写、注册表实例 id 大写，两种都要命中；别的地址不命中。
    #[test]
    fn address_matching_is_case_insensitive_and_exact() {
        let address = 0x00C0_5D39_C2D9_DB;
        assert_eq!(address_token(address), "c05d39c2d9db");
        let raw_input_path = r"\\?\hid#{00001812-0000-1000-8000-00805f9b34fb}_dev_vid&012717_pid&32b8_rev&00a4_c05d39c2d9db#a&29fe826e&1&0000#{884b96c3-56ef-11d1-bc8c-00a0c91405dd}";
        assert!(matches_address(raw_input_path, address));
        let registry_instance = r"BTHLEDevice\{00001812-0000-1000-8000-00805F9B34FB}_DEV_VID&012717_PID&32B8_REV&00A4_C05D39C2D9DB\9&220DF34&1&0055";
        assert!(matches_address(registry_instance, address));
        // 另一支同型号遥控器：不命中（这正是 2026-10-13 现场的两支）。
        let other = r"BTHLEDevice\{00001812-0000-1000-8000-00805F9B34FB}_DEV_VID&012717_PID&32B8_REV&00A4_E85540B1B76B\9&2E2B90C9&1&0055";
        assert!(!matches_address(other, address));
    }

    /// 文件正文往返 + 只认有效形态；坏值（半截、0、缺 version）一律 `None`。
    /// 2026-12-24 起 v2 是当前写出版本（active + 多 address），v1 仍可解析。
    #[test]
    fn target_file_round_trip_and_rejects_bad_values() {
        let address = 0x00C0_5D39_C2D9_DB;
        let second = 0x00E8_5540_B1B7_6B;
        assert_eq!(parse_file_body(&file_body(address)), Some(address));
        assert_eq!(parse_file_body(""), None);
        assert_eq!(parse_file_body("address=c05d39c2d9db\n"), None); // 缺 version
        assert_eq!(parse_file_body("version=1\naddress=000000000000\n"), None);
        assert_eq!(parse_file_body("version=1\naddress=zz\n"), None);
        // 允许大小写混写（助手侧可能被手工改过）。
        assert_eq!(
            parse_file_body("version=1\naddress=C05D39C2D9DB\n"),
            Some(address)
        );
        // v2 多地址往返：active 与集合都保留。
        let multi = "version=2\nactive=c05d39c2d9db\naddress=e85540b1b76b\naddress=c05d39c2d9db\n";
        let parsed = parse_target_file(multi).unwrap();
        assert_eq!(parsed.active, Some(address));
        assert_eq!(parsed.addresses, vec![second, address]);
        assert_eq!(parse_file_body(multi), Some(address));
        // v2 active 为零值 = 无活动设备，回退第一台地址。
        let no_active = "version=2\nactive=000000000000\naddress=e85540b1b76b\n";
        let parsed = parse_target_file(no_active).unwrap();
        assert_eq!(parsed.active, Some(second));
        // v2 空内容 / 坏地址一律 None。
        assert_eq!(parse_target_file("version=2\n"), None);
        assert_eq!(parse_target_file("version=2\naddress=zz\n"), None);
        assert_eq!(parse_target_file("version=3\naddress=c05d39c2d9db\n"), None);
    }

    /// 多遥控器状态：add/set_active/remove 与集合、活动设备、matches_any 的语义。
    #[test]
    fn multi_address_state_tracks_active_and_connected_set() {
        let _guard = STATE_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let first = 0x0000_1111_2222_3333u64;
        let second = 0x0000_4444_5555_6666u64;
        let path = format!("_dev_vid&012717_pid&32b8_rev&00a4_{}", address_token(first));
        let other_path = format!(
            "_dev_vid&012717_pid&32b8_rev&00a4_{}",
            address_token(second)
        );
        let base =
            std::env::temp_dir().join(format!("sayall-remote-target-test-{}", std::process::id()));
        let file = base.join("rc003-target.ini");
        *TEST_FILE_PATH.lock().unwrap_or_else(|p| p.into_inner()) = Some(file.clone());

        set(None);
        assert!(addresses().is_empty());
        assert_eq!(get(), None);
        assert!(!matches_any(&path));
        assert!(read_target_file(&file).is_none(), "清空后目标文件应删除");

        add_connected(first);
        add_connected(second);
        assert_eq!(addresses(), vec![first, second]);
        assert!(is_connected_token(&address_token(first)));
        assert!(is_connected_token(&format!(
            "  {}  ",
            address_token(first).to_ascii_uppercase()
        )));
        assert!(!is_connected_token("not-a-token"));
        assert!(!is_connected_token("ffffffffffff"));
        assert!(matches_any(&path));
        assert!(matches_any(&other_path));
        assert_eq!(get(), None, "加入集合不等于自动成为活动设备");
        let written = read_target_file(&file).expect("加入集合后写出 v2 目标文件");
        assert_eq!(written.addresses, vec![first, second]);

        // 操作哪支切哪支：报文路径命中集合里的设备即成为活动设备。
        assert_eq!(
            activate_matching(&other_path),
            Some(second),
            "命中的设备自动成为活动设备"
        );
        assert_eq!(get(), Some(second));
        assert_eq!(
            activate_matching("_dev_vid&012717_pid&32b8_rev&00a4_ffffffffffff"),
            None,
            "未命中的路径不改活动设备"
        );
        assert_eq!(get(), Some(second));

        set_active(Some(first));
        assert_eq!(get(), Some(first));
        set_active(Some(second));
        assert_eq!(get(), Some(second));
        assert_eq!(
            addresses(),
            vec![first, second],
            "切换活动设备不移除已连接地址"
        );
        assert_eq!(
            read_target_file(&file).unwrap().active,
            Some(second),
            "活动设备写入目标文件"
        );

        remove_connected(second);
        assert_eq!(get(), None, "移除活动设备后清空活动态");
        assert_eq!(addresses(), vec![first]);
        assert!(!is_connected_token(&address_token(second)));
        assert!(!matches_any(&other_path));
        assert!(matches_any(&path));

        // 旧单设备 set(Some) 仍把集合收窄为唯一地址。
        set_active(Some(second));
        set(Some(first));
        assert_eq!(get(), Some(first));
        assert_eq!(addresses(), vec![first]);
        set(None);
        assert!(addresses().is_empty());
        assert!(read_target_file(&file).is_none());

        *TEST_FILE_PATH.lock().unwrap_or_else(|p| p.into_inner()) = None;
        let _ = std::fs::remove_dir_all(&base);
    }
}

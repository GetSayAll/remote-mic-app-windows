//! 「回眸」文字记录的纯逻辑。
//!
//! 本模块不依赖 Windows、Tauri 或 WebView：记录 schema、应用键、连续差异、
//! 7 天窗口和日文件排序都在这里，平台层只负责读取目标输入框和落盘。

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;

/// 单条记录 schema 版本。
pub const TRANSCRIPT_SCHEMA_VERSION: u32 = 1;
/// 日文件格式版本。
pub const TRANSCRIPT_FORMAT_VERSION: u32 = 1;
/// 捕获方法版本（与 Mac 的 `captureMethodVersion` 对齐）。
pub const CAPTURE_METHOD_VERSION: u32 = 1;
/// 单条记录文字上限（与 Mac 一致）。
pub const MAX_TRANSCRIPT_CHARS: usize = 8_000;
/// 单个日文件记录上限。
pub const MAX_RECORDS_PER_DAY: usize = 2_000;
/// 整个归档的读取上限，防止异常目录把页面撑爆。
pub const MAX_RECORDS_TOTAL: usize = 10_000;
/// 全部应用视图的最近窗口：7 天。
pub const RECENT_WINDOW_MS: i64 = 7 * 24 * 60 * 60 * 1_000;

/// 语音来源。实体遥控器与手机遥控共用本机转写链路，但来源必须可区分；
/// 保留 `unknown` 便于旧数据/未来来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranscriptSource {
    BluetoothRemote,
    /// iOS App 或微信小程序经手机遥控通道送来的语音。
    PhoneRemote,
    Unknown,
}

impl Default for TranscriptSource {
    fn default() -> Self {
        Self::Unknown
    }
}

impl TranscriptSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::BluetoothRemote => "bluetooth_remote",
            Self::PhoneRemote => "phone_remote",
            Self::Unknown => "unknown",
        }
    }
}

/// 一条「回眸」记录。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptRecord {
    pub schema_version: u32,
    pub id: String,
    pub session_id: String,
    pub started_at_ms: i64,
    pub ended_at_ms: i64,
    pub local_date_key: String,
    pub utc_offset_minutes: i32,
    pub application_key: String,
    pub application_name: String,
    #[serde(default)]
    pub source: TranscriptSource,
    pub original_transcript: String,
    pub capture_method_version: u32,
}

impl TranscriptRecord {
    /// 校验记录是否可写入/可展示。失败只返回稳定原因，不返回文字内容。
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.schema_version != TRANSCRIPT_SCHEMA_VERSION {
            return Err("unsupported_schema");
        }
        if self.id.trim().is_empty() || self.session_id.trim().is_empty() {
            return Err("missing_id");
        }
        if !is_safe_application_key(&self.application_key) {
            return Err("invalid_application_key");
        }
        if !is_local_date_key(&self.local_date_key) {
            return Err("invalid_local_date_key");
        }
        if self.application_name.trim().is_empty() {
            return Err("missing_application_name");
        }
        if self.ended_at_ms < self.started_at_ms {
            return Err("invalid_time_range");
        }
        if self.original_transcript.trim().is_empty() {
            return Err("empty_transcript");
        }
        if self.original_transcript.chars().count() > MAX_TRANSCRIPT_CHARS {
            return Err("transcript_too_long");
        }
        if self.capture_method_version == 0 {
            return Err("invalid_capture_method");
        }
        Ok(())
    }
}

/// 一个应用某一天的日文件。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptDayFile {
    pub format_version: u32,
    pub application_key: String,
    pub application_name: String,
    pub local_date_key: String,
    #[serde(default)]
    pub records: Vec<TranscriptRecord>,
}

impl TranscriptDayFile {
    pub fn new(application_key: String, application_name: String, local_date_key: String) -> Self {
        Self {
            format_version: TRANSCRIPT_FORMAT_VERSION,
            application_key,
            application_name,
            local_date_key,
            records: Vec::new(),
        }
    }

    pub fn validate_header(&self) -> Result<(), &'static str> {
        if self.format_version != TRANSCRIPT_FORMAT_VERSION {
            return Err("unsupported_format");
        }
        if !is_safe_application_key(&self.application_key) {
            return Err("invalid_application_key");
        }
        if !is_local_date_key(&self.local_date_key) {
            return Err("invalid_local_date_key");
        }
        Ok(())
    }

    /// 追加记录；重复 id 幂等，超过日上限返回错误。写完调用 `sort_newest_first`。
    pub fn push(&mut self, record: TranscriptRecord) -> Result<(), &'static str> {
        record.validate()?;
        if self.records.iter().any(|existing| existing.id == record.id) {
            return Ok(());
        }
        if self.records.len() >= MAX_RECORDS_PER_DAY {
            return Err("day_limit_reached");
        }
        self.records.push(record);
        Ok(())
    }

    pub fn sort_newest_first(&mut self) {
        self.records.sort_by(|left, right| {
            right
                .ended_at_ms
                .cmp(&left.ended_at_ms)
                .then_with(|| right.id.cmp(&left.id))
        });
    }
}

/// 一次连续文字变化。字符下标，不是字节。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptTextChange {
    pub old_start: usize,
    pub old_end: usize,
    pub new_start: usize,
    pub new_end: usize,
    pub new_text: String,
}

/// 计算原文到新文的单一连续差异。
///
/// 规则：
/// - 只接受**纯新增**（原文被保留，只有中间插入了一段）。这比 Mac 的选区路径保守；
///   没有选区时不能用它猜测“替换”是否来自语音。
/// - 如果前后缀之外还有多处改动，返回 `None`。
/// - 新文字长度超过上限返回 `None`。
/// 语音期间的新增文字判定。纯插入沿用严格规则；另外接受两种已被真机日志证实的替换：
/// 1. 语音开始时整个输入框已选中，语音输入替换选区；
/// 2. 没有选区但整个输入框被替换（例如输入框自带的占位/初始文字被第一段语音覆盖）。
///
/// 替换场景只返回新的输入框文字，不返回、也不落盘任何旧文字。
/// 聊天输入框的空态占位文案。UIA 的 TextPattern 会把占位文字当成正文返回；
/// 捕获层用它区分“发送后清空”与真实听写，避免把「发送消息...」保存成记录。
const PLACEHOLDER_TEXTS: &[&str] = &[
    "发送消息",
    "输入消息",
    "输入你的消息",
    "说点什么",
    "问任何问题",
    "有什么可以帮",
    "有什么可以帮你",
    "sendamessage",
    "sendmessage",
    "typeamessage",
    "typeyourmessage",
    "messagechatgpt",
    "messageclaude",
    "askanything",
    "askaquestion",
    "writeamessage",
];

/// 判断 UIA 读到的文字是否只是输入框的空态占位（忽略空白、大小写、省略号和句末标点）。
pub fn is_placeholder_text(value: &str) -> bool {
    let normalized: String = value
        .chars()
        .filter(|character| !character.is_whitespace())
        .map(|character| if character == '…' { '.' } else { character })
        .collect();
    let trimmed = normalized.trim_end_matches(|character| {
        matches!(character, '.' | '。' | '!' | '！' | '?' | '？' | ':' | '：')
    });
    if trimmed.is_empty() {
        return false;
    }
    let lowered = trimmed.to_lowercase();
    PLACEHOLDER_TEXTS
        .iter()
        .any(|placeholder| lowered == *placeholder)
}

pub fn continuous_insertion_with_selection(
    original: &str,
    updated: &str,
    selection: Option<&str>,
) -> Option<TranscriptTextChange> {
    let shape = text_change_shape(original, updated)?;
    if shape.removed_chars == 0 {
        return continuous_insertion(original, updated);
    }
    let original_chars: Vec<char> = original.chars().collect();

    if let Some(selection) = selection.filter(|value| !value.is_empty()) {
        let selection_chars: Vec<char> = selection.chars().collect();
        if selection_chars.len() == original_chars.len() && selection_chars == original_chars {
            return whole_replacement(original, updated);
        }
        // 局部选区的偏移无法从 UIA 可靠取得；只接受整个输入框被选中的替换。
        return None;
    }

    if shape.prefix_chars == 0
        && shape.suffix_chars == 0
        && shape.removed_chars == original_chars.len()
    {
        return whole_replacement(original, updated);
    }
    None
}

fn whole_replacement(original: &str, updated: &str) -> Option<TranscriptTextChange> {
    let new_chars = updated.chars().count();
    if new_chars == 0 || new_chars > MAX_TRANSCRIPT_CHARS {
        return None;
    }
    Some(TranscriptTextChange {
        old_start: 0,
        old_end: original.chars().count(),
        new_start: 0,
        new_end: new_chars,
        new_text: updated.to_owned(),
    })
}

pub fn continuous_insertion(original: &str, updated: &str) -> Option<TranscriptTextChange> {
    let shape = text_change_shape(original, updated)?;
    let original_chars: Vec<char> = original.chars().collect();
    let updated_chars: Vec<char> = updated.chars().collect();
    let old_start = shape.prefix_chars;
    let old_end = original_chars.len() - shape.suffix_chars;
    let new_start = shape.prefix_chars;
    let new_end = updated_chars.len() - shape.suffix_chars;
    if old_start != old_end {
        // 原文被删掉或被替换：没有选区证据时拒绝。
        return None;
    }
    if new_end <= new_start {
        return None;
    }
    let new_text: String = updated_chars[new_start..new_end].iter().collect();
    if new_text.chars().count() > MAX_TRANSCRIPT_CHARS {
        return None;
    }
    Some(TranscriptTextChange {
        old_start,
        old_end,
        new_start,
        new_end,
        new_text,
    })
}

/// 只描述文本差异的结构，不携带文本内容；供捕获线程写脱敏诊断日志。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextChangeShape {
    pub prefix_chars: usize,
    pub suffix_chars: usize,
    pub removed_chars: usize,
    pub inserted_chars: usize,
}

pub fn text_change_shape(original: &str, updated: &str) -> Option<TextChangeShape> {
    if original == updated {
        return None;
    }
    let original_chars: Vec<char> = original.chars().collect();
    let updated_chars: Vec<char> = updated.chars().collect();
    let mut prefix = 0usize;
    while prefix < original_chars.len()
        && prefix < updated_chars.len()
        && original_chars[prefix] == updated_chars[prefix]
    {
        prefix += 1;
    }
    let mut suffix = 0usize;
    while suffix < original_chars.len().saturating_sub(prefix)
        && suffix < updated_chars.len().saturating_sub(prefix)
        && original_chars[original_chars.len() - 1 - suffix]
            == updated_chars[updated_chars.len() - 1 - suffix]
    {
        suffix += 1;
    }
    Some(TextChangeShape {
        prefix_chars: prefix,
        suffix_chars: suffix,
        removed_chars: original_chars.len().saturating_sub(prefix + suffix),
        inserted_chars: updated_chars.len().saturating_sub(prefix + suffix),
    })
}

/// 生成安全的应用键：显示名清洗 + 稳定哈希。
///
/// `identity` 可以是 AUMID 或可执行文件路径；只用于哈希，不落盘、不写日志。
pub fn application_key(identity: &str, application_name: &str) -> String {
    let source = if identity.trim().is_empty() {
        application_name
    } else {
        identity
    };
    format!(
        "{}-{:016x}",
        application_key_prefix(application_name),
        stable_hash(source)
    )
}

/// 应用键的显示名前缀（仅保留字母数字与 `.` `-` `_`，最长 80 字符）。
fn application_key_prefix(application_name: &str) -> String {
    let mut sanitized = String::new();
    for character in application_name.chars() {
        if character.is_alphanumeric() || matches!(character, '.' | '-' | '_') {
            sanitized.push(character);
        } else {
            sanitized.push('_');
        }
        if sanitized.chars().count() >= 80 {
            break;
        }
    }
    let trimmed = sanitized.trim_matches('_');
    if trimmed.is_empty() {
        "unknown".to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// 应用身份的稳定哈希（16 位小写十六进制），等于 `application_key` 的后缀。
pub fn application_identity_hash(identity: &str) -> String {
    format!("{:016x}", stable_hash(identity))
}

/// 从 `application_key` 取回应用身份哈希；格式不符返回 `None`。
pub fn application_key_identity_hash(application_key: &str) -> Option<&str> {
    let (_, hash) = application_key.rsplit_once('-')?;
    (is_valid_application_identity_hash(hash)).then_some(hash)
}

/// 应用身份哈希固定为 16 位小写十六进制。
pub fn is_valid_application_identity_hash(value: &str) -> bool {
    value.len() == 16
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// 用显示名与已知身份哈希重建 `application_key`（零记录允许应用/导入清洗用）。
pub fn application_key_for_identity_hash(application_name: &str, identity_hash: &str) -> String {
    format!(
        "{}-{}",
        application_key_prefix(application_name),
        identity_hash.to_ascii_lowercase()
    )
}

/// 与 Mac `TranscriptAccessPolicy` 相同的受限应用关键词摘要（加盐 SHA-256）。
///
/// 只存摘要不存明文；匹配方式是规范化后的小写子串匹配。前 7 项与 Mac 完全一致，
/// 后 5 项是 Windows 侧同义标识（中文显示名、企业微信 WeCom 变体），
/// 让微信、企业微信、WorkBuddy、QQ、腾讯系应用在扫描、添加和捕获时都被拒绝。
const EXCLUDED_TRANSCRIPT_IDENTIFIER_SALT: &str =
    "309a5fdfdc0f20fe75f0265bc131bf9832d8720b5fd5ac14b4e58a93eca2065e";
const EXCLUDED_TRANSCRIPT_IDENTIFIER_DIGESTS: &[&str] = &[
    "11e21478a3054895d17d2d2792dab9f7402f5dbdcfa5e675a1fd70c4a36a78df",
    "3b166e838b54f8dba03fe9f74afcc0665e3c844ba3dd447e5779de53c31605a2",
    "0959fc21e75e1de72de7c4c2ee16ac32be59ddb5339eaf3ffc7326d71bd9dfa7",
    "eb6793a22629a1c543e0aa22778615440daafb83ee6445e2a56fbd3c6f96cd58",
    "926f59e0480d1fd23d12a2e21cd314e27bb950801f74e370eeb29b956f0da06d",
    "2c4ce2c1f5ea91252771b9593b04d07a2412110818ea93331180393bd06dd879",
    "db771b3851d6780e39067a7e61c8d955478234138549f7fe04aae9746f3728b6",
    "fac4cd89f78f297338e9b21702ce2957a6fdd680dc41c350ab46f5e4851f605b",
    "a5577f5d65f2f5c564f005de1eb1b8cd45a19f72d1fc71a2dc542e3d103bf33d",
    "d10f690ec4deb64b18f61e4d21fadfb81e2c38c28cd7ad94d6ac2fb973ec0f20",
    "6cd70fff8dff513ff4f4b91d6b4c9155ee565760e68b9d73f0e5853d7b195772",
    "e3a426064f6ce7e5fb59d9b4031c2f002f011fa0436f36485191a2d918ad8a8b",
];
const EXCLUDED_TRANSCRIPT_IDENTIFIER_LENGTHS: &[usize] = &[2, 5, 6, 7, 9];

/// 规范化后的小写标识符是否命中受限关键词。
///
/// 空标识符与 Mac 一致按受限处理，调用方聚合多个候选时应先跳过空串。
pub fn is_excluded_transcript_identifier(identifier: &str) -> bool {
    let normalized = identifier.trim().to_lowercase();
    if normalized.is_empty() {
        return true;
    }
    let characters: Vec<char> = normalized.chars().collect();
    for length in EXCLUDED_TRANSCRIPT_IDENTIFIER_LENGTHS {
        if *length > characters.len() {
            continue;
        }
        for start in 0..=characters.len() - length {
            let candidate: String = characters[start..start + *length].iter().collect();
            if EXCLUDED_TRANSCRIPT_IDENTIFIER_DIGESTS
                .contains(&excluded_identifier_digest(&candidate).as_str())
            {
                return true;
            }
        }
    }
    false
}

/// 任意非空标识符命中受限关键词。
pub fn has_excluded_transcript_identifier<'a>(
    identifiers: impl IntoIterator<Item = &'a str>,
) -> bool {
    identifiers
        .into_iter()
        .map(str::trim)
        .filter(|identifier| !identifier.is_empty())
        .any(is_excluded_transcript_identifier)
}

/// 允许列表条目对应的应用（显示名 / 应用键前缀 / AUMID）是否受限。
pub fn is_excluded_transcript_application(
    name: &str,
    application_key: &str,
    aumid: Option<&str>,
) -> bool {
    let key_prefix = application_key_identity_hash(application_key)
        .and_then(|_| application_key.rsplit_once('-').map(|(prefix, _)| prefix))
        .unwrap_or(application_key);
    let mut identifiers = vec![name, key_prefix];
    if let Some(aumid) = aumid {
        identifiers.push(aumid);
    }
    has_excluded_transcript_identifier(identifiers)
}

fn excluded_identifier_digest(value: &str) -> String {
    use std::fmt::Write as _;
    let digest =
        Sha256::digest(format!("{EXCLUDED_TRANSCRIPT_IDENTIFIER_SALT}:{value}").as_bytes());
    let mut hex = String::with_capacity(64);
    for byte in digest {
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

/// 一个用户显式允许保存回眸历史的应用。
///
/// Windows 没有 bundle identifier：`identity_hash` 是 `application_key` 尾部的
/// 稳定身份哈希（`application_key_identity_hash`），与捕获时的应用身份严格对应；
/// `name` 用于该应用还没有记录时在允许列表里显示；`application_key` 用于图标缓存
/// 命名（允许但零记录时也要有稳定缓存键）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct AllowedTranscriptApplication {
    pub identity_hash: String,
    pub name: String,
    pub application_key: String,
    /// 同一 App 的其他候选身份哈希（exe 路径 / AUMID / 运行中进程路径），
    /// 总包含 `identity_hash`；用于兼容历史归档键与窗口 AUMID 匹配。
    pub identity_hashes: Vec<String>,
    /// AppsFolder 的窗口/进程 AUMID（可选；经典桌面应用靠窗口 AUMID 兜底匹配）。
    pub aumid: Option<String>,
}

impl AllowedTranscriptApplication {
    /// 该 App 的全部候选身份哈希（主身份 + 别名，去重由清洗保证）。
    pub fn all_identity_hashes(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.identity_hash.as_str())
            .chain(self.identity_hashes.iter().map(String::as_str))
    }

    pub fn matches_identity_hash(&self, hash: &str) -> bool {
        self.identity_hash == hash || self.identity_hashes.iter().any(|value| value == hash)
    }

    pub fn matches_aumid(&self, aumid: &str) -> bool {
        self.aumid
            .as_deref()
            .is_some_and(|value| value.eq_ignore_ascii_case(aumid.trim()))
    }
}

const MAX_ALLOWED_APPLICATION_NAME_CHARS: usize = 200;
const MAX_ALLOWED_APPLICATIONS: usize = 200;
const MAX_ALLOWED_IDENTITY_HASHES: usize = 32;
const MAX_ALLOWED_AUMID_CHARS: usize = 512;

/// 两个允许列表条目是否指向同一个 App（主身份、任一候选身份或 AUMID 重叠）。
pub fn allowed_transcript_applications_overlap(
    left: &AllowedTranscriptApplication,
    right: &AllowedTranscriptApplication,
) -> bool {
    if left.identity_hash == right.identity_hash {
        return true;
    }
    if left
        .all_identity_hashes()
        .any(|hash| right.matches_identity_hash(hash))
    {
        return true;
    }
    match (left.aumid.as_deref(), right.aumid.as_deref()) {
        (Some(left), Some(right)) => {
            let left = left.trim();
            let right = right.trim();
            !left.is_empty() && left.eq_ignore_ascii_case(right)
        }
        _ => false,
    }
}

/// 合并两个重叠的允许列表条目：保留已有主身份/应用键/显示名，并集候选哈希与 AUMID。
pub fn merge_allowed_transcript_application(
    existing: AllowedTranscriptApplication,
    incoming: AllowedTranscriptApplication,
) -> AllowedTranscriptApplication {
    let primary = existing.identity_hash.clone();
    let mut hashes = std::collections::BTreeSet::new();
    hashes.insert(primary.clone());
    hashes.insert(incoming.identity_hash.trim().to_ascii_lowercase());
    for hash in existing
        .all_identity_hashes()
        .chain(incoming.all_identity_hashes())
    {
        if hashes.len() >= MAX_ALLOWED_IDENTITY_HASHES {
            break;
        }
        let hash = hash.trim().to_ascii_lowercase();
        if is_valid_application_identity_hash(&hash) {
            hashes.insert(hash);
        }
    }
    AllowedTranscriptApplication {
        identity_hash: primary,
        name: if existing.name.trim().is_empty() {
            incoming.name
        } else {
            existing.name
        },
        application_key: existing.application_key,
        identity_hashes: hashes.into_iter().collect(),
        aumid: existing.aumid.or(incoming.aumid),
    }
}

/// 清洗允许列表：丢弃非法条目、合并同一 App 的重复/别名条目并按名称排序
/// （保持跨次读写的确定性）。
pub fn sanitize_allowed_transcript_applications(
    applications: Vec<AllowedTranscriptApplication>,
) -> Vec<AllowedTranscriptApplication> {
    let mut cleaned: Vec<AllowedTranscriptApplication> = Vec::new();
    for mut application in applications {
        let identity_hash = application.identity_hash.trim().to_ascii_lowercase();
        if !is_valid_application_identity_hash(&identity_hash) {
            continue;
        }
        application.identity_hash = identity_hash;
        application.name = application
            .name
            .trim()
            .chars()
            .take(MAX_ALLOWED_APPLICATION_NAME_CHARS)
            .collect();
        if application.name.is_empty() {
            continue;
        }
        let mut hashes = std::collections::BTreeSet::new();
        hashes.insert(application.identity_hash.clone());
        for hash in &application.identity_hashes {
            let hash = hash.trim().to_ascii_lowercase();
            if is_valid_application_identity_hash(&hash)
                && hashes.len() < MAX_ALLOWED_IDENTITY_HASHES
            {
                hashes.insert(hash);
            }
        }
        application.identity_hashes = hashes.into_iter().collect();
        application.aumid = application
            .aumid
            .map(|aumid| aumid.trim().to_owned())
            .filter(|aumid| {
                !aumid.is_empty()
                    && aumid.chars().count() <= MAX_ALLOWED_AUMID_CHARS
                    && !aumid.chars().any(char::is_control)
            });
        if is_excluded_transcript_application(
            &application.name,
            &application.application_key,
            application.aumid.as_deref(),
        ) {
            continue;
        }
        let key_ok = is_safe_application_key(&application.application_key)
            && application_key_identity_hash(&application.application_key)
                == Some(application.identity_hash.as_str());
        if !key_ok {
            application.application_key =
                application_key_for_identity_hash(&application.name, &application.identity_hash);
        }
        let mut merged = application;
        while let Some(index) = cleaned
            .iter()
            .position(|existing| allowed_transcript_applications_overlap(existing, &merged))
        {
            let existing = cleaned.remove(index);
            merged = merge_allowed_transcript_application(existing, merged);
        }
        cleaned.push(merged);
    }
    cleaned.sort_by(|left, right| {
        left.name
            .to_lowercase()
            .cmp(&right.name.to_lowercase())
            .then_with(|| left.identity_hash.cmp(&right.identity_hash))
    });
    cleaned.truncate(MAX_ALLOWED_APPLICATIONS);
    cleaned
}

/// FNV-1a 64 位稳定哈希（跨进程、跨版本一致）。
pub fn stable_hash(value: &str) -> u64 {
    let mut hash: u64 = 14_695_981_039_346_656_037;
    for byte in value.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(1_099_511_628_211);
    }
    hash
}

pub fn is_safe_application_key(value: &str) -> bool {
    !value.is_empty()
        && value != "."
        && value != ".."
        && value
            .chars()
            .all(|character| character.is_alphanumeric() || matches!(character, '.' | '-' | '_'))
}

pub fn is_local_date_key(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[..4].iter().all(u8::is_ascii_digit)
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[8..].iter().all(u8::is_ascii_digit)
        && {
            let year = value[..4].parse::<u32>().unwrap_or(0);
            let month = value[5..7].parse::<u32>().unwrap_or(0);
            let day = value[8..].parse::<u32>().unwrap_or(0);
            year >= 1970 && (1..=12).contains(&month) && (1..=31).contains(&day)
        }
}

/// 全部应用视图的 7 天过滤；指定应用时返回该应用的全部记录。
pub fn visible_records<'a>(
    records: &'a [TranscriptRecord],
    application_key: Option<&str>,
    now_ms: i64,
) -> Vec<&'a TranscriptRecord> {
    let cutoff = now_ms.saturating_sub(RECENT_WINDOW_MS);
    let mut visible: Vec<&TranscriptRecord> = records
        .iter()
        .filter(|record| match application_key {
            Some(key) => record.application_key == key,
            None => record.ended_at_ms >= cutoff,
        })
        .collect();
    visible.sort_by(|left, right| {
        right
            .ended_at_ms
            .cmp(&left.ended_at_ms)
            .then_with(|| right.id.cmp(&left.id))
    });
    visible
}

/// 单个日文件读取上限。正常上限约 `MAX_RECORDS_PER_DAY × MAX_TRANSCRIPT_CHARS`
/// （≈48 MB），留余量取 64 MB；超过即跳过，避免异常文件把读取端内存打满。
pub const MAX_DAY_FILE_BYTES: u64 = 64 * 1024 * 1024;

/// 一次归档读取的结果。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TranscriptArchive {
    /// 全部可展示记录，按结束时间倒序（同一时刻按 id 倒序）。
    pub records: Vec<TranscriptRecord>,
    /// 被跳过的日文件数（读不了 / 解析失败 / 头不匹配 / 过大）。
    pub skipped_files: usize,
    /// 是否因为 `MAX_RECORDS_TOTAL` 截断。
    pub truncated: bool,
}

/// 只读地遍历归档目录：`<root>/<applicationKey>/<YYYY-MM-DD>.json`。
///
/// 与 `src-tauri::transcripts` 的读取规则完全一致（跳过规则、身份校验、排序、
/// 总量上限）。故意不写日志、不删文件：调用方自己决定怎么记。
pub fn read_archive(root: &Path) -> TranscriptArchive {
    read_archive_with_filter(root, None)
}

/// 只读取指定应用身份哈希的归档目录（回眸首屏按允许列表跳过无关历史）。
pub fn read_archive_for_applications(
    root: &Path,
    allowed_identity_hashes: &std::collections::BTreeSet<String>,
) -> TranscriptArchive {
    read_archive_with_filter(root, Some(allowed_identity_hashes))
}

fn read_archive_with_filter(
    root: &Path,
    allowed_identity_hashes: Option<&std::collections::BTreeSet<String>>,
) -> TranscriptArchive {
    let mut archive = TranscriptArchive::default();
    let Ok(directories) = std::fs::read_dir(root) else {
        return archive;
    };
    for directory in directories.flatten() {
        let application_key = directory.file_name().to_string_lossy().to_string();
        if !is_safe_application_key(&application_key)
            || !directory
                .file_type()
                .map(|kind| kind.is_dir())
                .unwrap_or(false)
        {
            continue;
        }
        if let Some(allowed) = allowed_identity_hashes {
            if application_key_identity_hash(&application_key)
                .is_none_or(|hash| !allowed.contains(hash))
            {
                continue;
            }
        }
        let Ok(files) = std::fs::read_dir(directory.path()) else {
            archive.skipped_files += 1;
            continue;
        };
        for file in files.flatten() {
            let path = file.path();
            if path.extension().and_then(|value| value.to_str()) != Some("json") {
                continue;
            }
            let Some(local_date_key) = path.file_stem().and_then(|value| value.to_str()) else {
                archive.skipped_files += 1;
                continue;
            };
            if !is_local_date_key(local_date_key) {
                continue;
            }
            if !file.file_type().map(|kind| kind.is_file()).unwrap_or(false) {
                archive.skipped_files += 1;
                continue;
            }
            if std::fs::metadata(&path)
                .map(|metadata| metadata.len() > MAX_DAY_FILE_BYTES)
                .unwrap_or(true)
            {
                archive.skipped_files += 1;
                continue;
            }
            let Ok(contents) = std::fs::read_to_string(&path) else {
                archive.skipped_files += 1;
                continue;
            };
            let Ok(day) = serde_json::from_str::<TranscriptDayFile>(&contents) else {
                archive.skipped_files += 1;
                continue;
            };
            if day.validate_header().is_err()
                || day.application_key != application_key
                || day.local_date_key != local_date_key
            {
                archive.skipped_files += 1;
                continue;
            }
            for record in day.records {
                if record.validate().is_err()
                    || record.application_key != application_key
                    || record.local_date_key != local_date_key
                {
                    continue;
                }
                if archive.records.len() >= MAX_RECORDS_TOTAL {
                    archive.truncated = true;
                    break;
                }
                archive.records.push(record);
            }
            if archive.truncated {
                break;
            }
        }
        if archive.truncated {
            break;
        }
    }
    archive.records.sort_by(|left, right| {
        right
            .ended_at_ms
            .cmp(&left.ended_at_ms)
            .then_with(|| right.id.cmp(&left.id))
    });
    archive
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(text: &str) -> TranscriptRecord {
        TranscriptRecord {
            schema_version: TRANSCRIPT_SCHEMA_VERSION,
            id: "id-1".to_owned(),
            session_id: "session-1".to_owned(),
            started_at_ms: 1_000,
            ended_at_ms: 2_000,
            local_date_key: "2026-10-25".to_owned(),
            utc_offset_minutes: 480,
            application_key: application_key("chrome.exe", "Chrome"),
            application_name: "Chrome".to_owned(),
            source: TranscriptSource::BluetoothRemote,
            original_transcript: text.to_owned(),
            capture_method_version: CAPTURE_METHOD_VERSION,
        }
    }

    #[test]
    fn transcript_sources_have_stable_wire_names() {
        assert_eq!(
            TranscriptSource::BluetoothRemote.as_str(),
            "bluetooth_remote"
        );
        assert_eq!(TranscriptSource::PhoneRemote.as_str(), "phone_remote");
        assert_eq!(TranscriptSource::Unknown.as_str(), "unknown");
    }

    #[test]
    fn recognizes_common_chat_placeholders() {
        for value in [
            "发送消息...\n",
            "发送消息…",
            " 发送消息 ",
            "输入消息",
            "说点什么…",
            "Send a message...",
            "Type a message…",
            "Ask anything",
        ] {
            assert!(
                is_placeholder_text(value),
                "should be placeholder: {value:?}"
            );
        }
        for value in ["发送消息给张三", "今晚七点见。", "Send", ""] {
            assert!(
                !is_placeholder_text(value),
                "should not be placeholder: {value:?}"
            );
        }
    }

    #[test]
    fn detects_one_contiguous_insertion_at_caret() {
        let change = continuous_insertion("今天天气不错。", "今天天气不错。晚上见。").unwrap();
        assert_eq!(change.old_start, 7);
        assert_eq!(change.old_end, 7);
        assert_eq!(change.new_start, 7);
        assert_eq!(change.new_end, 11);
        assert_eq!(change.new_text, "晚上见。");
    }

    #[test]
    fn rejects_replacement_without_selection_evidence() {
        assert!(continuous_insertion("旧稿", "新稿").is_none());
    }

    #[test]
    fn accepts_replacement_when_the_whole_input_was_selected() {
        let change =
            continuous_insertion_with_selection("旧稿内容", "新内容", Some("旧稿内容")).unwrap();
        assert_eq!(change.new_text, "新内容");
        assert_eq!(change.old_end, 4);
        assert_eq!(change.new_end, 3);
    }

    #[test]
    fn accepts_whole_field_replacement_without_selection() {
        let change = continuous_insertion_with_selection("输入消息", "你好", None).unwrap();
        assert_eq!(change.new_text, "你好");
    }

    #[test]
    fn rejects_partial_replacement_without_whole_selection_evidence() {
        assert!(continuous_insertion_with_selection("abc旧稿def", "abc新稿def", None).is_none());
        assert!(
            continuous_insertion_with_selection("abc旧稿def", "abc新稿def", Some("旧稿")).is_none()
        );
        assert!(
            continuous_insertion_with_selection("abc旧稿def", "abc新稿def", Some("其他")).is_none()
        );
    }

    #[test]
    fn change_shape_distinguishes_insertion_from_replacement() {
        assert_eq!(text_change_shape("abcd", "abcd"), None);
        assert_eq!(
            text_change_shape("abcd", "abXYcd"),
            Some(TextChangeShape {
                prefix_chars: 2,
                suffix_chars: 2,
                removed_chars: 0,
                inserted_chars: 2,
            })
        );
        assert_eq!(
            text_change_shape("旧稿", "新稿"),
            Some(TextChangeShape {
                prefix_chars: 0,
                suffix_chars: 1,
                removed_chars: 1,
                inserted_chars: 1,
            })
        );
        assert_eq!(
            text_change_shape("输入消息", "你好"),
            Some(TextChangeShape {
                prefix_chars: 0,
                suffix_chars: 0,
                removed_chars: 4,
                inserted_chars: 2,
            })
        );
    }

    #[test]
    fn rejects_unrelated_edits_outside_the_insertion() {
        assert!(continuous_insertion("abc", "XabcY").is_none());
    }

    #[test]
    fn rejects_no_change_and_empty_insertion() {
        assert!(continuous_insertion("abc", "abc").is_none());
        assert!(continuous_insertion("abc", "abc").is_none());
    }

    #[test]
    fn rejects_insertion_beyond_limit() {
        let inserted = "字".repeat(MAX_TRANSCRIPT_CHARS + 1);
        let updated = format!("前缀{inserted}后缀");
        assert!(continuous_insertion("前缀后缀", &updated).is_none());
    }

    #[test]
    fn application_key_is_stable_and_safe() {
        let key = application_key(
            "C:\\Program Files\\Google\\Chrome\\chrome.exe",
            "Google Chrome",
        );
        assert!(is_safe_application_key(&key));
        assert!(key.starts_with("Google_Chrome-"));
        assert_eq!(
            key,
            application_key(
                "C:\\Program Files\\Google\\Chrome\\chrome.exe",
                "Google Chrome"
            )
        );
        assert_ne!(
            key,
            application_key("C:\\Other\\chrome.exe", "Google Chrome")
        );

        let chinese = application_key("C:\\Program Files\\Weixin\\Weixin.exe", "微信");
        assert!(is_safe_application_key(&chinese));
        assert!(chinese.starts_with("微信-"));
    }

    #[test]
    fn validates_record_and_day_file_limits() {
        let mut valid = record("今天见。");
        assert_eq!(valid.validate(), Ok(()));
        valid.original_transcript = "  ".to_owned();
        assert_eq!(valid.validate(), Err("empty_transcript"));

        let mut day = TranscriptDayFile::new(
            application_key("chrome.exe", "Chrome"),
            "Chrome".to_owned(),
            "2026-10-25".to_owned(),
        );
        day.push(record("第一条")).unwrap();
        day.push(record("第一条")).unwrap();
        assert_eq!(day.records.len(), 1);
    }

    #[test]
    fn recent_window_is_seven_days_for_all_apps_but_not_for_filtered_app() {
        let mut old = record("旧记录");
        old.ended_at_ms = 1_000;
        let mut recent = record("新记录");
        recent.ended_at_ms = RECENT_WINDOW_MS + 2_000;
        recent.id = "id-2".to_owned();
        recent.application_key = application_key("wechat.exe", "微信");
        recent.application_name = "微信".to_owned();
        let records = vec![old.clone(), recent.clone()];

        let all = visible_records(&records, None, RECENT_WINDOW_MS + 3_000);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].id, "id-2");

        let filtered = visible_records(
            &records,
            Some(old.application_key.as_str()),
            RECENT_WINDOW_MS + 3_000,
        );
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].id, "id-1");
    }

    #[test]
    fn local_date_key_rejects_future_shapes() {
        assert!(is_local_date_key("2026-10-25"));
        assert!(is_local_date_key("2026-02-31"));
        assert!(!is_local_date_key("2026-2-25"));
        assert!(!is_local_date_key("2026/10/25"));
        assert!(!is_local_date_key("2026-13-01"));
    }

    fn archive_record(
        id: &str,
        application: &str,
        date: &str,
        ended_at_ms: i64,
        text: &str,
    ) -> TranscriptRecord {
        TranscriptRecord {
            schema_version: TRANSCRIPT_SCHEMA_VERSION,
            id: id.to_owned(),
            session_id: format!("session-{id}"),
            started_at_ms: ended_at_ms - 1_000,
            ended_at_ms,
            local_date_key: date.to_owned(),
            utc_offset_minutes: 480,
            application_key: application.to_owned(),
            application_name: application.to_owned(),
            source: TranscriptSource::BluetoothRemote,
            original_transcript: text.to_owned(),
            capture_method_version: CAPTURE_METHOD_VERSION,
        }
    }

    fn scratch_archive_root() -> std::path::PathBuf {
        use std::time::{SystemTime, UNIX_EPOCH};
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or_default();
        let root = std::env::temp_dir().join(format!(
            "sayall-core-archive-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).expect("create root");
        root
    }

    fn write_day(root: &Path, application: &str, date: &str, records: Vec<TranscriptRecord>) {
        let directory = root.join(application);
        std::fs::create_dir_all(&directory).expect("create app dir");
        let mut day = TranscriptDayFile::new(
            application.to_owned(),
            application.to_owned(),
            date.to_owned(),
        );
        day.records = records;
        std::fs::write(
            directory.join(format!("{date}.json")),
            serde_json::to_string(&day).expect("serialize day"),
        )
        .expect("write day");
    }

    #[test]
    fn read_archive_skips_broken_files_and_sorts_newest_first() {
        let root = scratch_archive_root();
        write_day(
            &root,
            "chrome",
            "2026-10-25",
            vec![
                archive_record("a", "chrome", "2026-10-25", 1_000, "第一条"),
                archive_record("b", "chrome", "2026-10-25", 3_000, "第二条"),
            ],
        );
        write_day(
            &root,
            "wechat",
            "2026-10-26",
            vec![archive_record("c", "wechat", "2026-10-26", 2_000, "微信")],
        );
        // 坏 JSON：跳过并计数。
        std::fs::create_dir_all(root.join("chrome")).expect("dir");
        std::fs::write(root.join("chrome/2026-10-27.json"), "{not json").expect("write");
        // 日文件头与目录/文件名不匹配：跳过并计数。
        let mut mismatched = TranscriptDayFile::new(
            "chrome".to_owned(),
            "Chrome".to_owned(),
            "2026-10-27".to_owned(),
        );
        mismatched.records = vec![archive_record("d", "chrome", "2026-10-27", 4_000, "错位")];
        std::fs::write(
            root.join("wechat/2026-10-27.json"),
            serde_json::to_string(&mismatched).expect("serialize"),
        )
        .expect("write mismatched");
        // 非日期文件名：既不算记录也不算跳过。
        std::fs::write(root.join("chrome/notes.json"), "{}").expect("write");

        let archive = read_archive(&root);
        assert_eq!(
            archive
                .records
                .iter()
                .map(|record| record.id.as_str())
                .collect::<Vec<_>>(),
            vec!["b", "c", "a"]
        );
        assert_eq!(archive.skipped_files, 2);
        assert!(!archive.truncated);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn read_archive_of_missing_root_is_empty() {
        let archive = read_archive(Path::new("definitely-not-a-sayall-archive"));
        assert!(archive.records.is_empty());
        assert_eq!(archive.skipped_files, 0);
    }

    #[test]
    fn filtered_archive_reads_only_allowed_application_directories() {
        let root = scratch_archive_root();
        let chrome_key = application_key("chrome.exe", "Chrome");
        let wechat_key = application_key("weixin.exe", "微信");
        write_day(
            &root,
            &chrome_key,
            "2026-10-25",
            vec![archive_record(
                "chrome",
                &chrome_key,
                "2026-10-25",
                2_000,
                "第一条",
            )],
        );
        write_day(
            &root,
            &wechat_key,
            "2026-10-25",
            vec![archive_record(
                "wechat",
                &wechat_key,
                "2026-10-25",
                3_000,
                "微信",
            )],
        );
        let allowed: std::collections::BTreeSet<String> = [application_identity_hash("chrome.exe")]
            .into_iter()
            .collect();
        let archive = read_archive_for_applications(&root, &allowed);
        assert_eq!(archive.records.len(), 1);
        assert_eq!(archive.records[0].id, "chrome");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn excluded_transcript_identifiers_match_sensitive_apps_case_insensitively() {
        for identifier in [
            "com.tencent.xinWeChat",
            r"C:\Program Files\Tencent\WeChat\WeChat.exe",
            "Weixin.exe",
            "WorkBuddy.exe",
            "QQ.exe",
            "Tencent",
            "微信",
            "企业微信",
            "WXWork",
            "WeCom",
        ] {
            assert!(
                is_excluded_transcript_identifier(identifier),
                "应拒绝受限应用标识: {identifier}"
            );
        }
        for identifier in [
            "Chrome",
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            "Notepad",
            "记事本",
            "Safari",
        ] {
            assert!(
                !is_excluded_transcript_identifier(identifier),
                "不应误伤普通应用: {identifier}"
            );
        }
        assert!(is_excluded_transcript_identifier("   "));
        assert!(has_excluded_transcript_identifier([
            "",
            "Chrome",
            "WorkBuddy"
        ]));
        assert!(!has_excluded_transcript_identifier(["", "Chrome", " "]));
    }

    #[test]
    fn excluded_transcript_applications_are_removed_from_the_allowlist() {
        let chrome = AllowedTranscriptApplication {
            identity_hash: "0123456789abcdef".to_owned(),
            name: "Chrome".to_owned(),
            application_key: "Chrome-0123456789abcdef".to_owned(),
            identity_hashes: vec!["0123456789abcdef".to_owned()],
            aumid: Some("Chrome".to_owned()),
        };
        let wechat = AllowedTranscriptApplication {
            identity_hash: "1111111111111111".to_owned(),
            name: "微信".to_owned(),
            application_key: "微信-1111111111111111".to_owned(),
            identity_hashes: vec!["1111111111111111".to_owned()],
            aumid: None,
        };
        let workbuddy = AllowedTranscriptApplication {
            identity_hash: "2222222222222222".to_owned(),
            name: "WorkBuddy".to_owned(),
            application_key: "WorkBuddy-2222222222222222".to_owned(),
            identity_hashes: vec!["2222222222222222".to_owned()],
            aumid: None,
        };
        let aumid_only = AllowedTranscriptApplication {
            identity_hash: "3333333333333333".to_owned(),
            name: "Example".to_owned(),
            application_key: "Example-3333333333333333".to_owned(),
            identity_hashes: vec!["3333333333333333".to_owned()],
            aumid: Some("Tencent.QQ".to_owned()),
        };
        let cleaned = sanitize_allowed_transcript_applications(vec![
            chrome.clone(),
            wechat,
            workbuddy,
            aumid_only,
        ]);
        assert_eq!(cleaned, vec![chrome]);
        assert!(is_excluded_transcript_application(
            "Example",
            "Example-3333333333333333",
            Some("Tencent.QQ")
        ));
        assert!(!is_excluded_transcript_application(
            "Chrome",
            "Chrome-0123456789abcdef",
            Some("Chrome")
        ));
    }

    #[test]
    fn sanitize_merges_alias_overlap_and_rejects_excluded_aumid_entries() {
        let aumid_entry = AllowedTranscriptApplication {
            identity_hash: "aaaaaaaaaaaaaaaa".to_owned(),
            name: "Chrome".to_owned(),
            application_key: "Chrome-aaaaaaaaaaaaaaaa".to_owned(),
            identity_hashes: vec!["aaaaaaaaaaaaaaaa".to_owned(), "bbbbbbbbbbbbbbbb".to_owned()],
            aumid: Some("Chrome".to_owned()),
        };
        let file_entry = AllowedTranscriptApplication {
            identity_hash: "bbbbbbbbbbbbbbbb".to_owned(),
            name: "Chrome 浏览器".to_owned(),
            application_key: "Chrome-bbbbbbbbbbbbbbbb".to_owned(),
            identity_hashes: vec!["bbbbbbbbbbbbbbbb".to_owned()],
            aumid: None,
        };
        let cleaned = sanitize_allowed_transcript_applications(vec![file_entry, aumid_entry]);
        assert_eq!(cleaned.len(), 1);
        assert_eq!(cleaned[0].identity_hash, "bbbbbbbbbbbbbbbb");
        assert!(cleaned[0].matches_identity_hash("aaaaaaaaaaaaaaaa"));
        assert!(cleaned[0].matches_identity_hash("bbbbbbbbbbbbbbbb"));
        assert_eq!(cleaned[0].aumid.as_deref(), Some("Chrome"));

        // 受限条目被拒绝时不得提前占用 AUMID，导致后面的合法条目被误删。
        let excluded = AllowedTranscriptApplication {
            identity_hash: "cccccccccccccccc".to_owned(),
            name: "微信".to_owned(),
            application_key: "微信-cccccccccccccccc".to_owned(),
            identity_hashes: vec!["cccccccccccccccc".to_owned()],
            aumid: Some("Chrome".to_owned()),
        };
        let allowed = AllowedTranscriptApplication {
            identity_hash: "dddddddddddddddd".to_owned(),
            name: "Chrome".to_owned(),
            application_key: "Chrome-dddddddddddddddd".to_owned(),
            identity_hashes: vec!["dddddddddddddddd".to_owned()],
            aumid: Some("Chrome".to_owned()),
        };
        let cleaned = sanitize_allowed_transcript_applications(vec![excluded, allowed]);
        assert_eq!(cleaned.len(), 1);
        assert_eq!(cleaned[0].identity_hash, "dddddddddddddddd");
    }
}

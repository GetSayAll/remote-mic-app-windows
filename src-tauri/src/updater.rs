//! 应用内更新（tauri-plugin-updater + GitHub Releases 静态 latest.json）。
//!
//! 设计要点（关键行为均已对插件源码核对，见 ATTRIBUTION.md 2026-09-05 更新调研节）：
//! - 检查与安装全部走 Rust 侧：前端只调用本模块的两个 command，
//!   便于把全部分支决策、外部调用结果与耗时写入 SAYALL_GATT_LOG 诊断日志。
//! - Windows 上 `download_and_install` 内部会 `std::process::exit(0)`（Drop 清理
//!   不会执行），因此 BLE 断开等成对清理必须注册在 `on_before_exit` 回调里，
//!   而不是依赖进程退出路径——2026-09-05"部署不得强杀"教训的更新版。
//! - 安装器以 passive（/P + /UPDATE + /R）运行：显示进度条、装完自动重启应用。
//! - 默认端点来自 tauri.conf.json（GitHub Releases stable latest.json）；用户
//!   显式开启预览版后，通过 GitHub Releases Atom feed 选择最高 SemVer 的已发布
//!   Release（包含 Pre-release）并在运行时覆盖为其 latest.json；环境变量
//!   `SAYALL_UPDATER_ENDPOINT` 可覆盖端点（release 构建强制 https，仅用于
//!   本地/开发验证，正式配置不含任何 dangerous 开关）。
//! - 超时：检查请求 30s；下载 20 分钟（安装器 ~10-20MB，慢速链路兜底）。
//! - 正式版灰度放量：清单可选字段 `phased_rollout_interval`（秒）启用 7 组逐组
//!   放量（组 0 在 `pub_date` 即可见，每组间隔该秒数，约 6 倍间隔全量）。仅后台
//!   检查生效；手动"检查更新"与预览通道绕过；缺失或 0 = 立即全量放行。

use crate::AppState;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_updater::{Error as UpdaterError, UpdaterExt};

const CHECK_TIMEOUT: Duration = Duration::from_secs(30);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(20 * 60);
const PROGRESS_EMIT_MIN_INTERVAL_BYTES: u64 = 128 * 1024;
const ENDPOINT_OVERRIDE_ENV: &str = "SAYALL_UPDATER_ENDPOINT";
/// 正式版灰度放量的清单可选字段（秒），对齐 Sparkle `phasedRolloutInterval` 语义。
const PHASED_ROLLOUT_FIELD: &str = "phased_rollout_interval";
/// 固定 7 组（对齐 Sparkle）：组 0 发布即见，之后每组晚一个间隔，约 6 倍间隔全量。
const PHASED_ROLLOUT_GROUPS: u8 = 7;
/// 上限取 JS 安全整数，保证官网 feed 脚本 JSON 往返不丢精度。
const PHASED_ROLLOUT_MAX_INTERVAL_SECS: u64 = 9_007_199_254_740_991;
/// 本地随机灰度组标识（永不上传）；独立小文件，不碰 settings.json 与其指纹断言。
const UPDATE_ROLLOUT_STATE_FILE: &str = "update-rollout.json";
// 稳定通道的 CDN → GitHub 顺序与 tauri.conf.json 的 updater.endpoints 一致；
// 单元测试同时校验两处，避免配置漂移。显式分步检查是为了记录实际命中的来源。
const STABLE_CDN_ENDPOINT: &str = "https://download.sayall.app/windows/channels/stable/latest.json";
const PREVIEW_CDN_ENDPOINT: &str =
    "https://download.sayall.app/windows/channels/preview/latest.json";
const STABLE_GITHUB_ENDPOINT: &str =
    "https://github.com/GetSayAll/remote-mic-app-windows/releases/latest/download/latest.json";
const PREVIEW_RELEASES_FEED: &str =
    "https://github.com/GetSayAll/remote-mic-app-windows/releases.atom";
const PREVIEW_MANIFEST_NAME: &str = "latest.json";
const RELEASE_DOWNLOAD_PATH_PREFIX: &str = "/GetSayAll/remote-mic-app-windows/releases/download/";
/// 前端进度事件名（downloaded/contentLength/finished）。
const PROGRESS_EVENT: &str = "app-update-progress";

/// 端点无有效更新清单（如仓库尚无已发布 Release 导致 latest.json 404）时的
/// 呈现规则（2026-09-06 用户终裁）：与"服务器确认无新版本"一致，均提示
/// "已经是最新版本"，不让用户看到失败感文案；真实原因只写诊断日志。
/// 已知代价：正式 Release 若漏挂 latest.json 资产，用户也会看到"已经是
/// 最新版本"——由发布流程（windows-release.yml：缺 latest.json/.sig 即
/// fail-fast 拒绝建 Release）与诊断日志（稳定 error_domain/error_code）兜底。
fn release_not_found_counts_as_up_to_date(error: &UpdaterError) -> bool {
    matches!(error, UpdaterError::ReleaseNotFound)
}

/// 用户可见的检查失败文案（普通用户不看技术细节；原始错误只进诊断日志）。
fn check_error_detail(error: &UpdaterError) -> String {
    match error {
        // 连接失败/超时/代理不可用。
        UpdaterError::Reqwest(_) => "网络连接失败，请稍后重试".to_owned(),
        _ => "检查暂时不可用，请稍后重试".to_owned(),
    }
}

/// 用户可见的下载/安装失败文案（同上，去技术化）。
fn install_error_message(error: &UpdaterError) -> String {
    match error {
        // 签名校验失败：安全相关，明确说"已停止安装"但不含术语。
        UpdaterError::Minisign(_) => "更新包校验失败，已停止安装".to_owned(),
        UpdaterError::Network(_) | UpdaterError::Reqwest(_) => {
            "下载更新失败，请检查网络后重试".to_owned()
        }
        _ => "下载或安装暂时失败，请稍后重试".to_owned(),
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateInfo {
    pub current_version: String,
    pub available: bool,
    pub version: Option<String>,
    pub notes: Option<String>,
    pub date: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdatePreferences {
    pub include_prereleases: bool,
}

#[derive(Debug, Deserialize)]
struct ReleasesFeed {
    #[serde(rename = "entry", default)]
    entries: Vec<ReleaseFeedEntry>,
}

#[derive(Debug, Deserialize)]
struct ReleaseFeedEntry {
    #[serde(rename = "link", default)]
    links: Vec<ReleaseFeedLink>,
}

#[derive(Debug, Deserialize)]
struct ReleaseFeedLink {
    #[serde(rename = "@rel")]
    rel: String,
    #[serde(rename = "@href")]
    href: String,
}

enum UpdateEndpoint {
    Runtime(reqwest::Url),
    NoPublishedPreview,
}

#[derive(Debug)]
enum PreviewManifestError {
    InvalidReleaseUrl,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct AppUpdateProgress {
    downloaded: u64,
    content_length: Option<u64>,
    finished: bool,
}

/// 下载进度共享状态（on_chunk 与 on_download_finish 两个闭包共用，
/// 避免可变/不可变借用冲突）。
#[derive(Debug, Default)]
struct DownloadProgressState {
    downloaded: u64,
    content_length: Option<u64>,
    last_emitted: u64,
}

/// 功能点日志（AGENTS.md 规范）：与语音链路共用 SAYALL_GATT_LOG 载体，
/// `N <ms> len=  0 note=updater.<事件> <键值>` 结构化标记，不含设备身份/路径。
fn note(detail: String) {
    #[cfg(windows)]
    sayall_windows::gatt_note(format!("updater.{detail}"));
    #[cfg(not(windows))]
    let _ = detail;
}

fn elapsed_ms(started: Instant) -> u128 {
    started.elapsed().as_millis()
}

fn preview_manifest_endpoint(
    feed: &ReleasesFeed,
) -> Result<Option<(reqwest::Url, String)>, PreviewManifestError> {
    // 开关语义是“包含预览版”，不是“只看预览版”：在所有已发布的正式版
    // 与预览版中按 SemVer 取最高版本，避免较旧预览版遮住较新的正式版。
    // GitHub Releases Atom feed 不包含 Draft；tag 从公开的 alternate 链接读取。
    let Some((tag, _)) = feed
        .entries
        .iter()
        .filter_map(|entry| {
            let href = entry
                .links
                .iter()
                .find(|link| link.rel == "alternate")?
                .href
                .trim_end_matches('/');
            let tag = href.strip_prefix(
                "https://github.com/GetSayAll/remote-mic-app-windows/releases/tag/",
            )?;
            semver::Version::parse(tag.trim_start_matches('v'))
                .ok()
                .map(|version| (tag.to_owned(), version))
        })
        .max_by(|(_, left), (_, right)| left.cmp(right))
    else {
        return Ok(None);
    };
    let url = format!(
        "https://github.com/GetSayAll/remote-mic-app-windows/releases/download/{tag}/{PREVIEW_MANIFEST_NAME}"
    )
    .parse::<reqwest::Url>()
    .map_err(|_| PreviewManifestError::InvalidReleaseUrl)?;
    let trusted = url.scheme() == "https"
        && url.host_str() == Some("github.com")
        && url.path().starts_with(RELEASE_DOWNLOAD_PATH_PREFIX);
    if !trusted {
        return Err(PreviewManifestError::InvalidReleaseUrl);
    }
    Ok(Some((url, tag)))
}

fn stable_cdn_url() -> reqwest::Url {
    STABLE_CDN_ENDPOINT
        .parse()
        .expect("static stable endpoint must be a valid URL")
}

fn stable_github_url() -> reqwest::Url {
    STABLE_GITHUB_ENDPOINT
        .parse()
        .expect("static GitHub stable endpoint must be a valid URL")
}

fn preview_cdn_url() -> reqwest::Url {
    PREVIEW_CDN_ENDPOINT
        .parse()
        .expect("static preview endpoint must be a valid URL")
}

fn resolve_endpoint_override() -> Result<Option<reqwest::Url>, String> {
    let Some(endpoint) = std::env::var_os(ENDPOINT_OVERRIDE_ENV) else {
        return Ok(None);
    };
    let endpoint = endpoint
        .to_string_lossy()
        .trim()
        .trim_matches('"')
        .to_owned();
    note("check.endpoint_override configured=true".to_owned());
    let url = endpoint.parse().map_err(|_error| {
        note("check.fail stage=endpoint_override_parse error_domain=url error_code=parse_failed reason=invalid_override retryable=false".to_owned());
        "更新配置异常，请联系开发者".to_owned()
    })?;
    Ok(Some(url))
}

async fn resolve_github_preview_endpoint() -> Result<UpdateEndpoint, String> {
    let started = Instant::now();
    note("check.preview_resolve_start source=github".to_owned());
    // tauri-plugin-updater 在构建 Updater 时会安装相同的 ring provider；预览
    // 通道需先访问 GitHub feed，因此在构建 reqwest Client 前完成同一初始化。
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        note("check.fail channel=preview stage=tls_provider".to_owned());
        return Err("预览版更新暂时不可用，请稍后重试".to_owned());
    }
    let client = reqwest::Client::builder()
        .timeout(CHECK_TIMEOUT)
        .user_agent("SayAll-Windows-Updater")
        .build()
        .map_err(|_error| {
            note("check.fail channel=preview stage=client_build error_domain=http error_code=client_build_failed reason=tls_or_client_configuration retryable=true".to_owned());
            "预览版更新暂时不可用，请稍后重试".to_owned()
        })?;
    let response = client
        .get(PREVIEW_RELEASES_FEED)
        .header("Accept", "application/atom+xml")
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|_error| {
            note(format!(
                "check.fail channel=preview stage=releases_request error_domain=http error_code=request_failed reason=network_or_status retryable=true took_ms={}",
                elapsed_ms(started)
            ));
            "网络连接失败，请稍后重试".to_owned()
        })?;
    let feed_xml = response.text().await.map_err(|_error| {
        note(format!(
            "check.fail channel=preview stage=releases_read error_domain=http error_code=body_read_failed reason=response_body_unavailable retryable=true took_ms={}",
            elapsed_ms(started)
        ));
        "预览版更新暂时不可用，请稍后重试".to_owned()
    })?;
    let feed = quick_xml::de::from_str::<ReleasesFeed>(&feed_xml).map_err(|_error| {
        note(format!(
            "check.fail channel=preview stage=releases_parse error_domain=xml error_code=parse_failed reason=feed_invalid retryable=true took_ms={}",
            elapsed_ms(started)
        ));
        "预览版更新暂时不可用，请稍后重试".to_owned()
    })?;
    let preview = preview_manifest_endpoint(&feed).map_err(|_error| {
        note("check.fail channel=preview stage=manifest_url error_domain=url error_code=parse_failed reason=manifest_url_invalid retryable=true".to_owned());
        "预览版更新暂时不可用，请稍后重试".to_owned()
    })?;
    match preview {
        Some((url, tag)) => {
            note(format!(
                "check.preview_resolved tag={tag} asset={PREVIEW_MANIFEST_NAME}"
            ));
            Ok(UpdateEndpoint::Runtime(url))
        }
        None => {
            note(format!(
                "check.preview_resolved available=false took_ms={}",
                elapsed_ms(started)
            ));
            Ok(UpdateEndpoint::NoPublishedPreview)
        }
    }
}

/// 构建更新器：注册安装前清理回调 + 端点覆盖 + 检查超时。
fn build_updater(
    app: &AppHandle,
    platform: Arc<dyn crate::platform::PlatformRuntime>,
    runtime_endpoint: Option<reqwest::Url>,
) -> Result<tauri_plugin_updater::Updater, String> {
    let mut builder = app.updater_builder().timeout(CHECK_TIMEOUT);
    // on_before_exit 在安装器启动前、std::process::exit(0) 前同步执行：
    // 显式断开 BLE 链路（正常断开序列 CCCD 退订/服务释放），避免残留
    // 未关闭的 GATT 会话把链路留成僵死状态。
    builder = builder.on_before_exit(move || {
        let started = Instant::now();
        let outcome = if platform.disconnect_remote().is_ok() {
            "ok"
        } else {
            "err"
        };
        note(format!(
            "install.before_exit disconnect={outcome} took_ms={}",
            elapsed_ms(started)
        ));
    });
    if let Some(endpoint) = runtime_endpoint {
        builder = builder.endpoints(vec![endpoint]).map_err(|_error| {
            note("check.fail stage=runtime_endpoint_reject error_domain=updater error_code=endpoint_rejected reason=runtime_endpoint_invalid retryable=false".to_owned());
            "更新配置异常，请联系开发者".to_owned()
        })?;
    }
    builder.build().map_err(|_error| {
        note("check.fail stage=build error_domain=updater error_code=build_failed reason=updater_configuration_invalid retryable=true".to_owned());
        "更新功能暂时不可用，请稍后重试".to_owned()
    })
}

/// 每次 check_app_update 开始都在代次计数器上取新号：切换预览开关会在检查进行中
/// 立即按新通道重查，旧检查的迟到结果据此作废（不得写回或清空待安装更新）。
fn next_check_generation(counter: &AtomicU64) -> u64 {
    counter.fetch_add(1, Ordering::SeqCst) + 1
}

fn check_result_is_current(counter: &AtomicU64, generation: u64) -> bool {
    counter.load(Ordering::SeqCst) == generation
}

fn lock_pending_update(
    state: &AppState,
) -> Result<std::sync::MutexGuard<'_, Option<PendingUpdate>>, String> {
    state
        .pending_update
        .lock()
        .map_err(|_| "更新状态异常，请重启应用后重试".to_owned())
}

fn up_to_date_info(
    app: &AppHandle,
    state: &AppState,
    generation: u64,
) -> Result<AppUpdateInfo, String> {
    let mut pending = lock_pending_update(state)?;
    if check_result_is_current(&state.update_check_generation, generation) {
        *pending = None;
    }
    Ok(AppUpdateInfo {
        current_version: app.package_info().version.to_string(),
        available: false,
        version: None,
        notes: None,
        date: None,
    })
}

fn updater_error_class(error: &UpdaterError) -> &'static str {
    match error {
        UpdaterError::Reqwest(_) | UpdaterError::Network(_) => "network",
        UpdaterError::ReleaseNotFound => "release_not_found",
        UpdaterError::Minisign(_) => "signature",
        _ => "updater",
    }
}

/// 从清单原始 JSON（`Update.raw_json`）读取灰度组间隔；缺失、0 或非法值都视为
/// 不灰度（非法值 fail-open 放行更新，避免清单异常把用户永久卡在旧版本）。
fn phased_rollout_interval(raw_json: &serde_json::Value) -> Option<u64> {
    raw_json
        .get(PHASED_ROLLOUT_FIELD)
        .and_then(serde_json::Value::as_u64)
        .filter(|seconds| (1..=PHASED_ROLLOUT_MAX_INTERVAL_SECS).contains(seconds))
}

/// 本地随机标识与候选版本一起哈希得到 0..7 组：版本变化会重新分组，且标识只存
/// 本机、永不上传（对齐 Sparkle 的随机组标识语义）。
fn phased_rollout_group(client_id: &str, version: &str) -> u8 {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(format!("{client_id}:{version}").as_bytes());
    let mut first = [0u8; 8];
    first.copy_from_slice(&digest[..8]);
    (u64::from_le_bytes(first) % u64::from(PHASED_ROLLOUT_GROUPS)) as u8
}

fn phased_rollout_eligible_at(pub_date_unix: i64, group: u8, interval_secs: u64) -> i64 {
    let offset = interval_secs.saturating_mul(u64::from(group));
    let offset = i64::try_from(offset).unwrap_or(i64::MAX);
    pub_date_unix.saturating_add(offset)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PhasedRolloutDeferral {
    group: u8,
    remaining_secs: u64,
}

/// 后台检查对候选版本的灰度判定：`Some` 表示尚未到本组放量时间、本次不提示；
/// `None` 表示立即可见（未启用灰度 / 已到时间 / 清单缺少可用 `pub_date`）。
fn phased_rollout_deferral(
    raw_json: &serde_json::Value,
    version: &str,
    pub_date_unix: Option<i64>,
    now_unix: i64,
    client_id: &str,
) -> Option<PhasedRolloutDeferral> {
    let interval_secs = phased_rollout_interval(raw_json)?;
    let pub_date_unix = pub_date_unix?;
    let group = phased_rollout_group(client_id, version);
    let eligible_at = phased_rollout_eligible_at(pub_date_unix, group, interval_secs);
    (now_unix < eligible_at).then(|| PhasedRolloutDeferral {
        group,
        remaining_secs: eligible_at.saturating_sub(now_unix) as u64,
    })
}

/// 手动放行状态和安装候选一起替换、清除或取走，不跨进程保存。
pub(super) struct PendingUpdate {
    update: tauri_plugin_updater::Update,
    manually_offered: bool,
}

struct RolloutCheck {
    user_initiated: bool,
    include_prereleases: bool,
}

/// 后台复查仍须从当前清单重新取得同一版本，不能复用已撤回的安装包。
fn rollout_bypass_reason(
    user_initiated: bool,
    include_prereleases: bool,
    previous_manual: Option<&str>,
    version: &str,
) -> Option<&'static str> {
    if user_initiated {
        Some("user_initiated")
    } else if include_prereleases {
        Some("preview_channel")
    } else if previous_manual == Some(version) {
        Some("previous_manual")
    } else {
        None
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| i64::try_from(duration.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct UpdateRolloutState {
    client_id: String,
}

fn generate_rollout_client_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    let high = std::hash::RandomState::new().build_hasher().finish();
    let low = std::hash::RandomState::new().build_hasher().finish();
    format!("{high:016x}{low:016x}")
}

fn load_rollout_client_id(path: &Path) -> Option<String> {
    let contents = std::fs::read_to_string(path).ok()?;
    let state: UpdateRolloutState = serde_json::from_str(&contents).ok()?;
    let client_id = state.client_id.trim().to_owned();
    (!client_id.is_empty()).then_some(client_id)
}

fn ensure_rollout_client_id_at(path: &Path) -> String {
    if let Some(client_id) = load_rollout_client_id(path) {
        return client_id;
    }
    let client_id = generate_rollout_client_id();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let state = UpdateRolloutState {
        client_id: client_id.clone(),
    };
    let written = serde_json::to_string(&state)
        .ok()
        .map(|json| std::fs::write(path, json).is_ok())
        .unwrap_or(false);
    if !written {
        note("check.rollout.state_write result=failed".to_owned());
    }
    client_id
}

fn ensure_rollout_client_id(app: &AppHandle) -> String {
    match app.path().app_config_dir() {
        Ok(directory) => ensure_rollout_client_id_at(&directory.join(UPDATE_ROLLOUT_STATE_FILE)),
        Err(_error) => generate_rollout_client_id(),
    }
}

fn finish_check(
    app: &AppHandle,
    state: &AppState,
    started: Instant,
    source: &str,
    generation: u64,
    check: RolloutCheck,
    result: Result<Option<tauri_plugin_updater::Update>, UpdaterError>,
) -> Result<AppUpdateInfo, String> {
    match result {
        Ok(Some(update)) => {
            let rollout_bypass = {
                let pending = lock_pending_update(state)?;
                let previous_manual = pending
                    .as_ref()
                    .filter(|candidate| candidate.manually_offered)
                    .map(|candidate| candidate.update.version.as_str());
                rollout_bypass_reason(
                    check.user_initiated,
                    check.include_prereleases,
                    previous_manual,
                    &update.version,
                )
            };
            if let Some(interval_secs) = phased_rollout_interval(&update.raw_json) {
                if let Some(reason) = rollout_bypass {
                    note(format!(
                        "check.rollout.bypass source={source} version={} interval_s={interval_secs} reason={reason}",
                        update.version
                    ));
                } else if let Some(deferral) = phased_rollout_deferral(
                    &update.raw_json,
                    &update.version,
                    update.date.map(|date| date.unix_timestamp()),
                    unix_now(),
                    &ensure_rollout_client_id(app),
                ) {
                    note(format!(
                        "check.rollout.deferred source={source} version={} group={} interval_s={interval_secs} eligible_in_s={}",
                        update.version, deferral.group, deferral.remaining_secs
                    ));
                    if check_result_is_current(&state.update_check_generation, generation) {
                        note(format!(
                            "check.ok source={source} available=false reason=phased_rollout took_ms={}",
                            elapsed_ms(started)
                        ));
                    } else {
                        note(format!(
                            "check.ignored source={source} reason=superseded current={} latest={} took_ms={}",
                            update.current_version,
                            update.version,
                            elapsed_ms(started)
                        ));
                    }
                    return up_to_date_info(app, state, generation);
                }
            }
            let info = AppUpdateInfo {
                current_version: update.current_version.clone(),
                available: true,
                version: Some(update.version.clone()),
                notes: update.body.clone(),
                date: update.date.map(|date| date.to_string()),
            };
            let mut pending = lock_pending_update(state)?;
            if check_result_is_current(&state.update_check_generation, generation) {
                note(format!(
                    "check.ok source={source} available=true current={} latest={} took_ms={}",
                    update.current_version,
                    update.version,
                    elapsed_ms(started)
                ));
                *pending = Some(PendingUpdate {
                    update,
                    manually_offered: !check.include_prereleases && rollout_bypass.is_some(),
                });
            } else {
                note(format!(
                    "check.ignored source={source} reason=superseded current={} latest={} took_ms={}",
                    update.current_version,
                    update.version,
                    elapsed_ms(started)
                ));
            }
            Ok(info)
        }
        Ok(None) => {
            note(format!(
                "check.ok source={source} available=false took_ms={}",
                elapsed_ms(started)
            ));
            up_to_date_info(app, state, generation)
        }
        Err(error) => {
            note(format!(
                "check.fail source={source} error_domain=updater error_code=check_failed reason={} retryable=true took_ms={}",
                updater_error_class(&error),
                elapsed_ms(started)
            ));
            // 取不到清单（404 类）→ 呈现为"已经是最新版本"（2026-09-06 终裁）。
            if release_not_found_counts_as_up_to_date(&error) {
                note(format!(
                    "check.presented_as_up_to_date source={source} reason=release_not_found"
                ));
                return up_to_date_info(app, state, generation);
            }
            Err(check_error_detail(&error))
        }
    }
}

#[tauri::command]
pub async fn check_app_update(
    app: AppHandle,
    state: State<'_, AppState>,
    user_initiated: bool,
) -> Result<AppUpdateInfo, String> {
    let started = Instant::now();
    let generation = next_check_generation(&state.update_check_generation);
    let include_prereleases = state
        .settings
        .load()
        .map_err(|_error| {
            note("check.fail stage=preference_load error_domain=settings error_code=load_failed reason=update_preference_unavailable retryable=true".to_owned());
            "读取更新设置失败，请稍后重试".to_owned()
        })?
        .check_prerelease_updates;
    let channel = if include_prereleases {
        "preview"
    } else {
        "stable"
    };
    // 灰度放量只约束后台检查（启动/每日自动检查、设置页信息查询）：手动"检查更新"
    // 绕过；预览通道不参与（Windows 预览用户同样自动检查，需立即看到预览版）。
    let check = RolloutCheck {
        user_initiated,
        include_prereleases,
    };
    let platform = Arc::clone(&state.platform);

    if let Some(endpoint) = resolve_endpoint_override()? {
        note(format!("check.start source=override channel={channel}"));
        let updater = build_updater(&app, platform, Some(endpoint))?;
        return finish_check(
            &app,
            &state,
            started,
            "override",
            generation,
            check,
            updater.check().await,
        );
    }

    note(format!(
        "check.start source=command channel={channel} feed=cdn"
    ));
    if include_prereleases {
        let updater = build_updater(&app, Arc::clone(&platform), Some(preview_cdn_url()))?;
        match updater.check().await {
            Ok(update) => finish_check(
                &app,
                &state,
                started,
                "preview-cdn",
                generation,
                check,
                Ok(update),
            ),
            Err(error) => {
                note(format!(
                    "check.fallback channel=preview from=cdn to=github reason={} took_ms={}",
                    updater_error_class(&error),
                    elapsed_ms(started)
                ));
                match resolve_github_preview_endpoint().await? {
                    UpdateEndpoint::Runtime(url) => {
                        let updater = build_updater(&app, platform, Some(url))?;
                        finish_check(
                            &app,
                            &state,
                            started,
                            "preview-github",
                            generation,
                            check,
                            updater.check().await,
                        )
                    }
                    UpdateEndpoint::NoPublishedPreview => {
                        note("check.presented_as_up_to_date source=preview-github reason=no_published_preview".to_owned());
                        up_to_date_info(&app, &state, generation)
                    }
                }
            }
        }
    } else {
        let updater = build_updater(&app, Arc::clone(&platform), Some(stable_cdn_url()))?;
        match updater.check().await {
            Ok(update) => finish_check(
                &app,
                &state,
                started,
                "stable-cdn",
                generation,
                check,
                Ok(update),
            ),
            Err(error) => {
                note(format!(
                    "check.fallback channel=stable from=cdn to=github reason={} took_ms={}",
                    updater_error_class(&error),
                    elapsed_ms(started)
                ));
                let updater = build_updater(&app, platform, Some(stable_github_url()))?;
                finish_check(
                    &app,
                    &state,
                    started,
                    "stable-github",
                    generation,
                    check,
                    updater.check().await,
                )
            }
        }
    }
}

#[tauri::command]
pub fn get_app_update_preferences(
    state: State<'_, AppState>,
) -> Result<AppUpdatePreferences, String> {
    let include_prereleases = state
        .settings
        .load()
        .map_err(|_error| {
            note("preference.load result=failed error_domain=settings error_code=load_failed reason=preference_unavailable retryable=true".to_owned());
            "读取预览版更新设置失败，请稍后重试".to_owned()
        })?
        .check_prerelease_updates;
    note(format!(
        "preference.load include_prereleases={include_prereleases}"
    ));
    Ok(AppUpdatePreferences {
        include_prereleases,
    })
}

#[tauri::command]
pub async fn set_app_update_preferences(
    include_prereleases: bool,
    state: State<'_, AppState>,
) -> Result<AppUpdatePreferences, String> {
    let settings = state.settings.clone();
    let save_result = tauri::async_runtime::spawn_blocking(move || {
        settings.save_check_prerelease_updates(include_prereleases)
    })
    .await
    .map_err(|_error| {
        note(format!(
            "preference.save result=task_failed include_prereleases={include_prereleases} error_domain=runtime error_code=task_failed reason=worker_unavailable retryable=true"
        ));
        "保存预览版更新设置失败，请稍后重试".to_owned()
    })?;
    save_result.map_err(|_error| {
        note(format!(
            "preference.save result=write_failed include_prereleases={include_prereleases} error_domain=settings error_code=write_failed reason=persistence_unavailable retryable=true"
        ));
        "保存预览版更新设置失败，请稍后重试".to_owned()
    })?;
    // 与前端通道切换同步，在新检查开始前作废旧请求和手动放行记录。
    {
        let mut pending = lock_pending_update(&state)?;
        next_check_generation(&state.update_check_generation);
        *pending = None;
    }
    note(format!(
        "preference.save result=ok include_prereleases={include_prereleases}"
    ));
    Ok(AppUpdatePreferences {
        include_prereleases,
    })
}

#[tauri::command]
pub async fn install_app_update(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let started = Instant::now();
    let mut update = {
        let mut pending = lock_pending_update(&state).inspect_err(|_| {
            note("install.fail stage=state_lock error_domain=state error_code=lock_failed reason=pending_update_unavailable retryable=true".to_owned());
        })?;
        let candidate = pending.take().ok_or_else(|| {
            note("install.fail stage=no_pending_update".to_owned());
            "请先检查更新，再下载安装".to_owned()
        })?;
        // 取走后不允许在途复查重新写入该候选。
        next_check_generation(&state.update_check_generation);
        candidate.update
    };
    note(format!("install.start version={}", update.version));
    // 下载整体超时（check 的超时不作用于下载请求）。
    update.timeout = Some(DOWNLOAD_TIMEOUT);

    let progress = Arc::new(Mutex::new(DownloadProgressState::default()));
    let chunk_progress = Arc::clone(&progress);
    let chunk_app = app.clone();
    let finish_progress = Arc::clone(&progress);
    let finish_app = app.clone();

    let result = update
        .download_and_install(
            move |chunk_length, total| {
                let Ok(mut progress) = chunk_progress.lock() else {
                    return;
                };
                progress.downloaded += chunk_length as u64;
                progress.content_length = total;
                // 限频上报：每 128KB 一次，避免 IPC 洪泛。
                if progress.downloaded - progress.last_emitted >= PROGRESS_EMIT_MIN_INTERVAL_BYTES {
                    progress.last_emitted = progress.downloaded;
                    let _ = chunk_app.emit(
                        PROGRESS_EVENT,
                        &AppUpdateProgress {
                            downloaded: progress.downloaded,
                            content_length: progress.content_length,
                            finished: false,
                        },
                    );
                }
            },
            move || {
                let snapshot = finish_progress.lock().map(|progress| AppUpdateProgress {
                    downloaded: progress.downloaded,
                    content_length: progress.content_length,
                    finished: true,
                });
                if let Ok(payload) = snapshot {
                    let _ = finish_app.emit(PROGRESS_EVENT, &payload);
                    note(format!(
                        "install.download_done bytes={} took_ms={}",
                        payload.downloaded,
                        elapsed_ms(started)
                    ));
                }
            },
        )
        .await;

    match result {
        Ok(()) => {
            // Windows 上安装成功时进程在 install 内部 exit(0)，此分支仅在
            // 非 Windows（本项目不涉及）或未来行为变化时到达。
            note("install.completed_after_return".to_owned());
            Ok(())
        }
        Err(error) => {
            let downloaded = progress
                .lock()
                .map(|progress| progress.downloaded)
                .unwrap_or(0);
            note(format!(
                "install.fail downloaded={downloaded} error_domain=updater error_code=install_failed reason=download_or_install_failure retryable=true took_ms={}",
                elapsed_ms(started)
            ));
            Err(install_error_message(&error))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(tags: &[&str]) -> ReleasesFeed {
        ReleasesFeed {
            entries: tags
                .iter()
                .map(|tag| ReleaseFeedEntry {
                    links: vec![ReleaseFeedLink {
                        rel: "alternate".to_owned(),
                        href: format!(
                            "https://github.com/GetSayAll/remote-mic-app-windows/releases/tag/{tag}"
                        ),
                    }],
                })
                .collect(),
        }
    }

    #[test]
    fn preview_channel_includes_prereleases_and_uses_highest_version() {
        let releases = feed(&["v0.2.1", "v0.2.2", "v0.2.0"]);
        let (endpoint, tag) = preview_manifest_endpoint(&releases).unwrap().unwrap();
        assert_eq!(tag, "v0.2.2");
        assert_eq!(
            endpoint.as_str(),
            "https://github.com/GetSayAll/remote-mic-app-windows/releases/download/v0.2.2/latest.json"
        );
    }

    #[test]
    fn preview_channel_ignores_foreign_and_non_semver_links() {
        let releases = ReleasesFeed {
            entries: vec![ReleaseFeedEntry {
                links: vec![
                    ReleaseFeedLink {
                        rel: "alternate".to_owned(),
                        href: "https://example.com/releases/tag/v9.9.9".to_owned(),
                    },
                    ReleaseFeedLink {
                        rel: "self".to_owned(),
                        href: "https://github.com/GetSayAll/remote-mic-app-windows/releases/tag/not-a-version"
                            .to_owned(),
                    },
                ],
            }],
        };
        assert!(preview_manifest_endpoint(&releases).unwrap().is_none());
    }

    #[test]
    fn preview_channel_reports_no_published_release() {
        let releases = feed(&[]);
        assert!(preview_manifest_endpoint(&releases).unwrap().is_none());
    }

    /// 检查进行中切换预览通道会立刻发起新检查：旧通道的迟到结果不得再被视为当前结果。
    #[test]
    fn superseded_check_generation_is_not_current() {
        let counter = AtomicU64::new(0);
        let first = next_check_generation(&counter);
        assert_eq!(first, 1);
        assert!(check_result_is_current(&counter, first));

        let second = next_check_generation(&counter);
        assert_eq!(second, 2);
        assert!(!check_result_is_current(&counter, first));
        assert!(check_result_is_current(&counter, second));
    }

    #[test]
    fn update_channels_use_fixed_cdn_and_github_fallbacks() {
        let preview = preview_cdn_url();
        assert_eq!(preview.as_str(), PREVIEW_CDN_ENDPOINT);
        assert_eq!(preview.host_str(), Some("download.sayall.app"));
        assert_eq!(preview.path(), "/windows/channels/preview/latest.json");

        let stable = stable_cdn_url();
        assert_eq!(stable.as_str(), STABLE_CDN_ENDPOINT);
        assert_eq!(stable.path(), "/windows/channels/stable/latest.json");

        let github = stable_github_url();
        assert_eq!(github.host_str(), Some("github.com"));
        assert_eq!(github.as_str(), STABLE_GITHUB_ENDPOINT);
        assert_eq!(
            github.path(),
            "/GetSayAll/remote-mic-app-windows/releases/latest/download/latest.json"
        );
    }

    #[test]
    fn configured_stable_endpoint_tries_cdn_before_github() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).expect("tauri.conf.json");
        let endpoints = config["plugins"]["updater"]["endpoints"]
            .as_array()
            .expect("updater endpoints");
        assert_eq!(endpoints.len(), 2);
        assert_eq!(endpoints[0].as_str(), Some(STABLE_CDN_ENDPOINT));
        assert_eq!(endpoints[1].as_str(), Some(STABLE_GITHUB_ENDPOINT));
    }

    #[test]
    fn updater_error_classes_are_stable_for_fallback_logs() {
        assert_eq!(
            updater_error_class(&UpdaterError::ReleaseNotFound),
            "release_not_found"
        );
        assert_eq!(
            updater_error_class(&UpdaterError::Network("x".to_owned())),
            "network"
        );
        assert_eq!(
            updater_error_class(&UpdaterError::EmptyEndpoints),
            "updater"
        );
    }

    #[test]
    #[ignore = "访问 GitHub 公共 Releases Feed，仅在发布前显式运行"]
    fn live_github_preview_channel_resolves_a_signed_manifest_endpoint() {
        let endpoint = tauri::async_runtime::block_on(resolve_github_preview_endpoint()).unwrap();
        let UpdateEndpoint::Runtime(url) = endpoint else {
            panic!("当前应存在已发布的预览版清单")
        };
        assert_eq!(url.scheme(), "https");
        assert_eq!(url.host_str(), Some("github.com"));
        assert!(url.path().starts_with(RELEASE_DOWNLOAD_PATH_PREFIX));
        assert!(url.path().ends_with("/latest.json"));
    }

    /// 取不到清单（ReleaseNotFound，404 类）按"已经是最新版本"呈现；
    /// 其他错误（网络/IO 等）不享受该待遇，仍如实报错（2026-09-06 终裁）。
    #[test]
    fn release_not_found_is_presented_as_up_to_date() {
        assert!(release_not_found_counts_as_up_to_date(
            &UpdaterError::ReleaseNotFound
        ));
        assert!(!release_not_found_counts_as_up_to_date(
            &UpdaterError::Network("x".to_owned())
        ));
        assert!(!release_not_found_counts_as_up_to_date(
            &UpdaterError::EmptyEndpoints
        ));
    }

    // 使用发布流程的 pwsh 和真实清单生成器，避免手写 JSON 掩盖类型转换错误。
    #[test]
    fn generated_manifest_preserves_rollout_for_tauri() {
        let root = std::env::temp_dir().join(format!(
            "sayall-manifest-{}-{}",
            std::process::id(),
            generate_rollout_client_id()
        ));
        let bundle = root.join("target/release/bundle/nsis");
        std::fs::create_dir_all(&bundle).unwrap();
        std::fs::create_dir_all(root.join("src-tauri")).unwrap();
        std::fs::write(
            root.join("src-tauri/tauri.conf.json"),
            r#"{"version":"1.2.3"}"#,
        )
        .unwrap();
        std::fs::write(bundle.join("SayAll_1.2.3_x64-setup.exe"), "test").unwrap();
        std::fs::write(bundle.join("SayAll_1.2.3_x64-setup.exe.sig"), "sig").unwrap();
        let script =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/generate-updater-manifest.ps1");
        let output = std::process::Command::new("pwsh")
            .args(["-NoProfile", "-NonInteractive", "-File"])
            .arg(script)
            .args(["-Tag", "v1.2.3", "-RepositoryRoot"])
            .arg(&root)
            .output()
            .expect("需要发布流程所用的 PowerShell 7 (pwsh)");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let bytes = std::fs::read(root.join("artifacts/windows-release/latest.json")).unwrap();
        let raw: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let release: tauri_plugin_updater::RemoteRelease = serde_json::from_slice(&bytes).unwrap();
        assert!(release.pub_date.is_some());
        assert_eq!(phased_rollout_interval(&raw), Some(86_400));
    }

    #[test]
    fn phased_rollout_interval_accepts_only_positive_safe_integers() {
        assert_eq!(phased_rollout_interval(&serde_json::json!({})), None);
        assert_eq!(
            phased_rollout_interval(&serde_json::json!({ "phased_rollout_interval": 0 })),
            None
        );
        assert_eq!(
            phased_rollout_interval(&serde_json::json!({ "phased_rollout_interval": 86400 })),
            Some(86_400)
        );
        assert_eq!(
            phased_rollout_interval(&serde_json::json!({
                "phased_rollout_interval": PHASED_ROLLOUT_MAX_INTERVAL_SECS
            })),
            Some(PHASED_ROLLOUT_MAX_INTERVAL_SECS)
        );
        for invalid in [
            serde_json::json!(PHASED_ROLLOUT_MAX_INTERVAL_SECS + 1),
            serde_json::json!(-5),
            serde_json::json!(1.5),
            serde_json::json!("86400"),
            serde_json::json!(null),
        ] {
            assert_eq!(
                phased_rollout_interval(&serde_json::json!({ "phased_rollout_interval": invalid })),
                None
            );
        }
    }

    #[test]
    fn phased_rollout_group_is_stable_and_reassigns_per_version() {
        let client_id = "0123456789abcdef0123456789abcdef";
        let first = phased_rollout_group(client_id, "2.0.7");
        assert_eq!(first, phased_rollout_group(client_id, "2.0.7"));
        assert!(first < PHASED_ROLLOUT_GROUPS);
        let groups: std::collections::BTreeSet<u8> = (0..70)
            .map(|patch| phased_rollout_group(client_id, &format!("2.0.{patch}")))
            .collect();
        assert!(groups.len() >= 5, "不同版本应重新分组：{groups:?}");
    }

    #[test]
    fn phased_rollout_defers_until_group_window_opens() {
        let client_id = "rollout-client";
        let version = "2.0.7";
        let raw = serde_json::json!({ "phased_rollout_interval": 86400 });
        let group = phased_rollout_group(client_id, version);
        let pub_date_unix = 1_800_000_000i64;
        let eligible_at = phased_rollout_eligible_at(pub_date_unix, group, 86_400);
        assert_eq!(eligible_at, pub_date_unix + i64::from(group) * 86_400);

        let before_release = pub_date_unix - 1;
        let deferral = phased_rollout_deferral(
            &raw,
            version,
            Some(pub_date_unix),
            before_release,
            client_id,
        )
        .expect("发布前本组必然尚未放量");
        assert_eq!(deferral.group, group);
        assert_eq!(
            deferral.remaining_secs,
            u64::try_from(eligible_at - before_release).expect("剩余秒数非负")
        );
        assert!(phased_rollout_deferral(
            &raw,
            version,
            Some(pub_date_unix),
            eligible_at - 1,
            client_id
        )
        .is_some());
        assert_eq!(
            phased_rollout_deferral(&raw, version, Some(pub_date_unix), eligible_at, client_id),
            None
        );

        // 未启用/字段非法/缺 pub_date 时直接放行（fail-open）。
        assert_eq!(
            phased_rollout_deferral(
                &serde_json::json!({}),
                version,
                Some(pub_date_unix),
                pub_date_unix,
                client_id
            ),
            None
        );
        assert_eq!(
            phased_rollout_deferral(
                &serde_json::json!({ "phased_rollout_interval": 0 }),
                version,
                Some(pub_date_unix),
                pub_date_unix,
                client_id
            ),
            None
        );
        assert_eq!(
            phased_rollout_deferral(&raw, version, None, pub_date_unix, client_id),
            None
        );
    }

    #[test]
    fn rollout_bypass_applies_to_manual_checks_and_preview_channel() {
        assert_eq!(
            rollout_bypass_reason(true, false, None, "2.0.7"),
            Some("user_initiated")
        );
        assert_eq!(
            rollout_bypass_reason(true, true, None, "2.0.7"),
            Some("user_initiated")
        );
        assert_eq!(
            rollout_bypass_reason(false, true, None, "2.0.7"),
            Some("preview_channel")
        );
        assert_eq!(rollout_bypass_reason(false, false, None, "2.0.7"), None);
    }

    #[test]
    fn background_checks_keep_only_the_same_manual_candidate() {
        let previous = Some("2.0.7");
        assert_eq!(
            rollout_bypass_reason(false, false, previous, "2.0.7"),
            Some("previous_manual")
        );
        assert_eq!(rollout_bypass_reason(false, false, previous, "2.0.8"), None);
        // 切换通道、撤回或取走安装候选后没有可沿用的手动记录。
        assert_eq!(rollout_bypass_reason(false, false, None, "2.0.7"), None);
    }

    #[test]
    fn rollout_client_id_persists_and_recovers_from_invalid_state() {
        let directory = std::env::temp_dir().join(format!(
            "sayall-rollout-state-{}-persist",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&directory);
        let path = directory.join(UPDATE_ROLLOUT_STATE_FILE);
        let first = ensure_rollout_client_id_at(&path);
        assert!(!first.is_empty());
        assert_eq!(ensure_rollout_client_id_at(&path), first);
        std::fs::write(&path, "{not-json").expect("写入损坏状态");
        let regenerated = ensure_rollout_client_id_at(&path);
        assert!(!regenerated.is_empty());
        assert_eq!(ensure_rollout_client_id_at(&path), regenerated);

        let blocked_parent = directory.join("blocked");
        std::fs::write(&blocked_parent, "file").expect("构造不可写父路径");
        let fallback = ensure_rollout_client_id_at(&blocked_parent.join(UPDATE_ROLLOUT_STATE_FILE));
        assert!(!fallback.is_empty());
        let _ = std::fs::remove_dir_all(&directory);
    }

    /// 用户可见文案不得包含技术文本（原始错误只进诊断日志）。
    #[test]
    fn user_facing_error_copy_is_plain_chinese() {
        let network = UpdaterError::Network("download failed at byte 4096".to_owned());
        assert_eq!(
            install_error_message(&network),
            "下载更新失败，请检查网络后重试"
        );
        let io_check = UpdaterError::Io(std::io::Error::other("os error 123"));
        assert_eq!(check_error_detail(&io_check), "检查暂时不可用，请稍后重试");
        let io_install = UpdaterError::Io(std::io::Error::other("os error 123"));
        assert_eq!(
            install_error_message(&io_install),
            "下载或安装暂时失败，请稍后重试"
        );
        // 签名类错误的安全文案（minisign 错误不可直接构造，用 Network 分支旁证
        // 映射完整性由编译保证）。
        let fallback = UpdaterError::EmptyEndpoints;
        assert_eq!(
            install_error_message(&fallback),
            "下载或安装暂时失败，请稍后重试"
        );
    }

    /// Rust ↔ TypeScript JSON 契约（对齐仓库既有 PlatformSnapshot 契约夹具做法）。
    #[test]
    fn app_update_info_serializes_camel_case() {
        let info = AppUpdateInfo {
            current_version: "0.1.0".to_owned(),
            available: true,
            version: Some("0.2.0".to_owned()),
            notes: Some("修复若干问题".to_owned()),
            date: Some("2026-09-05T12:00:00Z".to_owned()),
        };
        let json = serde_json::to_string(&info).expect("序列化 AppUpdateInfo 失败");
        assert!(
            json.contains("\"currentVersion\":\"0.1.0\""),
            "字段应为 camelCase：{json}"
        );
        assert!(json.contains("\"available\":true"), "{json}");
        assert!(json.contains("\"version\":\"0.2.0\""), "{json}");
        assert!(json.contains("\"notes\":\"修复若干问题\""), "{json}");
        assert!(json.contains("\"date\":\"2026-09-05T12:00:00Z\""), "{json}");
    }

    #[test]
    fn app_update_progress_serializes_camel_case() {
        let progress = AppUpdateProgress {
            downloaded: 4096,
            content_length: Some(1_048_576),
            finished: false,
        };
        let json = serde_json::to_string(&progress).expect("序列化 AppUpdateProgress 失败");
        assert!(
            json.contains("\"downloaded\":4096") && json.contains("\"contentLength\":1048576"),
            "字段应为 camelCase：{json}"
        );
        assert!(json.contains("\"finished\":false"), "{json}");
    }

    /// 功能点日志必须真实落盘（AGENTS.md"一次日志拉取定位环节"规范；2026-09-05
    /// E2E 实证：release 构建拒绝 http 端点的早期失败路径漏打点导致日志无下文）。
    /// 通过 SAYALL_GATT_LOG 环境变量开 sink 后调用 note()，断言标记行写入文件。
    #[cfg(windows)]
    #[test]
    fn updater_notes_land_in_diagnostic_log() {
        let path = std::env::temp_dir().join(format!(
            "sayall-updater-note-test-{}.log",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        // 无 env 时 gatt_sink 不再冻结初始化（2026-10-04 修订）：本测试通过
        // SAYALL_GATT_LOG 设置 sink 后调用 note()，断言标记行写入文件。
        // SAFETY: 测试进程内单线程操作该环境变量，其余测试不读取它。
        unsafe { std::env::set_var("SAYALL_GATT_LOG", &path) };
        note("check.fail stage=endpoint_override_parse error_domain=url error_code=parse_failed reason=invalid_override retryable=false".to_owned());
        // sink 是**异步**写的（排队给写线程），写完立刻读会赌运气：2026-10-20 实测
        // 全套并行跑约 1/3 概率读到"别的测试的行已经到了、本行还没落"，被误判成
        // 未落盘。这里按"标记行出现"轮询（上限 2 秒），不再赌写入时机。
        let mut contents = String::new();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            contents = std::fs::read_to_string(&path).unwrap_or_default();
            if contents
                .lines()
                .any(|line| line.contains("updater.check.fail"))
                || std::time::Instant::now() >= deadline
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        unsafe { std::env::remove_var("SAYALL_GATT_LOG") };
        let _ = std::fs::remove_file(&path);
        // 同一测试二进制里可能有其他测试并发写诊断日志（2026-10-05 评审）：
        // 只按行校验本用例写下的那一行，而不是整文件。
        let line = contents
            .lines()
            .find(|line| line.contains("updater.check.fail"))
            .unwrap_or("");
        assert!(
            line.starts_with("20")
                && line.contains("stage=endpoint_override_parse")
                && line.contains("error_code=parse_failed")
                && !line.contains("note="),
            "updater 功能点日志未落盘：{contents}"
        );
    }
}

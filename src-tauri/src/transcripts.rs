//! 「回眸」本地归档。
//!
//! 数据完全在本机：`%LOCALAPPDATA%\SayAll\transcripts\v1\<applicationKey>\<YYYY-MM-DD>.json`。
//! 记录只保存本段新增文字和应用显示名；不保存输入框全文、窗口标题、文档名、网址或
//! 可执行文件路径。删除只走 Windows 回收站，失败时保留原文件。

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use sayall_core::transcripts::{
    application_key_identity_hash, is_local_date_key, is_safe_application_key,
    is_valid_application_identity_hash, sanitize_allowed_transcript_applications,
    AllowedTranscriptApplication, TranscriptDayFile, TranscriptRecord,
};
use sayall_windows::voice_recording::{is_safe_session_id, RecordingManifest};

/// 删除回调：默认走回收站；测试注入临时目录，避免测试真的动系统回收站。
pub type TrashFn = Arc<dyn Fn(&Path) -> Result<(), String> + Send + Sync>;

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptApplicationSummary {
    /// 稳定的应用条目键（最新记录的应用键或允许条目的缓存键；图标缓存命名用它）。
    pub key: String,
    /// 应用身份哈希（允许列表与前端选择/过滤用它）。
    pub identity_hash: String,
    pub name: String,
    pub count: u64,
    pub latest_ended_at_ms: i64,
    pub icon_data_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptRecordView {
    pub id: String,
    pub session_id: String,
    pub ended_at_ms: i64,
    pub local_date_key: String,
    pub utc_offset_minutes: i32,
    pub application_key: String,
    pub identity_hash: String,
    pub application_name: String,
    pub text: String,
}

/// 前端只需要知道哪条文字记录有录音，以及录音时长；不暴露文件路径。
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptRecordingView {
    pub session_id: String,
    pub ended_at_ms: i64,
    pub local_date_key: String,
    pub utc_offset_minutes: i32,
    pub application_key: Option<String>,
    pub identity_hash: Option<String>,
    pub application_name: Option<String>,
    pub duration_ms: i64,
    pub byte_count: u64,
}

/// 图标缓存格式版本。图标提取逻辑修复后必须递增，否则旧版本写坏的 PNG 会一直
/// 命中缓存，用户升级后仍看到错误的图标。
const ICON_CACHE_VERSION: &str = "v2";

/// 捕获成功后发给前端的轻量事件。**不带文字**，页面收到后重新拉快照。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptCapturedEvent {
    pub application_key: String,
    pub session_id: String,
}

/// 原始录音成功落盘后的轻量事件。没有文字捕获时也发送，页面据此静默刷新。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptRecordingFinishedEvent {
    pub session_id: String,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptHistorySnapshot {
    pub enabled: bool,
    pub audio_enabled: bool,
    pub applications: Vec<TranscriptApplicationSummary>,
    pub records: Vec<TranscriptRecordView>,
    pub recordings: Vec<TranscriptRecordingView>,
    pub total_count: u64,
    pub recent_count: u64,
    pub archive_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct ArchiveStamp {
    root_modified: Option<std::time::SystemTime>,
    audio_modified: Option<std::time::SystemTime>,
    icons_modified: Option<std::time::SystemTime>,
    audio_entry_count: usize,
    app_dirs: Vec<AppDirStamp>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AppDirStamp {
    name: String,
    modified: Option<std::time::SystemTime>,
    files: Vec<(String, u64, Option<std::time::SystemTime>)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SnapshotCacheKey {
    enabled: bool,
    audio_enabled: bool,
    allowed: Vec<AllowedTranscriptApplication>,
    archive_stamp: ArchiveStamp,
}

#[derive(Debug, Clone)]
struct SnapshotCacheEntry {
    key: SnapshotCacheKey,
    snapshot: TranscriptHistorySnapshot,
}

pub struct TranscriptStore {
    root: PathBuf,
    access: Mutex<()>,
    snapshot_cache: Mutex<Option<SnapshotCacheEntry>>,
    trash: TrashFn,
}

impl std::fmt::Debug for TranscriptStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TranscriptStore")
            .field("root", &self.root)
            .finish()
    }
}

fn read_recording_view(
    directory_name: &str,
    directory: &Path,
    allowed_hashes: Option<&BTreeSet<String>>,
) -> Option<TranscriptRecordingView> {
    let bytes = fs::read(directory.join("manifest.json")).ok()?;
    let manifest = serde_json::from_slice::<RecordingManifest>(&bytes).ok()?;
    if !manifest.validate() || manifest.session_id != directory_name {
        return None;
    }
    let identity_hash = manifest
        .application_key
        .as_deref()
        .and_then(application_key_identity_hash)
        .map(str::to_owned);
    if let Some(allowed) = allowed_hashes {
        let hash = identity_hash.as_deref()?;
        if !allowed.contains(hash) {
            return None;
        }
    }
    let wav_path = directory.join("original.wav");
    let metadata = fs::metadata(&wav_path).ok()?;
    if !metadata.is_file() || metadata.len() != manifest.byte_count {
        return None;
    }
    Some(TranscriptRecordingView {
        session_id: manifest.session_id,
        ended_at_ms: manifest.ended_at_ms,
        local_date_key: manifest.local_date_key,
        utc_offset_minutes: manifest.utc_offset_minutes,
        application_key: manifest.application_key,
        identity_hash,
        application_name: manifest.application_name,
        duration_ms: manifest.duration_ms,
        byte_count: manifest.byte_count,
    })
}

fn log_archive_read_issues(archive: &sayall_core::transcripts::TranscriptArchive) {
    if archive.skipped_files > 0 {
        sayall_windows::gatt_note(format!(
            "transcript_archive action=read phase=completed result=skipped reason=invalid_file count={}",
            archive.skipped_files
        ));
    }
    if archive.truncated {
        sayall_windows::gatt_note(
            "transcript_archive action=read phase=completed result=truncated reason=total_limit"
                .to_owned(),
        );
    }
}

impl TranscriptStore {
    pub fn new(root: PathBuf) -> Self {
        Self::with_trash(root, Arc::new(default_move_to_recycle_bin))
    }

    pub fn with_trash(root: PathBuf, trash: TrashFn) -> Self {
        Self {
            root,
            access: Mutex::new(()),
            snapshot_cache: Mutex::new(None),
            trash,
        }
    }

    /// `%LOCALAPPDATA%\SayAll\transcripts\v1`；与其他本机运行数据同目录。
    pub fn default_root() -> Result<PathBuf, String> {
        let base = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .ok_or_else(|| "读不到 LOCALAPPDATA，无法保存回眸记录".to_owned())?;
        Ok(base.join("SayAll").join("transcripts").join("v1"))
    }

    #[cfg(test)]
    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn invalidate_snapshot_cache(&self) {
        self.snapshot_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
    }

    fn cached_snapshot(&self, key: &SnapshotCacheKey) -> Option<TranscriptHistorySnapshot> {
        self.snapshot_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .filter(|entry| &entry.key == key)
            .map(|entry| entry.snapshot.clone())
    }

    fn store_snapshot_cache(&self, key: SnapshotCacheKey, snapshot: &TranscriptHistorySnapshot) {
        *self
            .snapshot_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(SnapshotCacheEntry {
            key,
            snapshot: snapshot.clone(),
        });
    }

    /// 外部改动指纹：用户在资源管理器/回收站恢复或删除归档文件时，缓存必须自动失效，
    /// 不能等应用重启。只读取允许应用目录与 audio 根目录的元数据，成本很低。
    fn archive_stamp(&self, allowed_hashes: &BTreeSet<String>) -> ArchiveStamp {
        let modified = |path: &Path| {
            fs::metadata(path)
                .ok()
                .and_then(|meta| meta.modified().ok())
        };
        let audio_root = self.audio_root();
        let mut stamp = ArchiveStamp {
            root_modified: modified(&self.root),
            audio_modified: modified(&audio_root),
            icons_modified: modified(&self.root.join("icons")),
            audio_entry_count: fs::read_dir(&audio_root)
                .map(|entries| entries.flatten().count())
                .unwrap_or(0),
            app_dirs: Vec::new(),
        };
        let Ok(entries) = fs::read_dir(&self.root) else {
            return stamp;
        };
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if !file_type.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if name == "audio" || name == "icons" {
                continue;
            }
            if !application_key_identity_hash(&name)
                .is_some_and(|hash| allowed_hashes.contains(hash))
            {
                continue;
            }
            let directory = entry.path();
            let mut files = Vec::new();
            if let Ok(day_entries) = fs::read_dir(&directory) {
                for day in day_entries.flatten() {
                    let Ok(day_type) = day.file_type() else {
                        continue;
                    };
                    if !day_type.is_file() {
                        continue;
                    }
                    let file_name = day.file_name().to_string_lossy().to_string();
                    if !file_name.ends_with(".json") {
                        continue;
                    }
                    let metadata = day.metadata().ok();
                    files.push((
                        file_name,
                        metadata.as_ref().map(|meta| meta.len()).unwrap_or(0),
                        metadata.as_ref().and_then(|meta| meta.modified().ok()),
                    ));
                }
            }
            files.sort();
            stamp.app_dirs.push(AppDirStamp {
                name,
                modified: modified(&directory),
                files,
            });
        }
        stamp
            .app_dirs
            .sort_by(|left, right| left.name.cmp(&right.name));
        stamp
    }

    /// 读取全部记录。坏文件只跳过并写日志，不删除。
    pub fn load_all(&self) -> Result<Vec<TranscriptRecord>, String> {
        let _guard = self.lock();
        self.load_all_unlocked()
    }

    pub fn append(&self, record: TranscriptRecord) -> Result<TranscriptRecord, String> {
        record
            .validate()
            .map_err(|reason| format!("记录不合法：{reason}"))?;
        let _guard = self.lock();
        let file = self.day_file_path(&record.application_key, &record.local_date_key)?;
        let mut day = if file.exists() {
            self.read_day_file(&file)?
        } else {
            TranscriptDayFile::new(
                record.application_key.clone(),
                record.application_name.clone(),
                record.local_date_key.clone(),
            )
        };
        if day.application_key != record.application_key
            || day.local_date_key != record.local_date_key
        {
            return Err("日文件身份不匹配".to_owned());
        }
        day.push(record.clone())
            .map_err(|reason| format!("追加记录失败：{reason}"))?;
        day.sort_newest_first();
        self.write_day_file(&file, &day)?;
        self.invalidate_snapshot_cache();
        Ok(record)
    }

    /// 删除单条记录。找到后先把原日文件移到回收站，再写回剩余记录。
    /// 返回是否真的找到了记录；重复调用幂等。
    pub fn delete_record(&self, id: &str) -> Result<bool, String> {
        let _guard = self.lock();
        if id.trim().is_empty() {
            return Err("记录 id 为空".to_owned());
        }
        for (_, file) in self.day_files()? {
            let mut day = match self.read_day_file(&file) {
                Ok(day) => day,
                Err(_) => continue,
            };
            let before = day.records.len();
            let session_id = day
                .records
                .iter()
                .find(|record| record.id == id)
                .map(|record| record.session_id.clone());
            day.records.retain(|record| record.id != id);
            if day.records.len() == before {
                continue;
            }
            (self.trash)(&file)?;
            if let Some(session_id) = session_id {
                self.delete_recording_dir(&session_id);
            }
            if !day.records.is_empty() {
                day.sort_newest_first();
                self.write_day_file(&file, &day)?;
            }
            self.invalidate_snapshot_cache();
            return Ok(true);
        }
        Ok(false)
    }

    /// 删除某个应用身份（允许列表里移除 App）的全部文字记录与原始录音。
    /// 同一身份可能因历史显示名不同对应多个应用键目录，全部移入回收站；幂等。
    pub fn delete_application_identity(&self, identity_hashes: &[String]) -> Result<bool, String> {
        let mut hashes: BTreeSet<String> = BTreeSet::new();
        for identity_hash in identity_hashes {
            let identity_hash = identity_hash.trim().to_ascii_lowercase();
            if !is_valid_application_identity_hash(&identity_hash) {
                return Err("应用身份不合法".to_owned());
            }
            hashes.insert(identity_hash);
        }
        if hashes.is_empty() {
            return Err("应用身份不合法".to_owned());
        }
        let _guard = self.lock();
        let mut directories = Vec::new();
        if let Ok(entries) = fs::read_dir(&self.root) {
            for entry in entries.flatten() {
                let Ok(file_type) = entry.file_type() else {
                    continue;
                };
                if !file_type.is_dir() {
                    continue;
                }
                let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                    continue;
                };
                if !is_safe_application_key(&name) {
                    continue;
                }
                if application_key_identity_hash(&name).is_some_and(|hash| hashes.contains(hash)) {
                    directories.push(entry.path());
                }
            }
        }
        let mut session_ids: BTreeSet<String> = self
            .load_all_unlocked()
            .unwrap_or_default()
            .into_iter()
            .filter(|record| {
                application_key_identity_hash(&record.application_key)
                    .is_some_and(|hash| hashes.contains(hash))
            })
            .map(|record| record.session_id)
            .collect();
        for recording in self.load_recordings() {
            let matches = recording
                .application_key
                .as_deref()
                .and_then(application_key_identity_hash)
                .is_some_and(|hash| hashes.contains(hash));
            if matches {
                session_ids.insert(recording.session_id);
            }
        }
        if directories.is_empty() && session_ids.is_empty() {
            return Ok(false);
        }
        for directory in &directories {
            (self.trash)(directory)?;
        }
        for session_id in session_ids {
            self.delete_recording_dir(&session_id);
        }
        self.invalidate_snapshot_cache();
        Ok(true)
    }

    /// 删除全部记录：`v1` 根目录整体移到回收站。
    pub fn delete_all(&self) -> Result<bool, String> {
        let _guard = self.lock();
        if !self.root.exists() {
            return Ok(false);
        }
        (self.trash)(&self.root)?;
        self.invalidate_snapshot_cache();
        Ok(true)
    }

    /// 页面快照：允许应用汇总 + 允许应用内的记录与录音索引。
    /// 关闭或未添加的 App 即使磁盘上有旧归档也不显示。
    pub fn snapshot(
        &self,
        enabled: bool,
        audio_enabled: bool,
        allowed: &[AllowedTranscriptApplication],
    ) -> TranscriptHistorySnapshot {
        let started = std::time::Instant::now();
        let allowed = sanitize_allowed_transcript_applications(allowed.to_vec());
        let allowed_hashes: BTreeSet<String> = allowed
            .iter()
            .flat_map(|application| application.all_identity_hashes().map(str::to_owned))
            .collect();
        let archive_stamp = if enabled && !allowed.is_empty() {
            self.archive_stamp(&allowed_hashes)
        } else {
            ArchiveStamp::default()
        };
        let cache_key = SnapshotCacheKey {
            enabled,
            audio_enabled,
            allowed: allowed.clone(),
            archive_stamp,
        };
        if let Some(snapshot) = self.cached_snapshot(&cache_key) {
            sayall_windows::gatt_note(format!(
                "transcript_archive action=snapshot phase=completed result=cached elapsed_ms={} records={} recordings={} allowed_count={}",
                started.elapsed().as_millis(),
                snapshot.records.len(),
                snapshot.recordings.len(),
                allowed.len()
            ));
            return snapshot;
        }
        if !enabled || allowed.is_empty() {
            // 关闭或还没有允许的 App：不扫描旧归档与录音目录（旧数据保留但不显示），
            // 避免首屏被大量历史文件/录音 manifest 拖慢。
            let snapshot = build_snapshot(
                enabled,
                audio_enabled,
                Vec::new(),
                Vec::new(),
                &allowed,
                None,
            );
            self.store_snapshot_cache(cache_key, &snapshot);
            if enabled {
                sayall_windows::gatt_note(format!(
                    "transcript_archive action=snapshot phase=completed result=passed elapsed_ms={} records=0 recordings=0 allowed_count=0",
                    started.elapsed().as_millis()
                ));
            }
            return snapshot;
        }
        let snapshot = match self.load_all_for_identities(&allowed_hashes) {
            Ok(records) => {
                let recordings = self.load_recordings_filtered(Some(&allowed_hashes));
                let mut snapshot =
                    build_snapshot(enabled, audio_enabled, records, recordings, &allowed, None);
                self.attach_icons(&mut snapshot);
                snapshot
            }
            Err(error) => {
                // 归档读取失败仍保留允许的应用列表（空计数），避免误显示「未添加 App」。
                let mut snapshot = build_snapshot(
                    enabled,
                    audio_enabled,
                    Vec::new(),
                    Vec::new(),
                    &allowed,
                    Some(error),
                );
                self.attach_icons(&mut snapshot);
                snapshot
            }
        };
        self.store_snapshot_cache(cache_key, &snapshot);
        sayall_windows::gatt_note(format!(
            "transcript_archive action=snapshot phase=completed result=passed elapsed_ms={} records={} recordings={} allowed_count={}",
            started.elapsed().as_millis(),
            snapshot.records.len(),
            snapshot.recordings.len(),
            allowed.len()
        ));
        snapshot
    }

    pub fn audio_root(&self) -> PathBuf {
        self.root.join("audio")
    }

    /// 页面用：只读取 manifest，不读取音频字节。
    pub fn load_recordings(&self) -> Vec<TranscriptRecordingView> {
        self.load_recordings_filtered(None)
    }

    /// 并行扫描录音 manifest；给定允许身份哈希时在读 WAV 元数据前跳过无关应用。
    fn load_recordings_filtered(
        &self,
        allowed_hashes: Option<&BTreeSet<String>>,
    ) -> Vec<TranscriptRecordingView> {
        let root = self.audio_root();
        let Ok(entries) = fs::read_dir(root) else {
            return Vec::new();
        };
        let directories: Vec<(String, PathBuf)> = entries
            .flatten()
            .filter_map(|entry| {
                let directory = entry.path();
                if !directory.is_dir() {
                    return None;
                }
                let directory_name = entry.file_name().to_string_lossy().to_string();
                if !is_safe_session_id(&directory_name) {
                    return None;
                }
                Some((directory_name, directory))
            })
            .collect();
        if directories.is_empty() {
            return Vec::new();
        }
        let worker_count = std::thread::available_parallelism()
            .map(|parallelism| parallelism.get().clamp(1, 8))
            .unwrap_or(4)
            .min(directories.len());
        let chunk_size = (directories.len() + worker_count - 1) / worker_count;
        let mut views = Vec::new();
        std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(worker_count);
            for chunk in directories.chunks(chunk_size) {
                handles.push(scope.spawn(move || {
                    let mut local = Vec::new();
                    for (directory_name, directory) in chunk {
                        if let Some(view) =
                            read_recording_view(directory_name, directory, allowed_hashes)
                        {
                            local.push(view);
                        }
                    }
                    local
                }));
            }
            for handle in handles {
                if let Ok(mut local) = handle.join() {
                    views.append(&mut local);
                }
            }
        });
        views.sort_by(|left, right| {
            right
                .ended_at_ms
                .cmp(&left.ended_at_ms)
                .then_with(|| left.session_id.cmp(&right.session_id))
        });
        views
    }

    pub fn read_recording(&self, session_id: &str) -> Result<Vec<u8>, String> {
        let path = self.recording_path(session_id)?;
        let metadata = fs::metadata(&path).map_err(|_| "找不到录音文件".to_owned())?;
        if metadata.len() > 32 * 1024 * 1024 {
            return Err("录音文件过大".to_owned());
        }
        fs::read(path).map_err(|_| "读取录音失败".to_owned())
    }

    pub fn export_recording(&self, session_id: &str, target: &Path) -> Result<(), String> {
        let source = self.recording_path(session_id)?;
        fs::copy(source, target)
            .map(|_| ())
            .map_err(|_| "导出录音失败".to_owned())
    }

    pub fn delete_recording(&self, session_id: &str) -> Result<bool, String> {
        if !is_safe_session_id(session_id) {
            return Ok(false);
        }
        let path = self.audio_root().join(session_id);
        if !path.exists() {
            return Ok(false);
        }
        let _guard = self.lock();
        (self.trash)(&path)?;
        self.invalidate_snapshot_cache();
        Ok(true)
    }

    fn recording_path(&self, session_id: &str) -> Result<PathBuf, String> {
        if !is_safe_session_id(session_id) {
            return Err("录音标识不合法".to_owned());
        }
        let path = self.audio_root().join(session_id).join("original.wav");
        if !path.is_file() {
            return Err("找不到录音文件".to_owned());
        }
        Ok(path)
    }

    fn delete_recording_dir(&self, session_id: &str) {
        if !is_safe_session_id(session_id) {
            return;
        }
        let path = self.audio_root().join(session_id);
        if path.exists() {
            let _ = (self.trash)(&path);
        }
    }

    /// 捕获线程只把 PNG 字节送到这里；磁盘写入留给归档线程/命令线程。
    pub fn write_icon(&self, application_key: &str, png: &[u8]) -> Result<(), String> {
        if !is_safe_application_key(application_key) {
            return Err("应用键不合法".to_owned());
        }
        if png.is_empty() {
            return Ok(());
        }
        let directory = self.root.join("icons");
        fs::create_dir_all(&directory).map_err(|error| format!("创建图标缓存失败：{error}"))?;
        let target = self.icon_path(application_key);
        if fs::metadata(&target)
            .map(|metadata| metadata.len() > 0)
            .unwrap_or(false)
        {
            return Ok(());
        }
        let temporary = directory.join(format!("{application_key}.png.tmp"));
        fs::write(&temporary, png).map_err(|error| format!("写入图标缓存失败：{error}"))?;
        replace_file(&temporary, &target).map_err(|error| format!("替换图标缓存失败：{error}"))?;
        self.invalidate_snapshot_cache();
        Ok(())
    }

    /// 图标缓存文件路径。文件名带格式版本：提取逻辑修好后旧版本写坏的图标
    /// 不会再被 `attach_icons` 当成命中而绕过重新提取（2026-11-03 教训）。
    fn icon_path(&self, application_key: &str) -> PathBuf {
        self.root
            .join("icons")
            .join(format!("{application_key}.{ICON_CACHE_VERSION}.png"))
    }

    /// 版本号之前的缓存文件名。应用没在运行时提取不到新图标，仍要用它兜底。
    fn legacy_icon_path(&self, application_key: &str) -> PathBuf {
        self.root
            .join("icons")
            .join(format!("{application_key}.png"))
    }

    fn attach_icons(&self, snapshot: &mut TranscriptHistorySnapshot) {
        for application in &mut snapshot.applications {
            if !is_safe_application_key(&application.key) {
                continue;
            }
            let path = self.icon_path(&application.key);
            let cached = fs::read(&path).ok().filter(|bytes| !bytes.is_empty());
            // 旧缓存只在「看起来是张真图标」时沿用：坏图必须重新提取，
            // 而没在运行的应用又提取不到，丢了旧图就会整列退回通用图标。
            let cached = cached.or_else(|| {
                let legacy = fs::read(self.legacy_icon_path(&application.key)).ok()?;
                if legacy.is_empty() {
                    return None;
                }
                #[cfg(windows)]
                {
                    sayall_windows::transcript_capture_windows::icon_png_is_usable(&legacy)
                        .then_some(legacy)
                }
                #[cfg(not(windows))]
                {
                    Some(legacy)
                }
            });
            let bytes = cached.or_else(|| {
                #[cfg(windows)]
                {
                    sayall_windows::transcript_capture_windows::application_icon_for_display_name(
                        &application.name,
                    )
                }
                #[cfg(not(windows))]
                {
                    None
                }
            });
            let Some(bytes) = bytes else {
                continue;
            };
            if !path.is_file() {
                let _ = self.write_icon(&application.key, &bytes);
            }
            application.icon_data_url =
                Some(format!("data:image/png;base64,{}", STANDARD.encode(bytes)));
        }
    }

    fn lock(&self) -> MutexGuard<'_, ()> {
        self.access
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn load_all_unlocked(&self) -> Result<Vec<TranscriptRecord>, String> {
        // 目录本身读不了仍要报错（页面会显示读取失败）；单个坏文件/坏子目录由
        // 共享读取器跳过并计数（`sayall_core::transcripts::read_archive` 同一份实现）。
        if self.root.exists() && fs::read_dir(&self.root).is_err() {
            return Err("读取回眸目录失败".to_owned());
        }
        let archive = sayall_core::transcripts::read_archive(&self.root);
        log_archive_read_issues(&archive);
        Ok(archive.records)
    }

    fn load_all_for_identities(
        &self,
        allowed_hashes: &BTreeSet<String>,
    ) -> Result<Vec<TranscriptRecord>, String> {
        if self.root.exists() && fs::read_dir(&self.root).is_err() {
            return Err("读取回眸目录失败".to_owned());
        }
        let archive =
            sayall_core::transcripts::read_archive_for_applications(&self.root, allowed_hashes);
        log_archive_read_issues(&archive);
        Ok(archive.records)
    }

    fn day_files(&self) -> Result<Vec<(String, PathBuf)>, String> {
        if !self.root.exists() {
            return Ok(Vec::new());
        }
        let mut files = Vec::new();
        let directories =
            fs::read_dir(&self.root).map_err(|error| format!("读取回眸目录失败：{error}"))?;
        for entry in directories {
            let entry = entry.map_err(|error| format!("读取回眸目录失败：{error}"))?;
            let application_key = entry.file_name().to_string_lossy().to_string();
            if !entry
                .file_type()
                .map_err(|error| format!("读取回眸目录失败：{error}"))?
                .is_dir()
                || !is_safe_application_key(&application_key)
            {
                continue;
            }
            let day_entries = fs::read_dir(entry.path())
                .map_err(|error| format!("读取回眸应用目录失败：{error}"))?;
            for day_entry in day_entries {
                let day_entry =
                    day_entry.map_err(|error| format!("读取回眸日期文件失败：{error}"))?;
                let file_type = day_entry
                    .file_type()
                    .map_err(|error| format!("读取回眸日期文件失败：{error}"))?;
                if !file_type.is_file() {
                    continue;
                }
                let path = day_entry.path();
                if path.extension().and_then(|extension| extension.to_str()) != Some("json") {
                    continue;
                }
                let date_key = path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .unwrap_or_default();
                if !is_local_date_key(date_key) {
                    sayall_windows::gatt_note(
                        "transcript_archive action=read phase=completed result=skipped reason=invalid_date"
                            .to_owned(),
                    );
                    continue;
                }
                files.push((application_key.clone(), path));
            }
        }
        Ok(files)
    }

    fn read_day_file(&self, path: &Path) -> Result<TranscriptDayFile, String> {
        let contents =
            fs::read_to_string(path).map_err(|error| format!("读取回眸日文件失败：{error}"))?;
        let mut day: TranscriptDayFile = serde_json::from_str(&contents)
            .map_err(|error| format!("解析回眸日文件失败：{error}"))?;
        day.validate_header()
            .map_err(|reason| format!("回眸日文件格式不支持：{reason}"))?;
        let expected_application = path
            .parent()
            .and_then(|parent| parent.file_name())
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        let expected_date = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default();
        if day.application_key != expected_application || day.local_date_key != expected_date {
            return Err("回眸日文件身份不匹配".to_owned());
        }
        day.records.retain(|record| record.validate().is_ok());
        day.records.retain(|record| {
            record.application_key == expected_application && record.local_date_key == expected_date
        });
        Ok(day)
    }

    fn write_day_file(&self, path: &Path, day: &TranscriptDayFile) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| format!("创建回眸目录失败：{error}"))?;
        }
        let contents = serde_json::to_vec_pretty(day)
            .map_err(|error| format!("序列化回眸记录失败：{error}"))?;
        let temporary = path.with_extension("json.tmp");
        fs::write(&temporary, contents)
            .map_err(|error| format!("写入回眸临时文件失败：{error}"))?;
        replace_file(&temporary, path).map_err(|error| format!("替换回眸日文件失败：{error}"))
    }

    fn day_file_path(&self, application_key: &str, date_key: &str) -> Result<PathBuf, String> {
        if !is_safe_application_key(application_key) {
            return Err("应用键不合法".to_owned());
        }
        if !is_local_date_key(date_key) {
            return Err("日期键不合法".to_owned());
        }
        Ok(self
            .root
            .join(application_key)
            .join(format!("{date_key}.json")))
    }
}

pub fn build_snapshot(
    enabled: bool,
    audio_enabled: bool,
    records: Vec<TranscriptRecord>,
    recordings: Vec<TranscriptRecordingView>,
    allowed: &[AllowedTranscriptApplication],
    archive_error: Option<String>,
) -> TranscriptHistorySnapshot {
    let now_ms = current_time_millis();
    let allowed = sanitize_allowed_transcript_applications(allowed.to_vec());
    if !enabled {
        // 总开关关闭时页面显示关闭态：旧归档留在磁盘上但不显示、不计数。
        let applications = allowed
            .iter()
            .map(|application| TranscriptApplicationSummary {
                key: application.application_key.clone(),
                identity_hash: application.identity_hash.clone(),
                name: application.name.clone(),
                count: 0,
                latest_ended_at_ms: i64::MIN,
                icon_data_url: None,
            })
            .collect();
        return TranscriptHistorySnapshot {
            enabled,
            audio_enabled,
            applications,
            records: Vec::new(),
            recordings: Vec::new(),
            total_count: 0,
            recent_count: 0,
            archive_error,
        };
    }
    let mut owner_by_hash: BTreeMap<String, String> = BTreeMap::new();
    for application in &allowed {
        for hash in application.all_identity_hashes() {
            owner_by_hash.insert(hash.to_owned(), application.identity_hash.clone());
        }
    }
    let allowed_records: Vec<TranscriptRecord> = records
        .into_iter()
        .filter(|record| {
            application_key_identity_hash(&record.application_key)
                .is_some_and(|hash| owner_by_hash.contains_key(hash))
        })
        .collect();
    let mut allowed_recordings: Vec<TranscriptRecordingView> = recordings
        .into_iter()
        .filter(|recording| {
            recording
                .application_key
                .as_deref()
                .and_then(application_key_identity_hash)
                .is_some_and(|hash| owner_by_hash.contains_key(hash))
        })
        .collect();
    for recording in &mut allowed_recordings {
        recording.identity_hash = recording
            .application_key
            .as_deref()
            .and_then(application_key_identity_hash)
            .and_then(|hash| owner_by_hash.get(hash).cloned());
    }

    let mut applications: BTreeMap<String, TranscriptApplicationSummary> = allowed
        .iter()
        .map(|application| {
            (
                application.identity_hash.clone(),
                TranscriptApplicationSummary {
                    key: application.application_key.clone(),
                    identity_hash: application.identity_hash.clone(),
                    name: application.name.clone(),
                    count: 0,
                    latest_ended_at_ms: i64::MIN,
                    icon_data_url: None,
                },
            )
        })
        .collect();
    let mut views = Vec::with_capacity(allowed_records.len());
    let mut recent_count = 0u64;
    for record in &allowed_records {
        if record.ended_at_ms >= now_ms.saturating_sub(sayall_core::RECENT_WINDOW_MS) {
            recent_count += 1;
        }
        let identity_hash = application_key_identity_hash(&record.application_key)
            .and_then(|hash| owner_by_hash.get(hash).cloned())
            .unwrap_or_default();
        if let Some(entry) = applications.get_mut(&identity_hash) {
            entry.count += 1;
            if record.ended_at_ms >= entry.latest_ended_at_ms {
                // 应用改名时保留最近一条记录的名字，更符合用户预期。
                entry.name = record.application_name.clone();
                entry.key = record.application_key.clone();
                entry.latest_ended_at_ms = record.ended_at_ms;
            }
        }
        views.push(TranscriptRecordView {
            id: record.id.clone(),
            session_id: record.session_id.clone(),
            ended_at_ms: record.ended_at_ms,
            local_date_key: record.local_date_key.clone(),
            utc_offset_minutes: record.utc_offset_minutes,
            application_key: record.application_key.clone(),
            identity_hash,
            application_name: record.application_name.clone(),
            text: record.original_transcript.clone(),
        });
    }
    let text_sessions: BTreeSet<&str> = allowed_records
        .iter()
        .map(|record| record.session_id.as_str())
        .collect();
    let orphan_recordings: Vec<&TranscriptRecordingView> = allowed_recordings
        .iter()
        .filter(|recording| !text_sessions.contains(recording.session_id.as_str()))
        .collect();
    for recording in &orphan_recordings {
        if recording.ended_at_ms >= now_ms.saturating_sub(sayall_core::RECENT_WINDOW_MS) {
            recent_count += 1;
        }
        let Some(identity_hash) = recording.identity_hash.as_deref() else {
            continue;
        };
        let Some(entry) = applications.get_mut(identity_hash) else {
            continue;
        };
        entry.count += 1;
        if recording.ended_at_ms >= entry.latest_ended_at_ms {
            if let Some(name) = recording
                .application_name
                .as_deref()
                .filter(|name| !name.trim().is_empty())
            {
                entry.name = name.to_owned();
            }
            if let Some(key) = recording.application_key.as_deref() {
                entry.key = key.to_owned();
            }
            entry.latest_ended_at_ms = recording.ended_at_ms;
        }
    }
    let total_count = allowed_records.len() as u64 + orphan_recordings.len() as u64;
    let mut applications: Vec<_> = applications.into_values().collect();
    applications.sort_by(|left, right| {
        right
            .latest_ended_at_ms
            .cmp(&left.latest_ended_at_ms)
            .then_with(|| left.name.cmp(&right.name))
    });
    TranscriptHistorySnapshot {
        enabled,
        audio_enabled,
        applications,
        records: views,
        recordings: allowed_recordings,
        total_count,
        recent_count,
        archive_error,
    }
}

fn current_time_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

#[cfg(windows)]
fn replace_file(source: &Path, target: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };

    let source_wide: Vec<u16> = source
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let target_wide: Vec<u16> = target
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        MoveFileExW(
            PCWSTR(source_wide.as_ptr()),
            PCWSTR(target_wide.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    }
    .map_err(|error| std::io::Error::other(error.to_string()))
}

#[cfg(not(windows))]
fn replace_file(source: &Path, target: &Path) -> std::io::Result<()> {
    fs::rename(source, target)
}

#[cfg(windows)]
pub fn default_move_to_recycle_bin(path: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::{
        SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FO_DELETE,
        SHFILEOPSTRUCTW,
    };

    if !path.exists() {
        return Ok(());
    }
    let mut from: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .chain(std::iter::once(0))
        .collect();
    let mut operation: SHFILEOPSTRUCTW = unsafe { std::mem::zeroed() };
    operation.wFunc = FO_DELETE;
    operation.pFrom = PCWSTR(from.as_mut_ptr());
    operation.fFlags = (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI).0 as u16;
    let code = unsafe { SHFileOperationW(&mut operation) };
    if code != 0 || operation.fAnyOperationsAborted.as_bool() {
        return Err(format!("移到回收站失败（code={code}）"));
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn default_move_to_recycle_bin(path: &Path) -> Result<(), String> {
    let _ = path;
    Err("当前平台不支持回收站删除".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sayall_core::transcripts::{
        application_identity_hash, application_key, CAPTURE_METHOD_VERSION,
        TRANSCRIPT_SCHEMA_VERSION,
    };
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_ID: AtomicU64 = AtomicU64::new(1);

    struct TempRoot {
        path: PathBuf,
    }

    impl TempRoot {
        fn new(name: &str) -> Self {
            let unique = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "sayall-transcripts-{name}-{}-{unique}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn record(id: &str, text: &str, key: &str, date: &str) -> TranscriptRecord {
        TranscriptRecord {
            schema_version: TRANSCRIPT_SCHEMA_VERSION,
            id: id.to_owned(),
            session_id: format!("session-{id}"),
            started_at_ms: 1_000,
            ended_at_ms: 2_000,
            local_date_key: date.to_owned(),
            utc_offset_minutes: 480,
            application_key: key.to_owned(),
            application_name: "Chrome".to_owned(),
            source: sayall_core::TranscriptSource::BluetoothRemote,
            original_transcript: text.to_owned(),
            capture_method_version: CAPTURE_METHOD_VERSION,
        }
    }

    fn store(root: &TempRoot, trash_dir: &Path) -> TranscriptStore {
        let trash_dir = trash_dir.to_path_buf();
        TranscriptStore::with_trash(
            root.path.join("v1"),
            Arc::new(move |path: &Path| {
                fs::create_dir_all(&trash_dir).map_err(|error| error.to_string())?;
                let target = trash_dir.join(format!(
                    "{}-{}",
                    path.file_name().unwrap().to_string_lossy(),
                    NEXT_ID.fetch_add(1, Ordering::Relaxed)
                ));
                fs::rename(path, &target).map_err(|error| error.to_string())
            }),
        )
    }

    fn allowed_for(application_key: &str, name: &str) -> AllowedTranscriptApplication {
        let identity_hash = application_key_identity_hash(application_key)
            .expect("测试应用键需带 16 位身份哈希")
            .to_owned();
        AllowedTranscriptApplication {
            identity_hash: identity_hash.clone(),
            name: name.to_owned(),
            application_key: application_key.to_owned(),
            identity_hashes: vec![identity_hash],
            aumid: None,
        }
    }

    #[test]
    fn appends_and_loads_records_by_application_and_date() {
        let root = TempRoot::new("append");
        let trash = root.path.join("trash");
        let store = store(&root, &trash);
        let key = application_key("chrome.exe", "Chrome");
        store
            .append(record("id-1", "第一条", &key, "2026-10-25"))
            .unwrap();
        store
            .append(record("id-2", "第二条", &key, "2026-10-25"))
            .unwrap();
        let loaded = store.load_all().unwrap();
        assert_eq!(loaded.len(), 2);
        assert!(store.root().join(&key).join("2026-10-25.json").is_file());
    }

    #[test]
    fn duplicate_append_is_idempotent() {
        let root = TempRoot::new("duplicate");
        let trash = root.path.join("trash");
        let store = store(&root, &trash);
        let key = application_key("chrome.exe", "Chrome");
        let item = record("id-1", "第一条", &key, "2026-10-25");
        store.append(item.clone()).unwrap();
        store.append(item).unwrap();
        assert_eq!(store.load_all().unwrap().len(), 1);
    }

    #[test]
    fn bad_day_file_is_skipped_without_deleting_it() {
        let root = TempRoot::new("bad-file");
        let trash = root.path.join("trash");
        let store = store(&root, &trash);
        let key = application_key("chrome.exe", "Chrome");
        let directory = store.root().join(&key);
        fs::create_dir_all(&directory).unwrap();
        let file = directory.join("2026-10-25.json");
        fs::write(&file, "{not json").unwrap();
        assert!(store.load_all().unwrap().is_empty());
        assert!(file.exists());
    }

    #[test]
    fn deleting_one_record_moves_old_file_to_trash_and_rewrites_rest() {
        let root = TempRoot::new("delete-one");
        let trash = root.path.join("trash");
        let store = store(&root, &trash);
        let key = application_key("chrome.exe", "Chrome");
        store
            .append(record("id-1", "第一条", &key, "2026-10-25"))
            .unwrap();
        store
            .append(record("id-2", "第二条", &key, "2026-10-25"))
            .unwrap();

        assert!(store.delete_record("id-1").unwrap());
        assert_eq!(store.load_all().unwrap().len(), 1);
        let trashed = fs::read_dir(&trash).unwrap().count();
        assert_eq!(trashed, 1);
        assert!(!store.delete_record("missing").unwrap());
    }

    #[test]
    fn deleting_application_and_all_use_trash() {
        let root = TempRoot::new("delete-app");
        let trash = root.path.join("trash");
        let store = store(&root, &trash);
        let chrome = application_key("chrome.exe", "Chrome");
        let wechat = application_key("weixin.exe", "微信");
        store
            .append(record("id-1", "第一条", &chrome, "2026-10-25"))
            .unwrap();
        store
            .append(record("id-2", "第二条", &wechat, "2026-10-25"))
            .unwrap();

        let chrome_identity = application_key_identity_hash(&chrome)
            .expect("valid identity hash")
            .to_owned();
        assert!(store
            .delete_application_identity(&[chrome_identity])
            .unwrap());
        assert_eq!(store.load_all().unwrap().len(), 1);
        assert!(store.delete_all().unwrap());
        assert!(store.load_all().unwrap().is_empty());
        assert_eq!(fs::read_dir(&trash).unwrap().count(), 2);
    }

    #[test]
    fn rejects_unsafe_application_keys() {
        let root = TempRoot::new("unsafe");
        let trash = root.path.join("trash");
        let store = store(&root, &trash);
        assert!(store
            .delete_application_identity(&["../escape".to_owned()])
            .is_err());
        assert!(store
            .append(record("id-1", "第一条", "../escape", "2026-10-25"))
            .is_err());
    }

    #[test]
    fn snapshot_counts_applications_and_records() {
        let root = TempRoot::new("snapshot");
        let trash = root.path.join("trash");
        let store = store(&root, &trash);
        let chrome = application_key("chrome.exe", "Chrome");
        let notepad = application_key("notepad.exe", "记事本");
        store
            .append(record("id-1", "第一条", &chrome, "2026-10-25"))
            .unwrap();
        store
            .append(record("id-2", "第二条", &notepad, "2026-10-25"))
            .unwrap();
        let allowed = [
            allowed_for(&chrome, "Chrome"),
            allowed_for(&notepad, "记事本"),
        ];
        let snapshot = store.snapshot(true, false, &allowed);
        assert!(snapshot.enabled);
        assert_eq!(snapshot.total_count, 2);
        assert_eq!(snapshot.applications.len(), 2);
        assert_eq!(snapshot.records.len(), 2);

        // 未在允许列表里的旧归档不显示；关闭开关时也不显示任何记录。
        let hidden = store.snapshot(true, false, &allowed[..1]);
        assert_eq!(hidden.total_count, 1);
        assert_eq!(hidden.applications.len(), 1);
        assert_eq!(
            hidden.applications[0].identity_hash,
            allowed[0].identity_hash
        );
        let off = store.snapshot(false, false, &allowed);
        assert_eq!(off.total_count, 0);
        assert!(off.records.is_empty());
        assert_eq!(off.applications.len(), 2);
        assert_eq!(off.applications[0].count, 0);
    }

    #[test]
    fn snapshot_cache_detects_external_file_restore_without_invalidation() {
        let root = TempRoot::new("external-restore");
        let trash = root.path.join("trash");
        let store = store(&root, &trash);
        let chrome = application_key("chrome.exe", "Chrome");
        store
            .append(record("id-1", "第一条", &chrome, "2026-10-25"))
            .unwrap();
        let allowed = [allowed_for(&chrome, "Chrome")];
        assert_eq!(store.snapshot(true, false, &allowed).records.len(), 1);
        assert_eq!(store.snapshot(true, false, &allowed).records.len(), 1);

        let day_file = store.root().join(&chrome).join("2026-10-25.json");
        let recycle_backup = root.path.join("recycle-2026-10-25.json");
        fs::rename(&day_file, &recycle_backup).unwrap();
        let removed = store.snapshot(true, false, &allowed);
        assert_eq!(removed.records.len(), 0);

        fs::rename(&recycle_backup, &day_file).unwrap();
        let restored = store.snapshot(true, false, &allowed);
        assert_eq!(restored.records.len(), 1);
        assert_eq!(restored.records[0].text, "第一条");
    }

    #[test]
    fn snapshot_cache_detects_external_recording_restore_without_invalidation() {
        let root = TempRoot::new("external-recording-restore");
        let trash = root.path.join("trash");
        let store = store(&root, &trash);
        let chrome = application_key("chrome.exe", "Chrome");
        let session_id = "11111111-2222-3333-4444-555555555555";
        let audio_dir = store.audio_root().join(session_id);
        fs::create_dir_all(&audio_dir).unwrap();
        let manifest = RecordingManifest {
            schema_version: 1,
            session_id: session_id.to_owned(),
            started_at_ms: 1_000,
            ended_at_ms: 2_000,
            local_date_key: "2026-10-25".to_owned(),
            utc_offset_minutes: 480,
            application_key: Some(chrome.clone()),
            application_name: Some("Chrome".to_owned()),
            duration_ms: 1_000,
            byte_count: 3_200,
            format: "wav-pcm-s16le".to_owned(),
            sample_rate: 16_000,
            channels: 1,
        };
        fs::write(
            audio_dir.join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        fs::write(audio_dir.join("original.wav"), vec![0u8; 3_200]).unwrap();
        let allowed = [allowed_for(&chrome, "Chrome")];
        assert_eq!(store.snapshot(true, true, &allowed).recordings.len(), 1);

        let recycle_backup = root.path.join("recycle-audio");
        fs::rename(&audio_dir, &recycle_backup).unwrap();
        assert_eq!(store.snapshot(true, true, &allowed).recordings.len(), 0);

        fs::rename(&recycle_backup, &audio_dir).unwrap();
        assert_eq!(store.snapshot(true, true, &allowed).recordings.len(), 1);
    }

    #[test]
    fn snapshot_hides_restricted_applications_even_if_listed() {
        let root = TempRoot::new("restricted-allowed");
        let trash = root.path.join("trash");
        let store = store(&root, &trash);
        let chrome = application_key("chrome.exe", "Chrome");
        let wechat = application_key("weixin.exe", "微信");
        store
            .append(record("id-1", "第一条", &chrome, "2026-10-25"))
            .unwrap();
        store
            .append(record("id-2", "第二条", &wechat, "2026-10-25"))
            .unwrap();
        let allowed = [
            allowed_for(&chrome, "Chrome"),
            allowed_for(&wechat, "微信"),
            allowed_for(&application_key("workbuddy.exe", "WorkBuddy"), "WorkBuddy"),
        ];
        let snapshot = store.snapshot(true, false, &allowed);
        assert_eq!(snapshot.total_count, 1);
        assert_eq!(snapshot.records.len(), 1);
        assert_eq!(snapshot.applications.len(), 1);
        assert_eq!(snapshot.applications[0].name, "Chrome");
        assert!(!snapshot
            .records
            .iter()
            .any(|item| item.application_key == wechat));
    }

    #[test]
    fn snapshot_keeps_zero_record_allowed_applications() {
        let root = TempRoot::new("zero-record-allowed");
        let trash = root.path.join("trash");
        let store = store(&root, &trash);
        let chrome = application_key("chrome.exe", "Chrome");
        store
            .append(record("id-1", "第一条", &chrome, "2026-10-25"))
            .unwrap();
        let notepad = application_key("notepad.exe", "记事本");
        let allowed = [
            allowed_for(&chrome, "Chrome"),
            allowed_for(&notepad, "记事本"),
        ];
        let snapshot = store.snapshot(true, false, &allowed);
        assert_eq!(snapshot.total_count, 1);
        assert_eq!(snapshot.applications.len(), 2);
        let notepad_entry = snapshot
            .applications
            .iter()
            .find(|application| application.name == "记事本")
            .expect("zero-record allowed app");
        assert_eq!(notepad_entry.count, 0);
        assert_eq!(notepad_entry.key, notepad);
    }

    #[test]
    fn icon_cache_is_attached_as_a_png_data_url() {
        let root = TempRoot::new("icons");
        let trash = root.path.join("trash");
        let store = store(&root, &trash);
        let chrome = application_key("chrome.exe", "Chrome");
        store
            .append(record("id-1", "第一条", &chrome, "2026-10-25"))
            .unwrap();
        store.write_icon(&chrome, b"fake-png").unwrap();
        assert!(store.icon_path(&chrome).is_file());

        let snapshot = store.snapshot(true, false, &[allowed_for(&chrome, "Chrome")]);
        assert_eq!(
            snapshot.applications[0].icon_data_url.as_deref(),
            Some("data:image/png;base64,ZmFrZS1wbmc=")
        );
    }

    /// 回归：旧版本把坏图标写进 `{key}.png` 后永不复检，修好提取逻辑也没用。
    /// 缓存文件名带版本号后，旧文件不再命中，会重新提取。
    #[test]
    fn icon_cache_ignores_files_written_by_older_versions() {
        let root = TempRoot::new("icons-legacy");
        let trash = root.path.join("trash");
        let store = store(&root, &trash);
        let key = application_key("legacy-icon-test.exe", "LegacyIconTest");
        let mut entry = record("id-1", "第一条", &key, "2026-10-25");
        // 用不会命中任何运行中进程的名字，避免回退提取给出真实图标。
        entry.application_name = "LegacyIconTest".to_owned();
        store.append(entry).unwrap();
        let directory = store.root().join("icons");
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join(format!("{key}.png")), b"legacy-broken-icon").unwrap();

        let snapshot = store.snapshot(true, false, &[allowed_for(&key, "LegacyIconTest")]);
        assert_eq!(snapshot.applications[0].icon_data_url, None);
    }

    /// 4×4 RGBA，16 种颜色、带透明：一张「旧版本写下的、还能用」的图标缓存。
    const COLORFUL_ICON_PNG: &[u8] = &[
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 4, 0, 0, 0, 4, 8, 6,
        0, 0, 0, 169, 241, 158, 126, 0, 0, 0, 44, 73, 68, 65, 84, 120, 218, 109, 202, 177, 9, 0,
        64, 12, 195, 64, 25, 50, 135, 39, 241, 254, 107, 57, 197, 23, 223, 164, 18, 7, 18, 208, 96,
        5, 55, 88, 67, 44, 112, 225, 117, 200, 7, 215, 177, 125, 93, 11, 56, 16, 21, 52, 176, 0, 0,
        0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];

    /// 升级后不能把旧缓存一律作废：应用没在运行时提取不到图标，
    /// 全部退回通用图标是新的可见回归（记事本记录就是这种情况）。
    #[test]
    fn usable_legacy_icon_is_reused_and_migrated() {
        let root = TempRoot::new("icons-legacy-good");
        let trash = root.path.join("trash");
        let store = store(&root, &trash);
        let key = application_key("legacy-icon-good.exe", "LegacyIconGood");
        let mut entry = record("id-1", "第一条", &key, "2026-10-25");
        entry.application_name = "LegacyIconGood".to_owned();
        store.append(entry).unwrap();
        let directory = store.root().join("icons");
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join(format!("{key}.png")), COLORFUL_ICON_PNG).unwrap();

        let snapshot = store.snapshot(true, false, &[allowed_for(&key, "LegacyIconGood")]);
        let icon = snapshot.applications[0]
            .icon_data_url
            .as_deref()
            .expect("旧缓存应被沿用");
        assert!(icon.starts_with("data:image/png;base64,iVBORw0KGgo"));
        // 迁移：旧缓存被写成新版本文件名，之后不再走可用性判定。
        assert!(store.icon_path(&key).is_file());
    }

    #[test]
    fn recordings_are_indexed_read_exported_and_deleted_without_paths_in_snapshot() {
        let root = TempRoot::new("recordings");
        let trash = root.path.join("trash");
        let store = store(&root, &trash);
        let session_id = "123e4567-e89b-12d3-a456-426614174000";
        let chrome = application_key("chrome.exe", "Chrome");
        let directory = store.audio_root().join(session_id);
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("original.wav"), vec![0u8; 100]).unwrap();
        let manifest = RecordingManifest {
            schema_version: 1,
            session_id: session_id.to_owned(),
            started_at_ms: 1_000,
            ended_at_ms: 2_000,
            local_date_key: "2026-10-25".to_owned(),
            utc_offset_minutes: 480,
            application_key: Some(chrome.clone()),
            application_name: Some("Chrome".to_owned()),
            duration_ms: 1_000,
            byte_count: 3_244,
            format: "wav-pcm-s16le".to_owned(),
            sample_rate: 16_000,
            channels: 1,
        };
        fs::write(
            directory.join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();

        assert!(store.load_recordings().is_empty());
        fs::write(directory.join("original.wav"), vec![0u8; 3_244]).unwrap();

        let snapshot = store.snapshot(true, true, &[allowed_for(&chrome, "Chrome")]);
        assert!(snapshot.audio_enabled);
        assert_eq!(snapshot.recordings.len(), 1);
        assert_eq!(snapshot.recordings[0].session_id, session_id);
        assert_eq!(
            snapshot.recordings[0].identity_hash.as_deref(),
            Some(application_key_identity_hash(&chrome).expect("valid identity hash"))
        );
        assert_eq!(store.read_recording(session_id).unwrap().len(), 3_244);

        let exported = root.path.join("export.wav");
        store.export_recording(session_id, &exported).unwrap();
        assert_eq!(fs::read(exported).unwrap().len(), 3_244);

        assert!(store.delete_recording(session_id).unwrap());
        assert!(!directory.exists());
        assert!(store.load_recordings().is_empty());
    }

    fn write_test_recording(
        store: &TranscriptStore,
        session_id: &str,
        ended_at_ms: i64,
        application_key: Option<&str>,
        application_name: Option<&str>,
    ) {
        let directory = store.audio_root().join(session_id);
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("original.wav"), vec![0u8; 3_244]).unwrap();
        let manifest = RecordingManifest {
            schema_version: 1,
            session_id: session_id.to_owned(),
            started_at_ms: ended_at_ms - 1_000,
            ended_at_ms,
            local_date_key: "2026-10-26".to_owned(),
            utc_offset_minutes: 480,
            application_key: application_key.map(str::to_owned),
            application_name: application_name.map(str::to_owned),
            duration_ms: 1_000,
            byte_count: 3_244,
            format: "wav-pcm-s16le".to_owned(),
            sample_rate: 16_000,
            channels: 1,
        };
        fs::write(
            directory.join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn snapshot_includes_recording_only_entries_and_hides_unallowed_or_unknown() {
        let root = TempRoot::new("recording-only-snapshot");
        let trash = root.path.join("trash");
        let store = store(&root, &trash);
        let now = current_time_millis();
        let notepad_session = "123e4567-e89b-12d3-a456-426614174010";
        let unknown = "123e4567-e89b-12d3-a456-426614174011";
        let notepad_key = application_key("notepad.exe", "记事本");
        write_test_recording(
            &store,
            notepad_session,
            now - 1_000,
            Some(&notepad_key),
            Some("记事本"),
        );
        write_test_recording(&store, unknown, now - 2_000, None, None);

        let snapshot = store.snapshot(true, true, &[allowed_for(&notepad_key, "记事本")]);
        assert_eq!(snapshot.recordings.len(), 1);
        assert_eq!(snapshot.total_count, 1);
        assert_eq!(snapshot.recent_count, 1);
        let notepad_app = snapshot
            .applications
            .iter()
            .find(|application| application.key == notepad_key)
            .expect("notepad app");
        assert_eq!(notepad_app.name, "记事本");
        assert_eq!(notepad_app.count, 1);
        let view = snapshot
            .recordings
            .iter()
            .find(|recording| recording.session_id == notepad_session)
            .expect("notepad recording");
        assert_eq!(view.application_key.as_deref(), Some(notepad_key.as_str()));
        assert_eq!(view.application_name.as_deref(), Some("记事本"));
        assert_eq!(view.local_date_key, "2026-10-26");
        assert_eq!(view.ended_at_ms, now - 1_000);
    }

    #[test]
    fn deleting_recording_only_application_removes_its_audio() {
        let root = TempRoot::new("delete-recording-only-app");
        let trash = root.path.join("trash");
        let store = store(&root, &trash);
        let now = current_time_millis();
        let wechat = "123e4567-e89b-12d3-a456-426614174012";
        let unknown = "123e4567-e89b-12d3-a456-426614174013";
        let wechat_key = application_key("weixin.exe", "Weixin");
        write_test_recording(&store, wechat, now - 1_000, Some(&wechat_key), Some("微信"));
        write_test_recording(&store, unknown, now - 2_000, None, None);

        let wechat_identity = application_key_identity_hash(&wechat_key)
            .expect("valid identity hash")
            .to_owned();
        assert!(store
            .delete_application_identity(&[wechat_identity])
            .unwrap());
        assert!(!store.audio_root().join(wechat).exists());
        assert!(store.audio_root().join(unknown).exists());
    }

    #[test]
    fn deleting_allowed_application_identity_removes_text_and_audio_together() {
        let root = TempRoot::new("delete-identity-app");
        let trash = root.path.join("trash");
        let store = store(&root, &trash);
        let chrome = application_key("chrome.exe", "Chrome");
        let notepad = application_key("notepad.exe", "记事本");
        let identity_hash = application_key_identity_hash(&chrome)
            .expect("valid identity hash")
            .to_owned();
        let chrome_session = "123e4567-e89b-12d3-a456-426614174020";
        let mut item = record("id-chrome", "Chrome 记录", &chrome, "2026-10-25");
        item.session_id = chrome_session.to_owned();
        store.append(item).unwrap();
        store
            .append(record("id-notepad", "记事本记录", &notepad, "2026-10-25"))
            .unwrap();
        let now = current_time_millis();
        write_test_recording(
            &store,
            chrome_session,
            now - 1_000,
            Some(&chrome),
            Some("Chrome"),
        );
        write_test_recording(
            &store,
            "123e4567-e89b-12d3-a456-426614174021",
            now - 2_000,
            Some(&chrome),
            Some("Chrome"),
        );

        assert!(store.delete_application_identity(&[identity_hash]).unwrap());
        let remaining = store.load_all().unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].application_key, notepad);
        assert!(!store.audio_root().join(chrome_session).exists());
        assert!(!store
            .audio_root()
            .join("123e4567-e89b-12d3-a456-426614174021")
            .exists());
        assert!(store
            .delete_application_identity(&["not-a-hash".to_owned()])
            .is_err());
    }

    #[test]
    fn deleting_text_record_also_removes_its_recording() {
        let root = TempRoot::new("delete-linked-recording");
        let trash = root.path.join("trash");
        let store = store(&root, &trash);
        let key = application_key("notepad.exe", "记事本");
        let session_id = "123e4567-e89b-12d3-a456-426614174001";
        let mut item = record("id-audio", "带录音的记录", &key, "2026-10-25");
        item.session_id = session_id.to_owned();
        store.append(item).unwrap();
        let directory = store.audio_root().join(session_id);
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("original.wav"), vec![0u8; 100]).unwrap();
        fs::write(
            directory.join("manifest.json"),
            serde_json::to_vec(&RecordingManifest {
                schema_version: 1,
                session_id: session_id.to_owned(),
                started_at_ms: 1_000,
                ended_at_ms: 2_000,
                local_date_key: "2026-10-25".to_owned(),
                utc_offset_minutes: 480,
                application_key: None,
                application_name: None,
                duration_ms: 1_000,
                byte_count: 100,
                format: "wav-pcm-s16le".to_owned(),
                sample_rate: 16_000,
                channels: 1,
            })
            .unwrap(),
        )
        .unwrap();

        assert!(store.delete_record("id-audio").unwrap());
        assert!(!directory.exists());
        assert!(store.load_recordings().is_empty());
    }

    #[test]
    fn snapshot_keeps_text_out_of_application_name_and_limits_are_applied() {
        let key = application_key("chrome.exe", "Chrome");
        let records = vec![record("id-1", "只有正文", &key, "2026-10-25")];
        let snapshot = build_snapshot(
            true,
            false,
            records,
            Vec::new(),
            &[allowed_for(&key, "Chrome")],
            None,
        );
        assert_eq!(snapshot.applications[0].name, "Chrome");
        assert_eq!(snapshot.records[0].text, "只有正文");
        assert!(sayall_core::MAX_TRANSCRIPT_CHARS > 0);
        assert_eq!(sayall_core::TRANSCRIPT_FORMAT_VERSION, 1);
    }

    #[test]
    fn reads_only_safe_json_files() {
        let root = TempRoot::new("safe-json");
        let trash = root.path.join("trash");
        let store = store(&root, &trash);
        let key = application_key("chrome.exe", "Chrome");
        let directory = store.root().join(&key);
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("not-a-date.json"), "{}").unwrap();
        fs::write(directory.join("2026-10-25.txt"), "{}").unwrap();
        assert!(store.load_all().unwrap().is_empty());
    }

    #[test]
    fn snapshot_maps_alias_identity_hashes_into_the_allowed_application() {
        let root = TempRoot::new("alias-identity");
        let trash = root.path.join("trash");
        let store = store(&root, &trash);
        let legacy_key = application_key("chrome.exe", "Chrome");
        let legacy_identity = application_key_identity_hash(&legacy_key)
            .expect("legacy identity hash")
            .to_owned();
        let primary_identity = application_identity_hash("Chrome");
        let allowed = AllowedTranscriptApplication {
            identity_hash: primary_identity.clone(),
            name: "Chrome 浏览器".to_owned(),
            application_key: application_key("Chrome", "Chrome"),
            identity_hashes: vec![primary_identity.clone(), legacy_identity.clone()],
            aumid: Some("Chrome".to_owned()),
        };
        store
            .append(record("id-1", "旧 Chrome 记录", &legacy_key, "2026-10-25"))
            .unwrap();

        let snapshot = store.snapshot(true, false, &[allowed]);
        assert_eq!(snapshot.total_count, 1);
        assert_eq!(snapshot.records.len(), 1);
        assert_eq!(snapshot.records[0].identity_hash, primary_identity);
        assert_eq!(snapshot.applications.len(), 1);
        assert_eq!(snapshot.applications[0].identity_hash, primary_identity);
        assert_eq!(snapshot.applications[0].count, 1);
        assert_eq!(snapshot.applications[0].key, legacy_key);

        // 移除 App 时按主身份 + 别名一起删除历史归档。
        assert!(store
            .delete_application_identity(&[primary_identity, legacy_identity])
            .unwrap());
        assert!(store.load_all().unwrap().is_empty());
    }

    #[test]
    fn snapshot_skips_archive_scan_when_disabled_or_without_allowed_apps() {
        let root = TempRoot::new("skip-archive-scan");
        let store = TranscriptStore::new(root.path.join("v1"));
        // 归档根故意放成普通文件：如果进扫描会得到 archive_error。
        fs::write(store.root(), b"not a directory").unwrap();
        let allowed = allowed_for(&application_key("chrome.exe", "Chrome"), "Chrome");

        let disabled_empty = store.snapshot(false, false, &[]);
        assert!(disabled_empty.archive_error.is_none());
        assert_eq!(disabled_empty.total_count, 0);
        let disabled_allowed = store.snapshot(false, false, &[allowed.clone()]);
        assert!(disabled_allowed.archive_error.is_none());
        assert_eq!(disabled_allowed.applications.len(), 1);
        assert_eq!(disabled_allowed.applications[0].count, 0);
        let enabled_no_allowed = store.snapshot(true, false, &[]);
        assert!(enabled_no_allowed.archive_error.is_none());
        assert_eq!(enabled_no_allowed.total_count, 0);
        assert!(enabled_no_allowed.applications.is_empty());
    }

    #[test]
    fn snapshot_error_is_reported_without_dropping_the_page() {
        let snapshot = build_snapshot(
            true,
            false,
            Vec::new(),
            Vec::new(),
            &[],
            Some("read failed".to_owned()),
        );
        assert!(snapshot.enabled);
        assert_eq!(snapshot.archive_error.as_deref(), Some("read failed"));
        assert!(snapshot.records.is_empty());
    }
}

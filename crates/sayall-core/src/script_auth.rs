//! 本机脚本授权（对齐 Mac `LocalScriptAuthorization`）。
//!
//! - 默认关闭；开启后仅允许执行「已授权当前内容」的脚本步骤。
//! - 指纹绑定步骤 ID、动作、解释器与精确源码：改动任意一项都需要重新授权。
//! - 授权状态只保存在本机独立文件（`script-authorization.json`），绝不进入组合动作定义、
//!   日志或导出文件；导入组合动作后调用 [`ScriptAuthorization::revoke_all`] 撤销全部授权。

use crate::macros::MacroStep;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

/// 授权文件体积上限（损坏/异常大文件按默认关闭处理）。
const MAX_AUTHORIZATION_FILE_BYTES: u64 = 256 * 1024;
/// 已授权指纹上限（防止文件无限增长）。
const MAX_APPROVED_FINGERPRINTS: usize = 4096;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ScriptAuthorizationDocument {
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    approved: BTreeSet<String>,
}

/// 本机脚本授权存储：内存状态 + 可选持久化路径。
pub struct ScriptAuthorization {
    document: RwLock<ScriptAuthorizationDocument>,
    path: RwLock<Option<PathBuf>>,
}

impl std::fmt::Debug for ScriptAuthorization {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let document = self
            .document
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        formatter
            .debug_struct("ScriptAuthorization")
            .field("enabled", &document.enabled)
            .field("approved", &document.approved.len())
            .field(
                "persistent",
                &self.path.read().map(|p| p.is_some()).unwrap_or(false),
            )
            .finish()
    }
}

impl Default for ScriptAuthorization {
    fn default() -> Self {
        Self::in_memory()
    }
}

impl ScriptAuthorization {
    /// 仅内存（测试/平台启动早期）；不读写文件。
    pub fn in_memory() -> Self {
        Self {
            document: RwLock::new(ScriptAuthorizationDocument::default()),
            path: RwLock::new(None),
        }
    }

    /// 绑定持久化路径并读取现有内容（文件缺失或损坏按默认关闭处理）。
    pub fn bind_path(&self, path: PathBuf) {
        let document = Self::read_document(&path);
        *self
            .document
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = document;
        *self
            .path
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(path);
    }

    fn read_document(path: &Path) -> ScriptAuthorizationDocument {
        let Ok(metadata) = std::fs::metadata(path) else {
            return ScriptAuthorizationDocument::default();
        };
        if !metadata.is_file() || metadata.len() > MAX_AUTHORIZATION_FILE_BYTES {
            return ScriptAuthorizationDocument::default();
        }
        let Ok(bytes) = std::fs::read(path) else {
            return ScriptAuthorizationDocument::default();
        };
        let Ok(mut document) = serde_json::from_slice::<ScriptAuthorizationDocument>(&bytes) else {
            return ScriptAuthorizationDocument::default();
        };
        if document.approved.len() > MAX_APPROVED_FINGERPRINTS {
            return ScriptAuthorizationDocument::default();
        }
        if document
            .approved
            .iter()
            .any(|entry| entry.len() != 64 || !entry.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            document.approved.clear();
        }
        document
    }

    pub fn is_enabled(&self) -> bool {
        self.document
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .enabled
    }

    pub fn set_enabled(&self, enabled: bool) -> Result<(), String> {
        self.mutate(|document| {
            document.enabled = enabled;
        })
    }

    /// 授权当前步骤内容（必须由用户显式操作触发；不自动授权）。
    pub fn authorize(&self, step: &MacroStep) -> Result<(), String> {
        let fingerprint = Self::fingerprint(step);
        self.mutate(|document| {
            if document.approved.len() >= MAX_APPROVED_FINGERPRINTS
                && !document.approved.contains(&fingerprint)
            {
                let Some(oldest) = document.approved.iter().next().cloned() else {
                    return;
                };
                document.approved.remove(&oldest);
            }
            document.approved.insert(fingerprint.clone());
        })
    }

    /// 撤销全部已授权内容（导入组合动作后调用；不改变启用开关）。
    pub fn revoke_all(&self) -> Result<(), String> {
        self.mutate(|document| {
            document.approved.clear();
        })
    }

    /// 当前步骤是否允许执行：启用开关打开且当前精确内容已授权。
    pub fn permits(&self, step: &MacroStep) -> bool {
        let document = self
            .document
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !document.enabled {
            return false;
        }
        document.approved.contains(&Self::fingerprint(step))
    }

    /// 当前已授权的指纹快照（只读展示/测试用；不含源码）。
    pub fn approved_fingerprints(&self) -> Vec<String> {
        self.document
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .approved
            .iter()
            .cloned()
            .collect()
    }

    /// 步骤内容指纹：SHA-256(步骤 ID \0 动作名 \0 解释器 \0 源码) 十六进制小写。
    pub fn fingerprint(step: &MacroStep) -> String {
        let input = [
            step.step_id.as_str(),
            step.action.as_str(),
            step.parameters.script_interpreter.as_deref().unwrap_or(""),
            step.parameters.script_source.as_deref().unwrap_or(""),
        ]
        .join("\0");
        let digest = Sha256::digest(input.as_bytes());
        let mut fingerprint = String::with_capacity(digest.len() * 2);
        for byte in digest {
            use std::fmt::Write as _;
            let _ = write!(&mut fingerprint, "{byte:02x}");
        }
        fingerprint
    }

    fn mutate(&self, apply: impl FnOnce(&mut ScriptAuthorizationDocument)) -> Result<(), String> {
        let next = {
            let current = self
                .document
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let mut next = current.clone();
            apply(&mut next);
            next
        };
        self.persist(&next)?;
        *self
            .document
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = next;
        Ok(())
    }

    fn persist(&self, next: &ScriptAuthorizationDocument) -> Result<(), String> {
        let path = self
            .path
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        let Some(path) = path else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("创建脚本授权目录失败：{error}"))?;
        }
        let bytes = serde_json::to_vec_pretty(next)
            .map_err(|error| format!("序列化脚本授权失败：{error}"))?;
        // 先写临时文件再替换，避免半截文件覆盖有效授权。
        let temporary = path.with_extension("json.tmp");
        std::fs::write(&temporary, &bytes).map_err(|error| format!("写入脚本授权失败：{error}"))?;
        std::fs::rename(&temporary, &path).map_err(|error| {
            let _ = std::fs::remove_file(&temporary);
            format!("保存脚本授权失败：{error}")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::macros::{MacroAction, MacroParameters};

    fn script_step(step_id: &str, interpreter: &str, source: &str) -> MacroStep {
        MacroStep {
            step_id: step_id.to_owned(),
            action: MacroAction::RunPowerShellScript,
            timeout_ms: None,
            parameters: MacroParameters {
                script_source: Some(source.to_owned()),
                script_interpreter: Some(interpreter.to_owned()),
                ..MacroParameters::default()
            },
        }
    }

    #[test]
    fn permits_requires_enabled_and_exact_content() {
        let auth = ScriptAuthorization::in_memory();
        let step = script_step("step.01", "powershell", "Write-Output ok");
        assert!(!auth.permits(&step));
        auth.authorize(&step).unwrap();
        // 开关默认关闭：已授权也不放行。
        assert!(!auth.permits(&step));
        auth.set_enabled(true).unwrap();
        assert!(auth.permits(&step));

        // 源码/解释器/步骤 ID/动作任一变化都需要重新授权。
        assert!(!auth.permits(&script_step("step.01", "powershell", "Write-Output ok 2")));
        assert!(!auth.permits(&script_step("step.01", "pwsh", "Write-Output ok")));
        assert!(!auth.permits(&script_step("step.02", "powershell", "Write-Output ok")));
        let mut batch = step.clone();
        batch.action = MacroAction::RunBatchScript;
        assert!(!auth.permits(&batch));

        // 关闭开关后立即拒绝；重新打开恢复。
        auth.set_enabled(false).unwrap();
        assert!(!auth.permits(&step));
        auth.set_enabled(true).unwrap();
        assert!(auth.permits(&step));

        // 撤销全部授权（导入后）只清授权，不改变开关。
        auth.revoke_all().unwrap();
        assert!(auth.is_enabled());
        assert!(!auth.permits(&step));
    }

    #[test]
    fn persists_and_reloads_from_bound_path() {
        let dir = std::env::temp_dir().join(format!(
            "sayall-script-auth-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let path = dir.join("script-authorization.json");
        let step = script_step("step.01", "powershell", "Write-Output ok");

        let first = ScriptAuthorization::in_memory();
        first.bind_path(path.clone());
        assert!(!first.is_enabled());
        first.set_enabled(true).unwrap();
        first.authorize(&step).unwrap();
        assert!(first.permits(&step));

        let reloaded = ScriptAuthorization::in_memory();
        reloaded.bind_path(path.clone());
        assert!(reloaded.is_enabled());
        assert!(reloaded.permits(&step));
        assert_eq!(reloaded.approved_fingerprints().len(), 1);

        // 文件损坏时按默认关闭处理，不 panic。
        std::fs::write(&path, b"{not json").unwrap();
        let corrupted = ScriptAuthorization::in_memory();
        corrupted.bind_path(path.clone());
        assert!(!corrupted.is_enabled());
        assert!(!corrupted.permits(&step));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

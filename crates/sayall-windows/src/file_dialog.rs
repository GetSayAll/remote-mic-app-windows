use std::path::PathBuf;

/// 选择要导入的 SayAll 个性化配置 JSON 文件（Mac 导出的同格式文件也可选）。
///
/// 对话框运行在短命 STA 线程；`Ok(None)` 仅表示用户取消，Windows API
/// 初始化或调用失败会保留为错误，供上层写入去标识化日志。
#[cfg(windows)]
pub fn pick_personalized_configuration_import_path() -> Result<Option<PathBuf>, String> {
    pick_dialog(
        DialogKind::Open,
        DialogFlavor::PersonalizedConfiguration,
        None,
    )
}

/// 选择个性化配置 JSON 的导出位置。
#[cfg(windows)]
pub fn pick_personalized_configuration_export_path() -> Result<Option<PathBuf>, String> {
    pick_dialog(
        DialogKind::Save,
        DialogFlavor::PersonalizedConfiguration,
        None,
    )
}

/// 选择 `.sayall` 键位方案的导入文件（私有组件使用；公开构建不调用）。
#[cfg(windows)]
pub fn pick_button_profile_import_path() -> Result<Option<PathBuf>, String> {
    pick_dialog(DialogKind::Open, DialogFlavor::ButtonProfile, None)
}

/// 选择键位方案 `.sayall` 的导出位置（私有组件使用；公开构建不调用）。
#[cfg(windows)]
pub fn pick_button_profile_export_path(
    suggested_name: Option<&str>,
) -> Result<Option<PathBuf>, String> {
    pick_dialog(
        DialogKind::Save,
        DialogFlavor::ButtonProfileExport,
        suggested_name.map(str::to_owned),
    )
}

fn mac_button_profile_file_name(profile_name: &str) -> String {
    let safe: String = profile_name
        .trim()
        .chars()
        .map(|character| match character {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            _ => character,
        })
        .collect();
    let safe = safe.trim_matches(|character: char| character == '.' || character == ' ');
    if safe.is_empty() {
        "SayAll-button-profile.sayall".to_owned()
    } else {
        format!("{safe}-button-profile.sayall")
    }
}

/// 选择组合动作 `.sayall` 的导入文件（macOS `sayall-transfer 1.0`）。
#[cfg(windows)]
pub fn pick_combined_actions_import_path() -> Result<Option<PathBuf>, String> {
    pick_dialog(DialogKind::Open, DialogFlavor::Sayall, None)
}

/// 选择组合动作 `.sayall` 的导出位置。
#[cfg(windows)]
pub fn pick_combined_actions_export_path() -> Result<Option<PathBuf>, String> {
    pick_dialog(DialogKind::Save, DialogFlavor::Sayall, None)
}

#[cfg(not(windows))]
pub fn pick_personalized_configuration_import_path() -> Result<Option<PathBuf>, String> {
    Err("文件选择器仅在 Windows 上可用".to_owned())
}

#[cfg(not(windows))]
pub fn pick_personalized_configuration_export_path() -> Result<Option<PathBuf>, String> {
    Err("文件选择器仅在 Windows 上可用".to_owned())
}

#[cfg(not(windows))]
pub fn pick_button_profile_import_path() -> Result<Option<PathBuf>, String> {
    Err("文件选择器仅在 Windows 上可用".to_owned())
}

#[cfg(not(windows))]
pub fn pick_button_profile_export_path(
    _suggested_name: Option<&str>,
) -> Result<Option<PathBuf>, String> {
    Err("文件选择器仅在 Windows 上可用".to_owned())
}

#[cfg(not(windows))]
pub fn pick_combined_actions_import_path() -> Result<Option<PathBuf>, String> {
    Err("文件选择器仅在 Windows 上可用".to_owned())
}

#[cfg(not(windows))]
pub fn pick_combined_actions_export_path() -> Result<Option<PathBuf>, String> {
    Err("文件选择器仅在 Windows 上可用".to_owned())
}

/// 选择回眸原始录音的导出位置。
#[cfg(windows)]
pub fn pick_audio_export_path() -> Result<Option<PathBuf>, String> {
    pick_dialog(DialogKind::Save, DialogFlavor::Audio, None)
}

#[cfg(not(windows))]
pub fn pick_audio_export_path() -> Result<Option<PathBuf>, String> {
    Err("文件选择器仅在 Windows 上可用".to_owned())
}

/// 选择要读取的组合动作脚本文件（纯文本；调用方再校验 UTF-8 与 64 KiB 上限）。
#[cfg(windows)]
pub fn pick_script_file_path() -> Result<Option<PathBuf>, String> {
    pick_dialog(DialogKind::Open, DialogFlavor::ScriptFile, None)
}

#[cfg(not(windows))]
pub fn pick_script_file_path() -> Result<Option<PathBuf>, String> {
    Err("文件选择器仅在 Windows 上可用".to_owned())
}

#[cfg(windows)]
#[derive(Clone, Copy)]
enum DialogKind {
    Open,
    Save,
}

#[cfg(windows)]
#[derive(Clone, Copy)]
enum DialogFlavor {
    PersonalizedConfiguration,
    Sayall,
    ButtonProfile,
    ButtonProfileExport,
    Audio,
    ScriptFile,
}

#[cfg(windows)]
fn pick_dialog(
    kind: DialogKind,
    flavor: DialogFlavor,
    suggested_name: Option<String>,
) -> Result<Option<PathBuf>, String> {
    std::thread::Builder::new()
        .name("sayall-file-dialog".to_owned())
        .spawn(move || run_dialog(kind, flavor, suggested_name.as_deref()))
        .map_err(|_| "启动文件选择器线程失败".to_owned())?
        .join()
        .map_err(|_| "文件选择器线程异常退出".to_owned())?
}

#[cfg(windows)]
fn run_dialog(
    kind: DialogKind,
    flavor: DialogFlavor,
    suggested_name: Option<&str>,
) -> Result<Option<PathBuf>, String> {
    use windows::core::{Interface, HRESULT, PCWSTR};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{
        FileOpenDialog, FileSaveDialog, IFileDialog, IFileOpenDialog, IFileSaveDialog,
        FOS_FORCEFILESYSTEM, FOS_OVERWRITEPROMPT, FOS_PATHMUSTEXIST, FOS_STRICTFILETYPES,
        SIGDN_FILESYSPATH,
    };

    if unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_err() {
        return Err("初始化文件选择器失败".to_owned());
    }

    let result = (|| -> Result<Option<PathBuf>, String> {
        let dialog: IFileDialog = unsafe {
            match kind {
                DialogKind::Open => {
                    let open: IFileOpenDialog =
                        CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)
                            .map_err(|_| "创建导入文件选择器失败".to_owned())?;
                    open.cast()
                        .map_err(|_| "创建导入文件选择器失败".to_owned())?
                }
                DialogKind::Save => {
                    let save: IFileSaveDialog =
                        CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)
                            .map_err(|_| "创建导出文件选择器失败".to_owned())?;
                    save.cast()
                        .map_err(|_| "创建导出文件选择器失败".to_owned())?
                }
            }
        };

        let (title_text, filter_name_text, filter_spec_text, default_name_text, extension_text) =
            match flavor {
                DialogFlavor::PersonalizedConfiguration => (
                    match kind {
                        DialogKind::Open => "导入个性化配置",
                        DialogKind::Save => "导出个性化配置",
                    },
                    "SayAll 个性化配置 (*.json)",
                    "*.json",
                    "SayAll-个性化配置.json",
                    "json",
                ),
                DialogFlavor::Sayall => (
                    match kind {
                        DialogKind::Open => "导入组合动作",
                        DialogKind::Save => "导出组合动作",
                    },
                    "SayAll 组合动作 (*.sayall)",
                    "*.sayall",
                    "SayAll-组合动作.sayall",
                    "sayall",
                ),
                DialogFlavor::ButtonProfile => (
                    "导入键位方案",
                    "SayAll 键位方案 (*.sayall;*.json)",
                    "*.sayall;*.json",
                    "SayAll-键位方案.sayall",
                    "sayall",
                ),
                DialogFlavor::ButtonProfileExport => (
                    "导出键位方案",
                    "SayAll 键位方案 (*.sayall)",
                    "*.sayall",
                    "SayAll-键位方案.sayall",
                    "sayall",
                ),
                DialogFlavor::Audio => (
                    "导出原始录音",
                    "WAV 录音 (*.wav)",
                    "*.wav",
                    "SayAll-原始录音.wav",
                    "wav",
                ),
                DialogFlavor::ScriptFile => (
                    "读取脚本文件",
                    "脚本与文本文件 (*.ps1;*.cmd;*.bat;*.txt)",
                    "*.ps1;*.cmd;*.bat;*.txt",
                    "脚本.ps1",
                    "ps1",
                ),
            };
        let default_name_text = if matches!(flavor, DialogFlavor::ButtonProfileExport) {
            suggested_name
                .map(mac_button_profile_file_name)
                .unwrap_or_else(|| default_name_text.to_owned())
        } else {
            default_name_text.to_owned()
        };
        let title = wide(title_text);
        let filter_name = wide(filter_name_text);
        let filter_spec = wide(filter_spec_text);
        let default_name = wide(&default_name_text);
        let extension = wide(extension_text);
        let filters = [COMDLG_FILTERSPEC {
            pszName: PCWSTR(filter_name.as_ptr()),
            pszSpec: PCWSTR(filter_spec.as_ptr()),
        }];
        unsafe {
            dialog
                .SetTitle(PCWSTR(title.as_ptr()))
                .map_err(|_| "设置文件选择器标题失败".to_owned())?;
            dialog
                .SetFileTypes(&filters)
                .map_err(|_| "设置文件类型过滤器失败".to_owned())?;
            let mut options = dialog
                .GetOptions()
                .map_err(|_| "读取文件选择器选项失败".to_owned())?
                | FOS_FORCEFILESYSTEM
                | FOS_PATHMUSTEXIST
                | FOS_STRICTFILETYPES;
            if matches!(kind, DialogKind::Save) {
                options |= FOS_OVERWRITEPROMPT;
                dialog
                    .SetFileName(PCWSTR(default_name.as_ptr()))
                    .map_err(|_| "设置导出文件名失败".to_owned())?;
                dialog
                    .SetDefaultExtension(PCWSTR(extension.as_ptr()))
                    .map_err(|_| "设置导出文件扩展名失败".to_owned())?;
            }
            dialog
                .SetOptions(options)
                .map_err(|_| "设置文件选择器选项失败".to_owned())?;

            if let Err(error) = dialog.Show(None) {
                // HRESULT_FROM_WIN32(ERROR_CANCELLED)
                if error.code() == HRESULT(0x8007_04C7_u32 as i32) {
                    return Ok(None);
                }
                return Err("显示文件选择器失败".to_owned());
            }
            let item = dialog
                .GetResult()
                .map_err(|_| "读取所选文件失败".to_owned())?;
            let raw_path = item
                .GetDisplayName(SIGDN_FILESYSPATH)
                .map_err(|_| "读取所选文件路径失败".to_owned())?;
            let path = raw_path
                .to_string()
                .map(PathBuf::from)
                .map_err(|_| "所选文件路径无效".to_owned());
            CoTaskMemFree(Some(raw_path.0 as _));
            path.map(Some)
        }
    })();

    unsafe { CoUninitialize() };
    result
}

#[cfg(windows)]
fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::mac_button_profile_file_name;

    #[test]
    #[cfg(windows)]
    fn open_and_save_dialog_com_classes_are_available() {
        let available = std::thread::Builder::new()
            .name("sayall-mapping-dialog-probe".to_owned())
            .spawn(|| {
                use windows::Win32::System::Com::{
                    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
                    COINIT_APARTMENTTHREADED,
                };
                use windows::Win32::UI::Shell::{
                    FileOpenDialog, FileSaveDialog, IFileOpenDialog, IFileSaveDialog,
                };

                if unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_err() {
                    return false;
                }
                let open = unsafe {
                    CoCreateInstance::<_, IFileOpenDialog>(
                        &FileOpenDialog,
                        None,
                        CLSCTX_INPROC_SERVER,
                    )
                }
                .is_ok();
                let save = unsafe {
                    CoCreateInstance::<_, IFileSaveDialog>(
                        &FileSaveDialog,
                        None,
                        CLSCTX_INPROC_SERVER,
                    )
                }
                .is_ok();
                unsafe { CoUninitialize() };
                open && save
            })
            .expect("spawn dialog probe")
            .join()
            .expect("dialog probe panicked");
        assert!(available, "IFileOpenDialog/IFileSaveDialog COM 类应可用");
    }

    #[test]
    fn mac_button_profile_default_name_matches_mac_export() {
        assert_eq!(
            mac_button_profile_file_name("网易云音乐 10键"),
            "网易云音乐 10键-button-profile.sayall"
        );
        assert_eq!(
            mac_button_profile_file_name("a/b"),
            "a_b-button-profile.sayall"
        );
    }
}

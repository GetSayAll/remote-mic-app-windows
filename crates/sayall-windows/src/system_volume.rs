//! 音量键在提权窗口前台的系统音量兜底（2026-12-22）。
//!
//! RC003 三键的「音量+ / 音量−」通常映射为快捷 `volume_up` / `volume_down`。
//! D2 改绑后由 App 注入：普通窗口走 SendInput（有回声）；管理员窗口（如 Qoder）
//! 前台时 SendInput 被 UIPI 静默丢弃，而 SYSTEM 服务虚拟键盘的
//! `sayall-phone-voice` 描述符只含 Keyboard/Keypad 页（服务回 `usage_unsupported`），
//! 媒体键没有可注入路径。这里在「SendInput 无回声 + 目标属提权/不可判定」时
//! 直接改默认播放端点的音量（Core Audio `IAudioEndpointVolume`），对用户可见的
//! 效果与按音量键一致。

use crate::send_input::{KeyChord, KeyCode};

/// 单键媒体音量动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaVolumeKey {
    Up,
    Down,
    Mute,
}

impl MediaVolumeKey {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Up => "volume_up",
            Self::Down => "volume_down",
            Self::Mute => "volume_mute",
        }
    }
}

/// 和弦是否为「纯单键音量动作」。带修饰键或多键组合不在此列，避免把组合
/// 快捷键误当成系统音量调整。
pub fn media_volume_key(chord: &KeyChord) -> Option<MediaVolumeKey> {
    if chord.keys.len() != 1 {
        return None;
    }
    match chord.keys[0] {
        KeyCode::VolumeUp => Some(MediaVolumeKey::Up),
        KeyCode::VolumeDown => Some(MediaVolumeKey::Down),
        KeyCode::VolumeMute => Some(MediaVolumeKey::Mute),
        _ => None,
    }
}

/// 对默认多媒体播放端点执行一次音量步进 / 静音切换。
#[cfg(windows)]
pub fn apply(key: MediaVolumeKey) -> Result<(), &'static str> {
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{
        eMultimedia, eRender, IMMDeviceEnumerator, MMDeviceEnumerator,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
    };
    unsafe {
        let initialized = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let outcome = (|| -> windows::core::Result<()> {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
            let volume: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None)?;
            match key {
                MediaVolumeKey::Up => volume.VolumeStepUp(std::ptr::null())?,
                MediaVolumeKey::Down => volume.VolumeStepDown(std::ptr::null())?,
                MediaVolumeKey::Mute => {
                    let muted = volume.GetMute()?.as_bool();
                    volume.SetMute(!muted, std::ptr::null())?;
                }
            }
            Ok(())
        })();
        if initialized {
            CoUninitialize();
        }
        outcome.map_err(|_| "system_volume_unavailable")
    }
}

#[cfg(not(windows))]
pub fn apply(_key: MediaVolumeKey) -> Result<(), &'static str> {
    Err("unsupported_platform")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chord(keys: Vec<KeyCode>) -> KeyChord {
        KeyChord { keys }
    }

    #[test]
    fn media_volume_key_accepts_only_single_volume_keys() {
        assert_eq!(
            media_volume_key(&chord(vec![KeyCode::VolumeUp])),
            Some(MediaVolumeKey::Up)
        );
        assert_eq!(
            media_volume_key(&chord(vec![KeyCode::VolumeDown])),
            Some(MediaVolumeKey::Down)
        );
        assert_eq!(
            media_volume_key(&chord(vec![KeyCode::VolumeMute])),
            Some(MediaVolumeKey::Mute)
        );
        // 带修饰键 / 多键组合 / 其它单键都不走系统音量兜底。
        assert_eq!(
            media_volume_key(&chord(vec![KeyCode::Control, KeyCode::VolumeUp])),
            None
        );
        assert_eq!(
            media_volume_key(&chord(vec![KeyCode::VolumeUp, KeyCode::VolumeDown])),
            None
        );
        assert_eq!(media_volume_key(&chord(vec![KeyCode::A])), None);
    }
}

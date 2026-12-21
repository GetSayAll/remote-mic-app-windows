//! 语音输入测试框的剪贴板兜底。
//!
//! 部分输入法在「按住说话」尾部静音较长时会提前收音，并把识别结果以
//! “已复制”收尾而不向 Tauri/WebView2 测试框直接上屏；外部浏览器与原生
//! 编辑框不受影响。这里只在测试框聚焦、经历一次语音会话且自身没有收到
//! 文字时，用剪贴板序列号判断输入法是否新复制了文本并取回。

/// 剪贴板文字最多接受的字符数；超出视为无关复制，避免把大段内容灌进测试框。
const MAX_CLIPBOARD_TEXT_CHARS: usize = 4096;

/// 规范化测试框兜底文本：去掉首尾换行，内部换行折成空格；空内容或超长不接收。
pub(crate) fn normalize_voice_test_clipboard_text(raw: &str) -> Option<String> {
    let trimmed = raw.trim_matches(|ch| ch == '\r' || ch == '\n');
    if trimmed.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(trimmed.len());
    for ch in trimmed.chars() {
        out.push(if ch == '\r' || ch == '\n' { ' ' } else { ch });
    }
    (out.chars().count() <= MAX_CLIPBOARD_TEXT_CHARS).then_some(out)
}

#[cfg(windows)]
mod windows_impl {
    use super::normalize_voice_test_clipboard_text;
    use windows::Win32::Foundation::{HANDLE, HGLOBAL};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, GetClipboardSequenceNumber, OpenClipboard,
    };
    use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
    use windows::Win32::System::Ole::CF_UNICODETEXT;

    pub fn sequence() -> u32 {
        unsafe { GetClipboardSequenceNumber() }
    }

    fn read_unicode_text_once() -> Option<String> {
        unsafe {
            OpenClipboard(None).ok()?;
            let text = match GetClipboardData(u32::from(CF_UNICODETEXT.0)) {
                Ok(handle) => {
                    let global = HGLOBAL(handle.0);
                    let ptr = GlobalLock(global) as *const u16;
                    if ptr.is_null() {
                        None
                    } else {
                        let mut len = 0usize;
                        while len < 65_536 && *ptr.add(len) != 0 {
                            len += 1;
                        }
                        let slice = std::slice::from_raw_parts(ptr, len);
                        let text = String::from_utf16_lossy(slice);
                        let _ = GlobalUnlock(global);
                        Some(text)
                    }
                }
                Err(_) => None,
            };
            let _ = CloseClipboard();
            text
        }
    }

    /// 只有剪贴板序列号相对基线变化且能读到非空 Unicode 文本时才返回文字。
    pub fn text_if_changed(baseline: u32) -> Option<String> {
        if sequence() == baseline {
            return None;
        }
        for attempt in 0..5 {
            if let Some(raw) = read_unicode_text_once() {
                if let Some(text) = normalize_voice_test_clipboard_text(&raw) {
                    crate::ble::gatt_note(format!(
                        "voice_test_clipboard_fallback outcome=text chars={}",
                        text.chars().count()
                    ));
                    return Some(text);
                }
            }
            if attempt < 4 {
                std::thread::sleep(std::time::Duration::from_millis(80));
            }
        }
        None
    }
}

#[cfg(not(windows))]
mod windows_impl {
    pub fn sequence() -> u32 {
        0
    }

    pub fn text_if_changed(_baseline: u32) -> Option<String> {
        None
    }
}

pub fn sequence() -> u32 {
    windows_impl::sequence()
}

pub fn text_if_changed(baseline: u32) -> Option<String> {
    windows_impl::text_if_changed(baseline)
}

#[cfg(test)]
mod tests {
    use super::normalize_voice_test_clipboard_text;

    #[test]
    fn clipboard_text_is_trimmed_and_single_line() {
        assert_eq!(
            normalize_voice_test_clipboard_text("\r\n你好，世界\r\n"),
            Some("你好，世界".to_owned())
        );
        assert_eq!(
            normalize_voice_test_clipboard_text("第一行\n第二行"),
            Some("第一行 第二行".to_owned())
        );
    }

    #[test]
    fn empty_or_oversized_clipboard_text_is_rejected() {
        assert_eq!(normalize_voice_test_clipboard_text(""), None);
        assert_eq!(normalize_voice_test_clipboard_text("\r\n"), None);
        assert_eq!(
            normalize_voice_test_clipboard_text(&"字".repeat(4097)),
            None
        );
    }
}

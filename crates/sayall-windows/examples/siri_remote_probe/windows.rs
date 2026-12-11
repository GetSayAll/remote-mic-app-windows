use super::reports::Reports;
use sayall_windows::raw_input::parse_raw_hid_body;
use std::cell::RefCell;
use std::mem::size_of;
use std::process::ExitCode;
use std::time::{Duration, Instant};
use windows::core::{w, Error, HRESULT, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_IO_PENDING, GENERIC_READ, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT,
    WAIT_TIMEOUT, WPARAM,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateEventW;
use windows::Win32::System::IO::{
    CancelIoEx, GetOverlappedResult, GetOverlappedResultEx, OVERLAPPED,
};
use windows::Win32::UI::Input::{
    GetRawInputData, GetRawInputDeviceInfoW, GetRawInputDeviceList, RegisterRawInputDevices,
    HRAWINPUT, RAWINPUTDEVICE, RAWINPUTDEVICELIST, RAWINPUTHEADER, RIDEV_INPUTSINK, RIDEV_REMOVE,
    RIDI_DEVICEINFO, RIDI_DEVICENAME, RID_DEVICE_INFO, RID_INPUT, RIM_TYPEHID,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, KillTimer,
    RegisterClassW, SetTimer, UnregisterClassW, HWND_MESSAGE, MSG, WINDOW_EX_STYLE, WINDOW_STYLE,
    WM_INPUT, WM_TIMER, WNDCLASSW,
};

const CLASS_NAME: PCWSTR = w!("SayAllSiriRemoteProbe");
const TIMER_ID: usize = 1;

struct Collection {
    handle: HANDLE,
    page: u16,
    usage: u16,
    stats: Reports,
    min_bytes: usize,
    max_bytes: usize,
}

impl Collection {
    fn observe(&mut self, report: &[u8]) {
        if self.min_bytes == 0 {
            self.min_bytes = report.len();
        } else {
            self.min_bytes = self.min_bytes.min(report.len());
        }
        self.max_bytes = self.max_bytes.max(report.len());
        self.stats.observe(report);
    }

    fn summarize(&self, slot: usize, source: &str) {
        let r = &self.stats;
        println!(
            "siri_remote_probe stage=summary source={source} slot={slot} +             min_bytes={} max_bytes={} button_reports={} down={} up={} held={} +             siri_down={} siri_up={} one_contact={} two_contacts={} touch_moves={} +             touch_releases={} active_contacts={} audio_frames={} audio_gaps={} +             audio_duplicates={} audio_out_of_order={} audio_end={} malformed={} unknown={}",
            self.min_bytes, self.max_bytes, r.button_reports, r.down_edges, r.up_edges,
            r.held_buttons(), r.siri_down, r.siri_up, r.one_contact, r.two_contacts,
            r.touch_moves, r.touch_releases, r.active_contacts(), r.audio_frames, r.audio_gaps,
            r.audio_duplicates, r.audio_out_of_order, r.audio_end, r.malformed, r.unknown,
        );
    }
}

thread_local! {
    static COLLECTIONS: RefCell<Vec<Collection>> = const { RefCell::new(Vec::new()) };
}

type ProbeResult<T> = Result<T, (&'static str, i32)>;

fn fail(stage: &'static str) -> (&'static str, i32) {
    (stage, Error::from_thread().code().0)
}

pub(super) fn run() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let (source, seconds, slot) = match args.as_slice() {
        [] => ("raw", Some(30), None),
        [mode, seconds] if mode == "raw" => ("raw", seconds.parse().ok(), None),
        [mode, seconds, slot] if mode == "hid" => ("hid", seconds.parse().ok(), slot.parse().ok()),
        _ => ("invalid", None, None),
    };
    let Some(seconds) = seconds.filter(|s| (1..=120).contains(s)) else {
        eprintln!("Usage: siri_remote_probe [raw SECONDS | hid SECONDS SLOT] (1–120 seconds)");
        return ExitCode::FAILURE;
    };
    if source == "hid" && slot.is_none() {
        eprintln!("Usage: siri_remote_probe hid SECONDS SLOT (zero-based collection slot)");
        return ExitCode::FAILURE;
    }

    let start = Instant::now();
    println!("siri_remote_probe stage=start model=a2854 source={source} seconds={seconds}");
    match capture(seconds, slot) {
        Ok(observed) => {
            let result = if observed {
                "reports_observed"
            } else {
                "no_reports"
            };
            println!(
                "siri_remote_probe stage=terminal result={result} elapsed_ms={}",
                start.elapsed().as_millis()
            );
            ExitCode::SUCCESS
        }
        Err((stage, code)) => {
            eprintln!(
                "siri_remote_probe stage=terminal result=failed failure_stage={stage} +                 error_code={code:#010x} elapsed_ms={}",
                start.elapsed().as_millis()
            );
            ExitCode::FAILURE
        }
    }
}

fn capture(seconds: u32, slot: Option<usize>) -> ProbeResult<bool> {
    let mut devices = collections()?;
    println!(
        "siri_remote_probe stage=enumerate collection_count={}",
        devices.len()
    );
    for (slot, device) in devices.iter().enumerate() {
        println!(
            "siri_remote_probe stage=collection slot={slot} usage_page={:#06x} usage={:#06x}",
            device.page, device.usage
        );
    }
    if devices.is_empty() {
        return Err(("no_candidate_collection", 0));
    }
    if let Some(slot) = slot {
        let device = devices.get_mut(slot).ok_or(("slot_out_of_range", 0))?;
        let result = read_hid(device, seconds);
        device.summarize(slot, "hid");
        result?;
        return Ok(device.max_bytes != 0);
    }

    COLLECTIONS.with(|all| *all.borrow_mut() = devices);
    let result = read_raw(seconds);
    let devices = COLLECTIONS.with(|all| all.take());
    for (slot, device) in devices.iter().enumerate() {
        device.summarize(slot, "raw");
    }
    result?;
    Ok(devices.iter().any(|device| device.max_bytes != 0))
}

fn collections() -> ProbeResult<Vec<Collection>> {
    let mut count = 0;
    let size = size_of::<RAWINPUTDEVICELIST>() as u32;
    if unsafe { GetRawInputDeviceList(None, &mut count, size) } == u32::MAX {
        return Err(fail("enumerate_count"));
    }
    if count == 0 {
        return Ok(Vec::new());
    }
    let mut devices = vec![RAWINPUTDEVICELIST::default(); count as usize];
    let found = unsafe { GetRawInputDeviceList(Some(devices.as_mut_ptr()), &mut count, size) };
    if found == u32::MAX {
        return Err(fail("enumerate_devices"));
    }
    let mut matches = Vec::new();
    for list in devices.into_iter().take(found as usize) {
        if list.dwType != RIM_TYPEHID {
            continue;
        }
        let mut bytes = size_of::<RID_DEVICE_INFO>() as u32;
        let mut info = RID_DEVICE_INFO {
            cbSize: bytes,
            ..Default::default()
        };
        let size = unsafe {
            GetRawInputDeviceInfoW(
                Some(list.hDevice),
                RIDI_DEVICEINFO,
                Some((&mut info as *mut RID_DEVICE_INFO).cast()),
                &mut bytes,
            )
        };
        if size == u32::MAX || info.dwType != RIM_TYPEHID {
            continue;
        }
        let hid = unsafe { info.Anonymous.hid };
        // Apple Bluetooth SIG vendor and the third-generation product reported by SiriRemoteForge.
        if (hid.dwVendorId, hid.dwProductId) == (0x004c, 0x0315) {
            matches.push(Collection {
                handle: list.hDevice,
                page: hid.usUsagePage,
                usage: hid.usUsage,
                stats: Reports::default(),
                min_bytes: 0,
                max_bytes: 0,
            });
        }
    }
    Ok(matches)
}

fn read_raw(seconds: u32) -> ProbeResult<()> {
    let module = unsafe { GetModuleHandleW(None) }.map_err(|error| ("module", error.code().0))?;
    let instance = HINSTANCE(module.0);
    let class = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: instance,
        lpszClassName: CLASS_NAME,
        ..Default::default()
    };
    if unsafe { RegisterClassW(&class) } == 0 {
        return Err(fail("register_class"));
    }
    let result = (|| {
        let window = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                CLASS_NAME,
                CLASS_NAME,
                WINDOW_STYLE::default(),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(instance),
                None,
            )
        }
        .map_err(|error| ("window", error.code().0))?;
        let result = raw_message_loop(window, seconds);
        let cleanup =
            unsafe { DestroyWindow(window) }.map_err(|error| ("destroy_window", error.code().0));
        result.and(cleanup)
    })();
    let cleanup = unsafe { UnregisterClassW(CLASS_NAME, Some(instance)) }
        .map_err(|error| ("unregister_class", error.code().0));
    result.and(cleanup)
}

fn raw_message_loop(window: HWND, seconds: u32) -> ProbeResult<()> {
    let usages: std::collections::BTreeSet<_> = COLLECTIONS.with(|all| {
        all.borrow()
            .iter()
            .map(|device| (device.page, device.usage))
            .collect()
    });
    let registrations: Vec<_> = usages
        .into_iter()
        .map(|(page, usage)| RAWINPUTDEVICE {
            usUsagePage: page,
            usUsage: usage,
            dwFlags: RIDEV_INPUTSINK,
            hwndTarget: window,
        })
        .collect();
    unsafe { RegisterRawInputDevices(&registrations, size_of::<RAWINPUTDEVICE>() as u32) }
        .map_err(|error| ("register_input", error.code().0))?;
    let result = if unsafe { SetTimer(Some(window), TIMER_ID, seconds * 1000, None) } == 0 {
        Err(fail("timer"))
    } else {
        println!("siri_remote_probe stage=listen source=raw");
        let mut message = MSG::default();
        let deadline = Instant::now() + Duration::from_secs(u64::from(seconds));
        let result = loop {
            match unsafe { GetMessageW(&mut message, Some(window), 0, 0) }.0 {
                -1 => break Err(fail("message")),
                0 => break Ok(()),
                _ if message.message == WM_TIMER && message.wParam.0 == TIMER_ID => break Ok(()),
                _ => {
                    unsafe { DispatchMessageW(&message) };
                    if Instant::now() >= deadline {
                        break Ok(());
                    }
                }
            }
        };
        let cleanup = unsafe { KillTimer(Some(window), TIMER_ID) }
            .map_err(|error| ("cancel_timer", error.code().0));
        result.and(cleanup)
    };
    let mut removals = registrations;
    for device in &mut removals {
        device.dwFlags = RIDEV_REMOVE;
        device.hwndTarget = HWND::default();
    }
    let cleanup = unsafe { RegisterRawInputDevices(&removals, size_of::<RAWINPUTDEVICE>() as u32) }
        .map_err(|error| ("unregister_input", error.code().0));
    result.and(cleanup)
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_INPUT {
        read_raw_packet(HRAWINPUT(lparam.0 as _));
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn read_raw_packet(handle: HRAWINPUT) {
    let head = size_of::<RAWINPUTHEADER>() as u32;
    let mut bytes = 0;
    if unsafe { GetRawInputData(handle, RID_INPUT, None, &mut bytes, head) } != 0 || bytes < head {
        return;
    }
    let mut data = vec![0u32; (bytes as usize).div_ceil(4)];
    let got = unsafe {
        GetRawInputData(
            handle,
            RID_INPUT,
            Some(data.as_mut_ptr().cast()),
            &mut bytes,
            head,
        )
    };
    if got < head || got as usize > data.len() * 4 {
        return;
    }
    // The Win32 structure can have stronger alignment than the API buffer requires.
    let header = unsafe { data.as_ptr().cast::<RAWINPUTHEADER>().read_unaligned() };
    if header.dwType != RIM_TYPEHID.0 {
        return;
    }
    COLLECTIONS.with(|all| {
        let mut all = all.borrow_mut();
        let Some(device) = all
            .iter_mut()
            .find(|device| device.handle == header.hDevice)
        else {
            return;
        };
        let body = unsafe {
            std::slice::from_raw_parts(
                data.as_ptr().cast::<u8>().add(head as usize),
                (got - head) as usize,
            )
        };
        match parse_raw_hid_body(body) {
            Ok(reports) => reports
                .into_iter()
                .for_each(|report| device.observe(report)),
            Err(_) => device.stats.malformed += 1,
        }
    });
}

struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn read_hid(device: &mut Collection, seconds: u32) -> ProbeResult<()> {
    let mut chars = 0;
    if unsafe { GetRawInputDeviceInfoW(Some(device.handle), RIDI_DEVICENAME, None, &mut chars) }
        == u32::MAX
        || chars == 0
    {
        return Err(fail("hid_name_size"));
    }
    let mut path = vec![0u16; chars as usize + 1];
    if unsafe {
        GetRawInputDeviceInfoW(
            Some(device.handle),
            RIDI_DEVICENAME,
            Some(path.as_mut_ptr().cast()),
            &mut chars,
        )
    } == u32::MAX
    {
        return Err(fail("hid_name"));
    }
    let handle = OwnedHandle(
        unsafe {
            CreateFileW(
                PCWSTR(path.as_ptr()),
                GENERIC_READ.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                None,
            )
        }
        .map_err(|error| ("hid_open_read", error.code().0))?,
    );
    let event = OwnedHandle(
        unsafe { CreateEventW(None, true, false, PCWSTR::null()) }
            .map_err(|error| ("hid_event", error.code().0))?,
    );
    let deadline = Instant::now() + Duration::from_secs(u64::from(seconds));
    let mut buffer = [0u8; 1024];
    println!("siri_remote_probe stage=listen source=hid");
    while Instant::now() < deadline {
        let mut overlapped = OVERLAPPED {
            hEvent: event.0,
            ..Default::default()
        };
        let mut len = 0;
        let read = unsafe { ReadFile(handle.0, Some(&mut buffer), None, Some(&mut overlapped)) };
        if let Err(error) = read {
            if error.code() != ERROR_IO_PENDING.to_hresult() {
                return Err(("hid_read", error.code().0));
            }
        }
        let remaining_ms = deadline
            .saturating_duration_since(Instant::now())
            .as_millis()
            .max(1) as u32;
        if let Err(error) =
            unsafe { GetOverlappedResultEx(handle.0, &overlapped, &mut len, remaining_ms, false) }
        {
            // Keep the buffer and OVERLAPPED alive until the I/O completes.
            let _ = unsafe { CancelIoEx(handle.0, Some(&overlapped)) };
            let completion = unsafe { GetOverlappedResult(handle.0, &overlapped, &mut len, true) };
            if error.code() == HRESULT::from_win32(WAIT_TIMEOUT.0) {
                if completion.is_ok() && len != 0 {
                    device.observe(&buffer[..len as usize]);
                }
                return Ok(());
            }
            return Err(("hid_wait", error.code().0));
        }
        if len == 0 {
            return Err(("hid_empty_read", 0));
        }
        device.observe(&buffer[..len as usize]);
    }
    Ok(())
}

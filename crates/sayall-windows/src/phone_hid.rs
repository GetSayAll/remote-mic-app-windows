//! Opt-in x64 Windows test broker. One pipe connection owns exactly one right-Alt hold.
use crate::phone_voice::{VirtualHidHold, VirtualHidTrigger};
use std::os::windows::io::AsRawHandle;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::windows::named_pipe::NamedPipeClient;
use tokio::time::timeout;
use windows::core::HSTRING;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_OVERLAPPED, FILE_READ_DATA, FILE_SHARE_MODE, FILE_WRITE_DATA,
    OPEN_EXISTING, SECURITY_ANONYMOUS, SECURITY_SQOS_PRESENT,
};
use windows::Win32::System::Pipes::{GetNamedPipeServerProcessId, WaitNamedPipeW};

#[derive(Debug, Clone, Copy)]
pub struct PhoneHidBroker(u32);

impl PhoneHidBroker {
    pub fn configured() -> Option<Self> {
        if !cfg!(target_arch = "x86_64") {
            return None;
        }
        let pid: u32 = std::env::var("SAYALL_TEST_PHONE_HID_PID")
            .ok()?
            .parse()
            .ok()?;
        (pid != 0).then_some(Self(pid))
    }

    fn pipe_name(self) -> String {
        format!(r"\\.\pipe\SayAll.PhoneDoubao.v1.{}", self.0)
    }

    pub fn listening(self) -> bool {
        unsafe { WaitNamedPipeW(&HSTRING::from(self.pipe_name()), 1).as_bool() }
    }

    fn connect(self) -> Result<NamedPipeClient, String> {
        // Anonymous SQOS prevents the server from impersonating the desktop client.
        // GENERIC_WRITE on a pipe includes FILE_CREATE_PIPE_INSTANCE. Request data access only.
        let handle = unsafe {
            CreateFileW(
                &HSTRING::from(self.pipe_name()),
                FILE_READ_DATA.0 | FILE_WRITE_DATA.0,
                FILE_SHARE_MODE(0),
                None,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_ANONYMOUS,
                None,
            )
        }
        .map_err(|_| "broker_unavailable")?;
        // Ownership transfers to Tokio, also when registration with the I/O driver fails.
        let pipe = unsafe { NamedPipeClient::from_raw_handle(handle.0) }
            .map_err(|_| "broker_io_unavailable")?;
        let mut actual_pid = 0;
        unsafe { GetNamedPipeServerProcessId(HANDLE(pipe.as_raw_handle()), &mut actual_pid) }
            .map_err(|_| "broker_identity_unknown")?;
        if actual_pid != self.0 {
            return Err("unexpected_broker".into());
        }
        Ok(pipe)
    }
}

async fn command(pipe: &mut NamedPipeClient, byte: u8) -> Result<(), String> {
    timeout(Duration::from_secs(3), async {
        pipe.write_u8(byte)
            .await
            .map_err(|_| "broker_write_failed")?;
        let reply = pipe.read_u8().await.map_err(|_| "broker_disconnected")?;
        if reply != byte {
            return Err("broker_rejected");
        }
        Ok(())
    })
    .await
    .map_err(|_| "broker_timeout")?
    .map_err(str::to_owned)
}

#[derive(Debug)]
struct PipeHold {
    stop: mpsc::Sender<()>,
    worker: thread::JoinHandle<Result<(), String>>,
}

impl VirtualHidHold for PipeHold {
    fn release(self: Box<Self>) -> Result<(), String> {
        let _ = self.stop.send(());
        self.worker.join().map_err(|_| "broker_worker_stopped")?
    }
}

impl VirtualHidTrigger for PhoneHidBroker {
    fn available(&self) -> bool {
        self.listening()
    }

    fn press(&self) -> Result<Box<dyn VirtualHidHold>, String> {
        let broker = *self;
        let (ready, pressed) = mpsc::sync_channel(1);
        let (stop, stopped) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("phone-hid-hold".into())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_io()
                    .enable_time()
                    .build()
                    .map_err(|_| "broker_io_unavailable")?;
                let mut pipe = runtime.block_on(async {
                    let mut pipe = broker.connect()?;
                    command(&mut pipe, b'D').await?;
                    Ok::<_, String>(pipe)
                })?;
                if ready.send(()).is_ok() {
                    while let Err(RecvTimeoutError::Timeout) =
                        stopped.recv_timeout(Duration::from_secs(2))
                    {
                        runtime.block_on(command(&mut pipe, b'K'))?;
                    }
                }
                runtime.block_on(command(&mut pipe, b'U'))
            })
            .map_err(|_| "broker_worker_unavailable")?;
        if pressed.recv().is_err() {
            return Err(worker
                .join()
                .ok()
                .and_then(Result::err)
                .unwrap_or_else(|| "broker_worker_stopped".into()));
        }
        Ok(Box::new(PipeHold { stop, worker }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};

    #[test]
    #[ignore = "requires the built .NET pipe fixture; Windows CI runs this explicitly"]
    fn desktop_client_uses_dotnet_broker() {
        let fixture = std::env::var_os("SAYALL_TEST_HID_FIXTURE").expect("fixture assembly");
        let mut child = Command::new("dotnet")
            .arg(fixture)
            .arg("--pipe")
            .arg(std::process::id().to_string())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        assert_eq!(line.trim(), "ready");
        let broker = PhoneHidBroker(child.id());
        assert!(broker.listening());
        let hold = broker.press().unwrap();
        hold.release().unwrap();
        assert!(child.wait().unwrap().success());
    }
}

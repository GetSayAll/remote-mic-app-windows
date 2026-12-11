//! A2854 report availability probe. See Testing/WindowsSiriRemoteProbe.md.

#[cfg(any(windows, test))]
#[path = "siri_remote_probe/reports.rs"]
mod reports;

#[cfg(windows)]
#[path = "siri_remote_probe/windows.rs"]
mod windows_probe;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    windows_probe::run()
}

#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
    println!("siri_remote_probe stage=platform result=deferred reason=windows_required");
    std::process::ExitCode::FAILURE
}

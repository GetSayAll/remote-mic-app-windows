//! System-level triggers for background work.
//!
//! Two events can make a stale network answer worth refreshing immediately:
//! the machine waking from sleep, and the network path becoming usable after
//! it was known to be down. Both callbacks are best-effort: a host that cannot
//! register either notification keeps its timer-based cadence.

#[cfg(windows)]
mod imp {
    use std::sync::{Arc, Mutex};

    use windows::Networking::Connectivity::{
        NetworkConnectivityLevel, NetworkInformation, NetworkStatusChangedEventHandler,
    };
    use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};

    use crate::power::SuspendResumeObserver;
    use crate::PlatformError;

    /// Starts the wake and network-recovery watchers on a dedicated thread.
    ///
    /// The thread owns the COM apartment and the event registration for the
    /// life of the process. A failure to register one source does not disable
    /// the other; callers must still keep their periodic fallback.
    pub fn start<W, N>(on_wake: W, on_network_recovered: N)
    where
        W: Fn() + Send + Sync + 'static,
        N: Fn() + Send + Sync + 'static,
    {
        let _ = std::thread::Builder::new()
            .name("sayall-environment-triggers".to_owned())
            .spawn(move || {
                if unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_err() {
                    return;
                }
                let power = SuspendResumeObserver::register(on_wake).ok();
                let network = NetworkRecoveryObserver::register(on_network_recovered).ok();
                if power.is_none() && network.is_none() {
                    unsafe { RoUninitialize() };
                    return;
                }
                loop {
                    std::thread::park();
                }
            });
    }

    struct NetworkRecoveryObserver {
        cookie: i64,
        _handler: NetworkStatusChangedEventHandler,
    }

    impl NetworkRecoveryObserver {
        fn register(callback: impl Fn() + Send + Sync + 'static) -> Result<Self, PlatformError> {
            let previous = Arc::new(Mutex::new(Some(network_is_satisfied())));
            let callback = Arc::new(callback);
            let handler = NetworkStatusChangedEventHandler::new(move |_| {
                let current = network_is_satisfied();
                let recovered = {
                    let mut state = previous.lock().expect("network state");
                    let recovered = network_recovered(*state, current);
                    *state = Some(current);
                    recovered
                };
                if recovered {
                    callback();
                }
                Ok(())
            });
            let cookie = NetworkInformation::NetworkStatusChanged(&handler).map_err(|error| {
                PlatformError::WindowsApi(format!(
                    "registering the network recovery watch failed: {error}"
                ))
            })?;
            Ok(Self {
                cookie,
                _handler: handler,
            })
        }
    }

    impl Drop for NetworkRecoveryObserver {
        fn drop(&mut self) {
            let _ = NetworkInformation::RemoveNetworkStatusChanged(self.cookie);
        }
    }

    fn network_is_satisfied() -> bool {
        NetworkInformation::GetInternetConnectionProfile()
            .and_then(|profile| profile.GetNetworkConnectivityLevel())
            .map(|level| level != NetworkConnectivityLevel::None)
            .unwrap_or(false)
    }

    /// The first observation only records the state. A trigger needs a known
    /// unsatisfied path followed by a satisfied one.
    fn network_recovered(previous: Option<bool>, current: bool) -> bool {
        current && previous == Some(false)
    }

    #[cfg(test)]
    mod tests {
        use super::network_recovered;

        #[test]
        fn only_a_false_to_true_transition_counts_as_recovery() {
            assert!(!network_recovered(None, true));
            assert!(!network_recovered(Some(true), true));
            assert!(!network_recovered(Some(false), false));
            assert!(network_recovered(Some(false), true));
        }
    }
}

#[cfg(windows)]
pub use imp::start;

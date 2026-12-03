use super::Error;
use super::pairing::{PairingGuard, authentication_failure};
use btleplug::api::{
    Central as _, CentralEvent, Manager as _, Peripheral as _, ScanFilter, ValueNotification,
};
use btleplug::platform::{Adapter, Manager, Peripheral};
use futures::{StreamExt, stream::BoxStream};
use std::time::Duration;
use std::{cell::Cell, collections::HashMap, mem::ManuallyDrop};
use tokio::time::{Instant, sleep_until, timeout, timeout_at};
use uuid::Uuid;
/// A 512-byte ATT value is the maximum size of one characteristic notification.
const MAX_VALUE: usize = 512;
const INBOX_PACKETS: usize = 128;

/// Subscribers run throughout a paced write. The producer must fail on overflow:
/// waiting for capacity would let a backend silently evict earlier notifications.
pub(crate) struct Inbox {
    packets: tokio::sync::mpsc::Receiver<ValueNotification>,
    task: tokio::task::JoinHandle<()>,
    lost: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Inbox {
    pub(crate) fn listen(
        mut stream: BoxStream<'static, ValueNotification>,
        channels: Vec<(Uuid, Uuid)>,
    ) -> Self {
        let (tx, packets) = tokio::sync::mpsc::channel(INBOX_PACKETS);
        let lost = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let overflow = lost.clone();
        let task = tokio::spawn(async move {
            while let Some(n) = stream.next().await {
                if !channels.contains(&(n.service_uuid, n.uuid)) {
                    continue;
                }
                if n.value.len() > MAX_VALUE || tx.try_send(n).is_err() {
                    overflow.store(true, std::sync::atomic::Ordering::Release);
                    break;
                }
            }
        });
        Self {
            packets,
            task,
            lost,
        }
    }

    fn closed(&self) -> Error {
        if self.lost.load(std::sync::atomic::Ordering::Acquire) {
            Error::Link(crate::diag!("printer.protocol.link.notification_loss").into())
        } else {
            Error::Disconnected
        }
    }

    pub(crate) fn check(&self) -> Result<(), Error> {
        if self.packets.is_closed() || self.lost.load(std::sync::atomic::Ordering::Acquire) {
            return Err(self.closed());
        }
        Ok(())
    }

    pub(crate) async fn recv(&mut self, wait: Duration) -> Result<Option<(Uuid, Vec<u8>)>, Error> {
        // Give the subscriber a turn even during a zero-wait drain on a single-thread runtime.
        tokio::task::yield_now().await;
        if self.lost.load(std::sync::atomic::Ordering::Acquire) {
            return Err(self.closed());
        }
        let packet = if wait.is_zero() {
            match self.packets.try_recv() {
                Ok(n) => n,
                Err(tokio::sync::mpsc::error::TryRecvError::Empty) => return Ok(None),
                Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                    return Err(self.closed());
                }
            }
        } else {
            match timeout(wait, self.packets.recv()).await {
                Ok(Some(n)) => n,
                Ok(None) => return Err(self.closed()),
                Err(_) => return Ok(None),
            }
        };
        if self.lost.load(std::sync::atomic::Ordering::Acquire) {
            return Err(self.closed());
        }
        Ok(Some((packet.uuid, packet.value)))
    }
}

impl Drop for Inbox {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// The Bluetooth base UUID's tail: services built on it are standard, not vendor services.
pub(crate) const BASE_TAIL: u128 = 0x0000_1000_8000_0080_5F9B_34FB;
/// Write size when the link reports no larger MTU: the default ATT MTU of 23, less 3.
const DEFAULT_WRITE: usize = 20;
pub(crate) const CONNECT_TRIES: u32 = 3;
const CONNECT_PAUSE: Duration = Duration::from_secs(1);

/// The largest write the link carries: the ATT MTU less its 3-byte header, and never less
/// than the default MTU allows.
pub(crate) fn write_limit(mtu: u16) -> usize {
    usize::from(mtu).saturating_sub(3).max(DEFAULT_WRITE)
}

/// Connects, trying again after a failure, at most [`CONNECT_TRIES`] times. On a printer that
/// wasn't paired, an authentication or encryption refusal ends at once: trying again can't fix
/// it, and another attempt could leave BlueZ asking to pair. Otherwise such an error is
/// retried like any other.
pub(crate) async fn connect_with_retries<C, S>(
    until: Instant,
    mut connected: impl FnMut() -> S,
    mut connect: impl FnMut() -> C,
    pairing: &PairingGuard,
) -> Result<(), Error>
where
    C: Future<Output = Result<(), btleplug::Error>>,
    S: Future<Output = Result<bool, btleplug::Error>>,
{
    let mut attempt = 0;
    loop {
        attempt += 1;
        if Instant::now() >= until {
            return Err(Error::Timeout);
        }
        if timeout_at(until, connected())
            .await
            .map_err(|_| Error::Timeout)?
            .map_err(transport)?
        {
            return Err(Error::Busy);
        }
        if Instant::now() >= until {
            return Err(Error::Timeout);
        }
        // A submitted connect belongs to the endpoint until the backend settles it.
        match connect().await {
            Ok(()) => return Ok(()),
            Err(e) if format!("{e:?} {e}").contains("AlreadyConnected") => return Err(Error::Busy),
            Err(e) if authentication_failure(&e) && pairing.unpaired_before() => {
                return Err(pairing.error(e));
            }
            Err(e) if attempt == CONNECT_TRIES => return Err(transport(e)),
            Err(_) => sleep_until(until.min(Instant::now() + CONNECT_PAUSE)).await,
        }
    }
}

/// CoreBluetooth queues a native connect and a separate cancellation. A deadline starts
/// cancellation; the lease stays held until a native callback settles one of them.
#[cfg(any(target_vendor = "apple", test))]
async fn connect_or_cancel(
    until: Instant,
    connect: impl Future<Output = btleplug::Result<()>>,
    cancel: impl Future<Output = btleplug::Result<()>>,
) -> btleplug::Result<()> {
    tokio::pin!(connect, cancel);
    if let Ok(result) = timeout_at(until, &mut connect).await {
        return result;
    }
    tokio::select! {
        biased;
        cancelled = &mut cancel => match cancelled {
            Ok(()) => Err(btleplug::Error::TimedOut(Duration::ZERO)),
            Err(_) => connect.await,
        },
        result = &mut connect => match cancel.await {
            Ok(()) => Err(btleplug::Error::TimedOut(Duration::ZERO)),
            // If cancellation failed, the original native result determines ownership.
            // A late success then goes through the ordinary expired-setup close.
            Err(_) => result,
        },
    }
}

/// Kept until the owned connection finishes closing. The system may report an existing
/// connection without distinguishing which local client opened it.
pub(crate) struct Endpoint {
    owner: crate::dirs::Ownership,
    pub(crate) id: String,
}

impl Endpoint {
    pub(crate) fn claim(id: &str) -> Result<Self, Error> {
        if crate::link::hardware_blocked() {
            return Err(Error::Link(super::HARDWARE_BLOCKED.into()));
        }
        Self::claim_at(&Self::directory()?, id)
    }

    /// If the native stack cannot settle a submitted operation, only process exit
    /// can safely release this endpoint. The rest of the app remains usable.
    async fn while_connecting(
        self,
        until: Instant,
        attempt: impl Future<Output = Result<(), Error>>,
    ) -> Result<ManuallyDrop<crate::dirs::Ownership>, Error> {
        const CLEANUP_GRACE: Duration = Duration::from_secs(5);
        // Native callbacks outlive dropped Rust futures. Only a settled refusal or
        // disconnect may turn this back into an automatically released lease.
        let owner = ManuallyDrop::new(self.owner);
        match timeout_at(until + CLEANUP_GRACE, attempt).await {
            Ok(Ok(())) => Ok(owner),
            Ok(Err(error)) => {
                drop(ManuallyDrop::into_inner(owner));
                Err(error)
            }
            Err(_) => Err(Error::Link(
                crate::diag!("printer.protocol.link.connect_unresolved").into(),
            )),
        }
    }

    /// Independent profiles must agree on the same lease before they can open a radio.
    fn directory() -> Result<std::path::PathBuf, Error> {
        #[cfg(unix)]
        {
            let uid = rustix::process::geteuid().as_raw();
            #[cfg(target_os = "linux")]
            {
                // Flatpak exposes the same private runtime subdirectory as a native client.
                let runtime = std::path::Path::new("/run/user").join(uid.to_string());
                if runtime.is_dir() {
                    return Ok(runtime.join("peelwell-bluetooth"));
                }
            }
            Ok(std::path::Path::new("/tmp").join(format!("peelwell-bluetooth-{uid}")))
        }
        #[cfg(windows)]
        {
            let folder = windows::Storage::UserDataPaths::GetDefault()
                .and_then(|paths| paths.LocalAppData())
                .map_err(|e| Error::Link(e.to_string()))?;
            let root = std::path::PathBuf::from(folder.to_os_string());
            if !root.is_absolute() {
                return Err(Error::Gone);
            }
            Ok(root.join("peelwell-bluetooth"))
        }
    }

    fn claim_at(dir: &std::path::Path, id: &str) -> Result<Self, Error> {
        let io = |e: std::io::Error| Error::Link(e.to_string());
        #[cfg(unix)]
        {
            use std::os::unix::fs::{DirBuilderExt, MetadataExt};
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)
                .map_err(io)?;
            let meta = std::fs::symlink_metadata(dir).map_err(io)?;
            if !meta.is_dir()
                || meta.uid() != rustix::process::geteuid().as_raw()
                || meta.mode() & 0o022 != 0
            {
                return Err(io(std::io::Error::from(
                    std::io::ErrorKind::PermissionDenied,
                )));
            }
        }
        #[cfg(not(unix))]
        std::fs::create_dir_all(dir).map_err(io)?;
        let path = dir
            .canonicalize()
            .map_err(io)?
            .join(blake3::hash(id.as_bytes()).to_hex().as_str());
        crate::dirs::Ownership::process(&path, |p| crate::dirs::open_lock(p))
            .map_err(io)?
            .map(|owner| Self {
                owner,
                id: id.to_owned(),
            })
            .ok_or(Error::Busy)
    }
}

/// Only a successful connect grants authority to disconnect.
pub(crate) struct Peer {
    pub(crate) peripheral: Peripheral,
    pub(crate) pairing: PairingGuard,
    endpoint: Cell<Option<ManuallyDrop<crate::dirs::Ownership>>>,
}

impl Peer {
    pub(crate) async fn connect(
        peripheral: Peripheral,
        endpoint: Endpoint,
        limit: Duration,
    ) -> Result<Self, Error> {
        if crate::link::hardware_blocked() {
            return Err(Error::Link(crate::link::HARDWARE_BLOCKED.into()));
        }
        let pairing = PairingGuard::observe(&peripheral).await?;
        let until = Instant::now() + limit;
        // btleplug's BlueZ connect includes a ServicesResolved wait. Own the link
        // at Device1.Connect so failed discovery cannot strand a connection we opened.
        #[cfg(target_os = "linux")]
        let device = pairing.native_device()?.clone();
        #[cfg(target_os = "linux")]
        let connect = || async {
            device
                .connect()
                .await
                .map_err(|e| btleplug::Error::Other(e.into()))
        };
        #[cfg(target_vendor = "apple")]
        let connect = || connect_or_cancel(until, peripheral.connect(), peripheral.disconnect());
        #[cfg(not(any(target_os = "linux", target_vendor = "apple")))]
        let connect = || peripheral.connect();

        let attempt = connect_with_retries(until, || peripheral.is_connected(), connect, &pairing);
        let endpoint = match endpoint.while_connecting(until, attempt).await {
            Ok(endpoint) => endpoint,
            Err(error) => return Err(with_warning(error, pairing.warning().await)),
        };
        let peer = Self {
            peripheral,
            pairing,
            endpoint: Cell::new(Some(endpoint)),
        };
        let discover = async {
            #[cfg(target_os = "linux")]
            {
                // bluer subscribes to resolution changes before checking current state.
                device
                    .services()
                    .await
                    .map_err(|e| peer.pairing.error(btleplug::Error::Other(e.into())))?;
            }
            peer.peripheral
                .discover_services()
                .await
                .map_err(|e| peer.pairing.error(e))
        };
        peer.setup(until, discover).await?;
        Ok(peer)
    }

    pub(crate) async fn setup<T, E: std::fmt::Display + From<Error>>(
        &self,
        until: Instant,
        discovery: impl Future<Output = Result<T, E>>,
    ) -> Result<T, E> {
        finish_setup(until, discovery, self.finish()).await
    }

    pub(crate) async fn finish(&self) -> Option<String> {
        super::pairing::after_disconnect(
            self.endpoint.take()?,
            self.peripheral.disconnect(),
            self.peripheral.is_connected(),
            self.pairing.warning(),
        )
        .await
    }

    pub(crate) async fn setup_error<E: std::fmt::Display + From<Error>>(self, error: E) -> E {
        with_warning(error, self.finish().await)
    }
}

/// The endpoint is still leased while a service or notification failure closes the link.
async fn finish_setup<T, E: std::fmt::Display + From<Error>>(
    until: Instant,
    setup: impl Future<Output = Result<T, E>>,
    close: impl Future<Output = Option<String>>,
) -> Result<T, E> {
    let error = if Instant::now() >= until {
        Error::Timeout.into()
    } else {
        match timeout_at(until, setup).await {
            Ok(Ok(value)) => return Ok(value),
            Ok(Err(error)) => error,
            Err(_) => Error::Timeout.into(),
        }
    };
    Err(with_warning(error, close.await))
}

fn with_warning<E: std::fmt::Display + From<Error>>(error: E, warning: Option<String>) -> E {
    match warning {
        None => error,
        Some(warning) => Error::Link(format!("{error} {warning}")).into(),
    }
}

pub(crate) fn transport(e: btleplug::Error) -> Error {
    match e {
        btleplug::Error::NoAdapterAvailable => Error::NoAdapter,
        btleplug::Error::DeviceNotFound => Error::Gone,
        btleplug::Error::TimedOut(_) => Error::Timeout,
        btleplug::Error::NotConnected => Error::Disconnected,
        other => Error::Link(other.to_string()),
    }
}

/// A device heard advertising.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heard {
    pub id: String,
    pub name: String,
    pub rssi: Option<i16>,
}

pub struct Radio {
    adapter: Adapter,
}

impl Radio {
    /// The first adapter the system lists.
    pub async fn open() -> Result<Radio, Error> {
        if crate::link::hardware_blocked() {
            return Err(Error::Link(crate::link::HARDWARE_BLOCKED.into()));
        }
        timeout(Duration::from_secs(5), async {
            let manager = Manager::new().await.map_err(transport)?;
            let adapter = manager
                .adapters()
                .await
                .map_err(transport)?
                .into_iter()
                .next()
                .ok_or(Error::NoAdapter)?;
            Ok(Radio { adapter })
        })
        .await
        .map_err(|_| Error::Timeout)?
    }

    /// Listens to advertisements for up to `window`, keeping devices whose name `keep`
    /// accepts. Stops early once `wanted` is heard.
    pub async fn listen(
        &self,
        window: Duration,
        wanted: Option<&str>,
        keep: impl Fn(&str) -> bool,
    ) -> Result<Vec<Heard>, Error> {
        let scan = async {
            let mut events = self.adapter.events().await.map_err(transport)?;
            self.adapter
                .start_scan(ScanFilter::default())
                .await
                .map_err(transport)?;
            let mut heard: HashMap<String, Heard> = HashMap::new();
            let until = Instant::now() + window;
            // Devices the adapter already knows may not advertise again within the window.
            for p in self.adapter.peripherals().await.map_err(transport)? {
                self.note(&p, &keep, &mut heard).await;
            }
            while wanted.is_none_or(|id| !heard.contains_key(id)) {
                let left = until.saturating_duration_since(Instant::now());
                let Ok(Some(event)) = timeout(left, events.next()).await else {
                    break;
                };
                let id = match event {
                    CentralEvent::DeviceDiscovered(id)
                    | CentralEvent::DeviceUpdated(id)
                    | CentralEvent::RssiUpdate { id, .. } => id,
                    _ => continue,
                };
                if let Ok(p) = self.adapter.peripheral(&id).await {
                    self.note(&p, &keep, &mut heard).await;
                }
            }
            Ok::<Vec<Heard>, Error>(heard.into_values().collect())
        };
        let result = timeout(window + Duration::from_secs(5), scan).await;
        let stopped = timeout(Duration::from_secs(3), self.adapter.stop_scan()).await;
        let heard = result.map_err(|_| Error::Timeout)??;
        stopped.map_err(|_| Error::Timeout)?.map_err(transport)?;
        Ok(heard)
    }

    async fn note(
        &self,
        p: &Peripheral,
        keep: &impl Fn(&str) -> bool,
        heard: &mut HashMap<String, Heard>,
    ) {
        let Ok(Some(props)) = p.properties().await else {
            return;
        };
        let Some(name) = props.local_name.or(props.advertisement_name) else {
            return;
        };
        if keep(&name) {
            let id = p.id().to_string();
            heard.insert(
                id.clone(),
                Heard {
                    id,
                    name,
                    rssi: props.rssi,
                },
            );
        }
    }

    /// A device the adapter has heard, by ID.
    pub async fn peripheral(&self, id: &str) -> Result<Peripheral, Error> {
        timeout(Duration::from_secs(5), self.adapter.peripherals())
            .await
            .map_err(|_| Error::Timeout)?
            .map_err(transport)?
            .into_iter()
            .find(|p| p.id().to_string() == id)
            .ok_or(Error::Gone)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{path::Path, process::Command};

    #[test]
    fn simulated_connections_cannot_claim_a_physical_endpoint() {
        assert!(
            matches!(Endpoint::claim("fake/printer"), Err(Error::Link(reason)) if reason == crate::link::HARDWARE_BLOCKED)
        );
    }

    #[cfg(unix)]
    #[test]
    fn an_unsafe_lease_directory_or_symlink_never_grants_ownership() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let sandbox = tempfile::tempdir().unwrap();
        let namespace = sandbox.path().join("leases");
        let name = "fake/printer";
        symlink(sandbox.path(), &namespace).unwrap();
        assert!(matches!(
            Endpoint::claim_at(&namespace, name),
            Err(Error::Link(_))
        ));
        std::fs::remove_file(&namespace).unwrap();
        std::fs::create_dir(&namespace).unwrap();
        std::fs::set_permissions(&namespace, std::fs::Permissions::from_mode(0o777)).unwrap();
        assert!(matches!(
            Endpoint::claim_at(&namespace, name),
            Err(Error::Link(_))
        ));
        std::fs::set_permissions(&namespace, std::fs::Permissions::from_mode(0o700)).unwrap();
        let target = sandbox.path().join("other");
        std::fs::write(&target, b"unchanged").unwrap();
        symlink(
            &target,
            namespace.join(blake3::hash(name.as_bytes()).to_hex().as_str()),
        )
        .unwrap();
        assert!(matches!(
            Endpoint::claim_at(&namespace, name),
            Err(Error::Link(_))
        ));
        assert_eq!(std::fs::read(target).unwrap(), b"unchanged");
    }

    /// Exercise the same lease obtained before either verification or dispatch reaches a radio.
    #[test]
    fn a_verifier_in_a_second_process_cannot_touch_the_printing_endpoint() {
        const CHILD: &str = "PEELWELL_TEST_BLE_ENDPOINT";
        // Mirror the actual per-user namespace inside the fixture. This also exercises
        // the platform lookup without putting test files in the user's lock directory.
        let namespace = |root: &Path| {
            let platform = Endpoint::directory().unwrap();
            root.join(
                blake3::hash(platform.as_os_str().as_encoded_bytes())
                    .to_hex()
                    .as_str(),
            )
        };
        if let Some(dir) = std::env::var_os(CHILD) {
            let dir = Path::new(&dir);
            match Endpoint::claim_at(&namespace(dir), "fake/printer") {
                Err(Error::Busy) => assert!(!dir.join("finished").exists()),
                Ok(_lease) => {
                    assert!(dir.join("finished").is_file());
                    std::fs::write(dir.join("operations"), "verify,disconnect").unwrap();
                }
                Err(e) => panic!("unexpected lease failure: {e}"),
            }
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let leases = namespace(root);
        let printing = Endpoint::claim_at(&leases, "fake/printer").unwrap();
        let other = Endpoint::claim_at(&leases, "different/printer").unwrap();
        assert_ne!(other.id, printing.id);
        let verifier_home = root.join("other-profile");
        std::fs::create_dir(&verifier_home).unwrap();
        let worker = || {
            Command::new(std::env::current_exe().unwrap())
                .args(["--exact", std::thread::current().name().unwrap()])
                .env(CHILD, root)
                .env("HOME", &verifier_home)
                .env("USERPROFILE", &verifier_home)
                .env("LOCALAPPDATA", verifier_home.join("Local"))
                .env_remove("XDG_CONFIG_HOME")
                .env_remove("XDG_STATE_HOME")
                .env_remove("XDG_DATA_HOME")
                .env("PEELWELL_SIMULATED_PRINTER", "ok")
                .status()
                .unwrap()
        };
        assert!(worker().success());
        assert!(!root.join("operations").exists());
        drop(printing);
        std::fs::write(root.join("finished"), "").unwrap();
        assert!(worker().success());
        assert_eq!(
            std::fs::read(root.join("operations")).unwrap(),
            b"verify,disconnect"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn stalled_services_close_the_native_connection_and_allow_the_next_verify() {
        let connected = Cell::new(false);
        let disconnects = Cell::new(0);
        let lease = tempfile::tempdir().unwrap();
        let pairing = PairingGuard::seen(true);
        let connect = || {
            connect_with_retries(
                Instant::now() + Duration::from_secs(35),
                || std::future::ready(Ok(connected.get())),
                || {
                    connected.set(true);
                    std::future::ready(Ok(()))
                },
                &pairing,
            )
        };
        let _owner = Endpoint::claim_at(lease.path(), "fake").unwrap();
        connect().await.unwrap();
        let limit = Duration::from_secs(2);
        let result = finish_setup(
            Instant::now() + limit,
            std::future::pending::<Result<(), Error>>(),
            async {
                assert!(matches!(
                    Endpoint::claim_at(lease.path(), "fake"),
                    Err(Error::Busy)
                ));
                assert!(connected.replace(false));
                disconnects.set(disconnects.get() + 1);
                None
            },
        )
        .await;
        assert_eq!(result, Err(Error::Timeout));
        drop(_owner);
        let _verifier = Endpoint::claim_at(lease.path(), "fake").unwrap();
        connect().await.unwrap();
        finish_setup(
            Instant::now() + limit,
            std::future::ready(Ok::<_, Error>(())),
            async { panic!("successful discovery closed the printer") },
        )
        .await
        .unwrap();
        assert!(connected.get());
        assert_eq!(disconnects.get(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_late_native_success_is_closed_before_discovery() {
        let connected = Cell::new(false);
        let until = Instant::now() + Duration::from_secs(35);
        connect_with_retries(
            until,
            || std::future::ready(Ok(connected.get())),
            || async {
                sleep_until(until + Duration::from_secs(1)).await;
                connected.set(true);
                Ok(())
            },
            &PairingGuard::seen(true),
        )
        .await
        .unwrap();
        let started_discovery = Cell::new(false);
        let result = finish_setup(
            until,
            async {
                started_discovery.set(true);
                Ok::<_, Error>(())
            },
            async {
                assert!(connected.replace(false));
                None
            },
        )
        .await;
        assert_eq!(result, Err(Error::Timeout));
        assert!(!started_discovery.get());
        assert!(!connected.get());
    }

    #[tokio::test(start_paused = true)]
    async fn native_cancellation_keeps_the_endpoint_through_a_late_connection() {
        let leases = tempfile::tempdir().unwrap();
        let owner = Endpoint::claim_at(leases.path(), "fake").unwrap();
        let until = Instant::now() + Duration::from_secs(1);
        let connected = Cell::new(false);
        let outcome = connect_or_cancel(
            until,
            async {
                sleep_until(until + Duration::from_millis(100)).await;
                connected.set(true);
                Ok(())
            },
            async {
                sleep_until(until + Duration::from_millis(200)).await;
                assert!(connected.replace(false));
                Ok(())
            },
        );
        let contender = async {
            sleep_until(until + Duration::from_millis(150)).await;
            assert!(connected.get());
            assert!(matches!(
                Endpoint::claim_at(leases.path(), "fake"),
                Err(Error::Busy)
            ));
        };
        let (result, ()) = tokio::join!(
            async {
                let result = outcome.await;
                drop(owner);
                result
            },
            contender
        );
        assert!(matches!(result, Err(btleplug::Error::TimedOut(_))));
        assert!(!connected.get());
        assert_eq!(
            Endpoint::claim_at(leases.path(), "fake").unwrap().id,
            "fake"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn an_unresolved_native_connect_holds_only_its_endpoint_until_process_exit() {
        const CHILD: &str = "PEELWELL_TEST_STALLED_NATIVE";
        if let Some(path) = std::env::var_os(CHILD) {
            let dir = Path::new(&path);
            let endpoint = Endpoint::claim_at(dir, "pending").unwrap();
            let until = Instant::now() + Duration::from_secs(1);
            let attempt = connect_or_cancel(until, std::future::pending(), std::future::pending());
            let error = endpoint
                .while_connecting(until, async { attempt.await.map_err(transport) })
                .await;
            assert!(matches!(error, Err(Error::Link(reason)) if reason.contains("Quit Peelwell")));
            assert_eq!(Instant::now() - until, Duration::from_secs(5));
            assert!(matches!(
                Endpoint::claim_at(dir, "pending"),
                Err(Error::Busy)
            ));
            assert!(Endpoint::claim_at(dir, "other").is_ok());
            return;
        }
        let leases = tempfile::tempdir().unwrap();
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", std::thread::current().name().unwrap()])
            .env(CHILD, leases.path())
            .status()
            .unwrap();
        assert!(child.success());
        assert!(Endpoint::claim_at(leases.path(), "pending").is_ok());
    }

    #[tokio::test(start_paused = true)]
    async fn unresolved_disconnects_exclude_a_second_process_after_close_and_failed_setup() {
        const CHILD: &str = "PEELWELL_TEST_DISCONNECT_LEASES";
        let paths = ["normal", "setup failure", "outer timeout"];
        if let Some(path) = std::env::var_os(CHILD) {
            for name in paths {
                assert!(matches!(
                    Endpoint::claim_at(Path::new(&path), name),
                    Err(Error::Busy)
                ));
            }
            assert!(Endpoint::claim_at(Path::new(&path), "closed").is_ok());
            return;
        }

        let dir = tempfile::tempdir().unwrap();
        for name in paths.into_iter().chain(["closed"]) {
            let endpoint = Endpoint::claim_at(dir.path(), name).unwrap();
            let until = Instant::now() + Duration::from_secs(1);
            let owner = endpoint
                .while_connecting(until, async { Ok(()) })
                .await
                .unwrap();
            let close = crate::link::pairing::after_disconnect(
                owner,
                async {
                    if name == "outer timeout" {
                        tokio::time::sleep(Duration::from_millis(1_900)).await;
                        Err(btleplug::Error::TimedOut(Duration::from_secs(1)))
                    } else if name == "closed" {
                        Ok(())
                    } else {
                        std::future::pending().await
                    }
                },
                async {
                    if name == "outer timeout" {
                        std::future::pending().await
                    } else {
                        Ok(false)
                    }
                },
                async {
                    if name == "outer timeout" {
                        std::future::pending().await
                    } else {
                        None
                    }
                },
            );
            match name {
                "setup failure" => {
                    let error =
                        finish_setup(until, async { Err::<(), _>(Error::Gone) }, close).await;
                    assert!(
                        matches!(error, Err(Error::Link(reason)) if reason.contains("Quit Peelwell"))
                    );
                }
                "outer timeout" => {
                    let started = Instant::now();
                    let (_, warning) = crate::device::close_result(Ok(()), close).await.unwrap();
                    let warning = warning.unwrap();
                    assert!(
                        warning.contains("quit Peelwell") && warning.contains("verify"),
                        "{warning}"
                    );
                    assert_eq!(started.elapsed(), Duration::from_secs(5));
                }
                "normal" => assert!(close.await.unwrap().contains("Quit Peelwell")),
                "closed" => assert_eq!(close.await, None),
                _ => unreachable!(),
            }
        }
        let challenger = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", std::thread::current().name().unwrap()])
            .env(CHILD, dir.path())
            .status()
            .unwrap();
        assert!(challenger.success());
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_connect_cannot_release_its_already_submitted_cancellation() {
        let until = Instant::now() + Duration::from_secs(1);
        let cleaned = Cell::new(false);
        let result = connect_or_cancel(
            until,
            async {
                sleep_until(until + Duration::from_millis(1)).await;
                Err(btleplug::Error::DeviceNotFound)
            },
            async {
                sleep_until(until + Duration::from_millis(10)).await;
                cleaned.set(true);
                Ok(())
            },
        )
        .await;
        assert!(matches!(result, Err(btleplug::Error::TimedOut(_))));
        assert!(cleaned.get());
    }

    #[tokio::test(start_paused = true)]
    async fn an_existing_or_racing_connection_does_not_grant_disconnect_ownership() {
        for already_up in [false, true] {
            let attempts = Cell::new(0);
            let result = connect_with_retries(
                Instant::now() + Duration::from_secs(35),
                || std::future::ready(Ok(already_up)),
                || {
                    attempts.set(attempts.get() + 1);
                    std::future::ready(Err(btleplug::Error::RuntimeError(
                        "org.bluez.Error.AlreadyConnected".into(),
                    )))
                },
                &PairingGuard::seen(true),
            )
            .await;
            assert_eq!(result, Err(Error::Busy));
            assert_eq!(attempts.get(), usize::from(!already_up));
        }
    }
}

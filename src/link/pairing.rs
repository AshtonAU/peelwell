//! The system's Bluetooth pairing for a printer, observed around a Bluetooth LE connection on
//! Linux. This only reads BlueZ's device properties; Peelwell never pairs, trusts or removes a
//! device. BlueZ can still negotiate a bond by itself while connecting or reading an encrypted
//! characteristic, so a change is reported for the person to check.
use super::Error;
#[cfg(target_os = "linux")]
use btleplug::api::Peripheral as _;
use btleplug::platform::Peripheral;
#[cfg(target_os = "linux")]
use std::time::Duration;

pub(crate) fn pair_manually() -> &'static str {
    crate::diag!("printer.protocol.link.pair")
}

pub(crate) struct PairingGuard {
    #[cfg(target_os = "linux")]
    device: Option<bluer::Device>,
    /// Whether the device was paired before connecting; `None` where it can't be read.
    before: Option<bool>,
}

impl PairingGuard {
    /// A guard that knows nothing: no refusal is read as a pairing problem and no warning is
    /// given. For connections that go ahead when BlueZ can't be asked.
    #[cfg(any(test, not(target_os = "linux")))]
    pub(crate) fn unknown() -> Self {
        Self {
            #[cfg(target_os = "linux")]
            device: None,
            before: None,
        }
    }

    /// A guard for a device seen paired or not, for tests.
    #[cfg(test)]
    pub(crate) fn seen(paired: bool) -> Self {
        Self {
            #[cfg(target_os = "linux")]
            device: None,
            before: Some(paired),
        }
    }

    /// Reads the device's pairing before connecting.
    #[cfg(target_os = "linux")]
    pub(crate) async fn observe(peripheral: &Peripheral) -> Result<Self, Error> {
        if super::hardware_blocked() {
            return Err(Error::Link(super::HARDWARE_BLOCKED.into()));
        }
        let id = peripheral.id().to_string();
        let (adapter, address) = bluez_device(&id)
            .ok_or_else(|| Error::Link(crate::diag!("printer.protocol.link.pair_record").into()))?;
        let read = async {
            let session = bluer::Session::new().await?;
            let device = session.adapter(adapter)?.device(address)?;
            let paired = device.is_paired().await?;
            Ok::<_, bluer::Error>((device, paired))
        };
        let (device, paired) = tokio::time::timeout(Duration::from_secs(3), read)
            .await
            .map_err(|_| Error::Link(crate::diag!("printer.protocol.link.pair_check").into()))?
            .map_err(|e| {
                Error::Link(format!(
                    "{} {e}",
                    crate::diag!("printer.protocol.link.pair_check")
                ))
            })?;
        Ok(Self {
            device: Some(device),
            before: Some(paired),
        })
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn native_device(&self) -> Result<&bluer::Device, Error> {
        self.device.as_ref().ok_or(Error::Gone)
    }

    #[cfg(not(target_os = "linux"))]
    pub(crate) async fn observe(_: &Peripheral) -> Result<Self, Error> {
        Ok(Self::unknown())
    }

    /// A platform error, recognised as a refusal for want of pairing on an unpaired device.
    /// The device was read as not paired before connecting.
    pub(crate) fn unpaired_before(&self) -> bool {
        self.before == Some(false)
    }

    pub(crate) fn error(&self, error: btleplug::Error) -> Error {
        guarded_error(self.before, error)
    }

    /// Compares the pairing now with the pairing before connecting. Call after disconnecting.
    #[cfg(target_os = "linux")]
    pub(crate) async fn warning(&self) -> Option<String> {
        let (before, device) = (self.before?, self.device.as_ref()?);
        let after = tokio::time::timeout(Duration::from_secs(2), device.is_paired()).await;
        compare(before, after.ok().and_then(Result::ok))
    }

    #[cfg(not(target_os = "linux"))]
    pub(crate) async fn warning(&self) -> Option<String> {
        None
    }
}

/// Disconnects (which also cancels a connection still being made), then reads the pairing
/// again, so the final reading is after the link is gone. A disconnection that can't be
/// confirmed is itself a warning; a link that had already dropped is a clean disconnection.
pub(crate) async fn after_disconnect(
    lease: std::mem::ManuallyDrop<crate::dirs::Ownership>,
    disconnect: impl Future<Output = Result<(), btleplug::Error>>,
    still_connected: impl Future<Output = Result<bool, btleplug::Error>>,
    pairing_warning: impl Future<Output = Option<String>>,
) -> Option<String> {
    let wait = std::time::Duration::from_secs(2);
    // Leave time to read the pairing even when disconnecting doesn't return.
    let clean = match tokio::time::timeout(wait, disconnect).await {
        Ok(Ok(())) => true,
        Ok(Err(e)) if not_connected(&e) => true,
        // A completed error can leave the link down. A pending native disconnect
        // can still run later, even if a snapshot already shows the device offline.
        Err(_) => false,
        Ok(Err(_)) => matches!(
            tokio::time::timeout(wait, still_connected).await,
            Ok(Ok(false))
        ),
    };
    if clean {
        let _lease = std::mem::ManuallyDrop::into_inner(lease);
        return pairing_warning.await;
    }
    let detail = crate::diag!("workflow.printer.warning.disconnect");
    Some(match pairing_warning.await {
        Some(warning) => format!("{detail} {warning}"),
        None => detail.into(),
    })
}

/// The link wasn't connected. On BlueZ, btleplug reports this as an opaque error naming
/// `NotConnected` rather than as [`btleplug::Error::NotConnected`].
fn not_connected(error: &btleplug::Error) -> bool {
    matches!(error, btleplug::Error::NotConnected)
        || format!("{error:?} {error}").contains("NotConnected")
}

#[cfg(any(target_os = "linux", test))]
fn compare(before: bool, after: Option<bool>) -> Option<String> {
    if after == Some(before) {
        return None;
    }
    Some(
        match after {
            Some(true) => crate::diag!("workflow.printer.warning.paired"),
            Some(false) => crate::diag!("workflow.printer.warning.unpaired"),
            None => crate::diag!("workflow.printer.warning.pairing_unknown"),
        }
        .into(),
    )
}

/// The adapter and address of BlueZ's device object, from a btleplug ID such as
/// `hci0/dev_AA_BB_CC_DD_EE_FF`, so the same adapter's record is read.
#[cfg(target_os = "linux")]
fn bluez_device(id: &str) -> Option<(&str, bluer::Address)> {
    let (adapter, device) = id.split_once('/')?;
    let number = adapter.strip_prefix("hci")?;
    if number.is_empty() || !number.bytes().all(|n| n.is_ascii_digit()) {
        return None;
    }
    let address = device
        .strip_prefix("dev_")?
        .replace('_', ":")
        .parse()
        .ok()?;
    Some((adapter, address))
}

fn guarded_error(before: Option<bool>, error: btleplug::Error) -> Error {
    if before == Some(false) && authentication_failure(&error) {
        Error::PairingRequired
    } else {
        Error::Link(error.to_string())
    }
}

/// Whether a platform error is a refusal for want of authentication, authorisation or
/// encryption. D-Bus can carry BlueZ's error name apart from the readable message, and
/// btleplug exposes both through its debug form.
pub(crate) fn authentication_failure(error: &btleplug::Error) -> bool {
    let details = format!("{error:?} {error}").to_ascii_lowercase();
    [
        "authentication",
        "notauthorized",
        "not authorized",
        "encrypt",
        "auth-failed",
        "insufficient authorization",
        "requires authorization",
        "key missing",
        "att error: 0x05",
        "att error: 0x08",
        "att error: 0x0c",
        "att error: 0x0f",
        "att error 0x05",
        "att error 0x08",
        "att error 0x0c",
        "att error 0x0f",
    ]
    .iter()
    .any(|phrase| details.contains(phrase))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lease(dir: &tempfile::TempDir, id: &str) -> std::mem::ManuallyDrop<crate::dirs::Ownership> {
        let path = dir.path().join(id);
        std::mem::ManuallyDrop::new(
            crate::dirs::Ownership::process(&path, |p| crate::dirs::open_lock(p))
                .unwrap()
                .unwrap(),
        )
    }

    #[tokio::test]
    async fn the_final_pairing_read_follows_the_disconnection() {
        let leases = tempfile::tempdir().unwrap();
        let stopped = std::cell::Cell::new(false);
        let disconnect = async {
            stopped.set(true);
            Ok(())
        };
        let compare = async {
            assert!(stopped.get());
            Some(String::from("pairing changed"))
        };
        assert_eq!(
            after_disconnect(
                lease(&leases, "clean"),
                disconnect,
                async { Err(btleplug::Error::NotConnected) },
                compare
            )
            .await
            .as_deref(),
            Some("pairing changed")
        );
        let failed =
            || std::future::ready(Err(btleplug::Error::TimedOut(std::time::Duration::ZERO)));
        let stuck = after_disconnect(
            lease(&leases, "stuck"),
            failed(),
            async { Err(btleplug::Error::NotConnected) },
            async { None },
        )
        .await
        .unwrap();
        assert!(
            stuck.contains("Bluetooth pairing warning:") && stuck.contains("couldn't be confirmed")
        );
        let up = after_disconnect(lease(&leases, "up"), failed(), async { Ok(true) }, async {
            None
        })
        .await;
        assert!(up.is_some(), "a link still up after a failed disconnect");
    }

    #[tokio::test]
    async fn a_link_that_already_dropped_disconnects_cleanly() {
        let leases = tempfile::tempdir().unwrap();
        let bluez = || {
            std::future::ready(Err(btleplug::Error::Other(
                "org.bluez.Error.NotConnected: Not Connected".into(),
            )))
        };
        assert_eq!(
            after_disconnect(
                lease(&leases, "down"),
                bluez(),
                async { Err(btleplug::Error::NotConnected) },
                async { None }
            )
            .await,
            None
        );
        let gone = std::future::ready(Err(btleplug::Error::RuntimeError("abort".into())));
        assert_eq!(
            after_disconnect(lease(&leases, "down"), gone, async { Ok(false) }, async {
                None
            })
            .await,
            None
        );
        // A real pairing change is still reported.
        let changed = after_disconnect(
            lease(&leases, "down"),
            bluez(),
            async { Err(btleplug::Error::NotConnected) },
            async { Some("pairing changed".to_owned()) },
        )
        .await;
        assert_eq!(changed.as_deref(), Some("pairing changed"));
    }

    #[tokio::test]
    async fn an_unknown_pairing_never_refuses_or_warns() {
        let unknown = PairingGuard::unknown();
        assert_eq!(unknown.warning().await, None);
        let refusal = btleplug::Error::RuntimeError("org.bluez.Error.AuthenticationFailed".into());
        assert!(matches!(unknown.error(refusal), Error::Link(_)));
    }

    #[test]
    fn pairing_changes_and_an_unreadable_final_state_are_reported() {
        assert!(compare(false, Some(false)).is_none());
        assert!(compare(true, Some(true)).is_none());
        assert!(
            compare(false, Some(true))
                .unwrap()
                .contains("became paired")
        );
        assert!(
            compare(true, Some(false))
                .unwrap()
                .contains("lost its pairing")
        );
        assert!(compare(false, None).unwrap().contains("couldn't be read"));
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn the_pairing_read_uses_the_connection_s_own_adapter() {
        assert_eq!(
            bluez_device("hci3/dev_AA_BB_CC_DD_EE_FF"),
            Some(("hci3", bluer::Address([0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff])))
        );
        for invalid in [
            "hci/dev_AA_BB_CC_DD_EE_FF",
            "hci3/dev_AA_BB",
            "hci0/other",
            "hci0/dev_AA_BB_CC_DD_EE_FF/service0001",
        ] {
            assert_eq!(bluez_device(invalid), None, "{invalid}");
        }
    }

    #[test]
    fn only_an_unpaired_device_turns_a_security_refusal_into_pairing_required() {
        for detail in [
            "org.bluez.Error.AuthenticationFailed",
            "org.bluez.Error.NotAuthorized",
            "Insufficient Encryption",
            "Attribute requires authorization before write",
            "ATT error: 0x05",
        ] {
            let error = || btleplug::Error::RuntimeError(detail.into());
            assert_eq!(guarded_error(Some(false), error()), Error::PairingRequired);
            assert!(matches!(guarded_error(Some(true), error()), Error::Link(_)));
            assert!(matches!(guarded_error(None, error()), Error::Link(_)));
        }
        assert!(!authentication_failure(&btleplug::Error::NotConnected));
    }
}

use std::future::Future;

use dacpilot_protocol::DeviceCommand;

/// A serial number identifying a particular unit, scoped to its registered driver.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeviceIdentity {
    pub(crate) driver: &'static str,
    serial: String,
}

impl DeviceIdentity {
    pub fn from_serial(driver: &'static str, serial: &str) -> Option<Self> {
        let serial = serial.trim();
        if serial.is_empty()
            || serial.chars().any(char::is_control)
            || serial.chars().all(|c| c == '0')
            || ["unknown", "none", "n/a", "default"]
                .iter()
                .any(|placeholder| serial.eq_ignore_ascii_case(placeholder))
        {
            return None;
        }
        Some(Self {
            driver,
            serial: serial.to_owned(),
        })
    }

    pub fn serial(&self) -> &str {
        &self.serial
    }

    pub fn matches(&self, candidate: Option<&Self>) -> bool {
        candidate == Some(self)
    }
}

/// Rules shared by desktop discovery and an individual CLI invocation.
#[derive(Clone, Debug)]
pub struct CompanionTarget {
    pub driver: String,
    pub identity: Option<DeviceIdentity>,
}

impl CompanionTarget {
    pub fn new(driver: &str, identity: Option<&DeviceIdentity>) -> Option<Self> {
        (driver == "fiio-btr17" || identity.is_some()).then(|| Self {
            driver: driver.to_owned(),
            identity: identity.cloned(),
        })
    }

    /// Some(true) is a serial match, Some(false) is a read-only model match.
    pub fn match_unit(&self, driver: &str, identity: Option<&DeviceIdentity>) -> Option<bool> {
        if self.driver != driver || identity.is_some_and(|id| id.driver != driver) {
            return None;
        }
        match (&self.identity, identity) {
            (Some(usb), Some(ble)) => usb.matches(Some(ble)).then_some(true),
            _ if driver == "fiio-btr17" => Some(false),
            _ => None,
        }
    }

    pub fn select<'a>(
        candidates: &'a [dacpilot_protocol::BleCandidate],
        pinned: Option<&str>,
    ) -> Option<&'a dacpilot_protocol::BleCandidate> {
        match (pinned, candidates) {
            (Some(id), _) => candidates.iter().find(|c| c.id == id),
            (None, [only]) => Some(only),
            _ => None,
        }
    }
}

/// Poll only the selected transport. USB owns UAC PEQ, BLE owns the settings.
pub async fn execute_hybrid<T>(
    command: &DeviceCommand,
    usb: impl Future<Output = T>,
    ble: impl Future<Output = T>,
) -> T {
    if command.is_peq_command() {
        usb.await
    } else {
        ble.await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_requires_btr17_and_never_overrides_another_serial_or_source() {
        let serial = DeviceIdentity::from_serial("fiio-btr17", "unit-1");
        let other = DeviceIdentity::from_serial("fiio-btr17", "unit-2");
        let usb = CompanionTarget::new("fiio-btr17", serial.as_ref()).unwrap();
        assert_eq!(usb.match_unit("fiio-btr17", serial.as_ref()), Some(true));
        assert_eq!(usb.match_unit("fiio-btr17", None), Some(false));
        assert_eq!(usb.match_unit("fiio-btr17", other.as_ref()), None);
        assert_eq!(usb.match_unit("fiio-btr15", None), None);
        let blank = CompanionTarget::new("fiio-btr17", None).unwrap();
        assert_eq!(blank.match_unit("fiio-btr17", serial.as_ref()), Some(false));
        assert_eq!(blank.match_unit("fiio-btr17", None), Some(false));
        assert!(CompanionTarget::new("fiio-btr15", None).is_none());
        let peers = ["a", "b"].map(|id| dacpilot_protocol::BleCandidate {
            id: id.into(),
            name: "FiiO BTR17".into(),
        });
        assert!(CompanionTarget::select(&peers, None).is_none());
        assert_eq!(CompanionTarget::select(&peers, Some("b")), Some(&peers[1]));
        assert_eq!(CompanionTarget::select(&peers[..1], None), Some(&peers[0]));
        assert!(CompanionTarget::select(&peers[..1], Some("b")).is_none());
    }

    #[test]
    fn match_requires_serial_and_driver() {
        let usb = DeviceIdentity::from_serial("btr17", "unit-1").unwrap();
        for other in [
            None,
            DeviceIdentity::from_serial("btr17", "unit-2"),
            DeviceIdentity::from_serial("btr15", "unit-1"),
            DeviceIdentity::from_serial("btr17", "0000"),
        ] {
            assert!(!usb.matches(other.as_ref()));
        }
        assert!(usb.matches(DeviceIdentity::from_serial("btr17", "unit-1").as_ref()));
    }
}

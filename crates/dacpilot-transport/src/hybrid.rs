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

    pub fn matches(&self, candidate: Option<&Self>) -> bool {
        candidate == Some(self)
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

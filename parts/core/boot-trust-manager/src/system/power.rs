//! Reads the power supply state of the machine.

use std::{fs, path::Path};

use log::debug;

/// Where the kernel lists the batteries and chargers.
const POWER_SUPPLY_DIRECTORY: &str = "/sys/class/power_supply";

/// Battery charge in percent below which the battery counts as low.
/// Firmware updaters commonly use the same limit.
pub const LOW_BATTERY_PERCENT: u8 = 30;

/// Tells whether the machine runs on a nearly empty battery. A machine
/// that is plugged in, or that reports no battery, never counts as low.
pub fn is_battery_low() -> bool {
    is_battery_low_in_directory(Path::new(POWER_SUPPLY_DIRECTORY))
}

fn is_battery_low_in_directory(power_supplies: &Path) -> bool {
    let entries = match fs::read_dir(power_supplies) {
        Ok(entries) => entries,
        Err(error) => {
            debug!("Failed to read {power_supplies:?}: {error}");
            return false;
        }
    };

    let mut capacities = Vec::new();

    for supply in entries.flatten().map(|entry| entry.path()) {
        let property = |name: &str| {
            fs::read_to_string(supply.join(name))
                .ok()
                .map(|value| value.trim().to_string())
        };

        if property("type").as_deref() == Some("Battery") {
            if let Some(capacity) =
                property("capacity").and_then(|value| value.parse::<u8>().ok())
            {
                debug!("Battery {supply:?} is at {capacity}%");
                capacities.push(capacity);
            }
        } else if property("online").as_deref() == Some("1") {
            debug!("External power {supply:?} is online");
            return false;
        }
    }

    capacities
        .iter()
        .max()
        .is_some_and(|&capacity| capacity < LOW_BATTERY_PERCENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn write_supply(directory: &Path, name: &str, properties: &[(&str, &str)]) {
        let supply = directory.join(name);
        fs::create_dir(&supply).unwrap();
        for (key, value) in properties {
            fs::write(supply.join(key), value).unwrap();
        }
    }

    #[test]
    fn test_battery_below_threshold_is_low() {
        let directory = TempDir::new().unwrap();
        write_supply(
            directory.path(),
            "BAT0",
            &[("type", "Battery"), ("capacity", "15")],
        );

        assert!(is_battery_low_in_directory(directory.path()));
    }

    #[test]
    fn test_external_power_is_not_low() {
        let directory = TempDir::new().unwrap();
        write_supply(
            directory.path(),
            "BAT0",
            &[("type", "Battery"), ("capacity", "15")],
        );
        write_supply(
            directory.path(),
            "AC0",
            &[("type", "Mains"), ("online", "1")],
        );

        assert!(!is_battery_low_in_directory(directory.path()));
    }

    #[test]
    fn test_unreadable_power_supplies_are_not_low() {
        assert!(!is_battery_low_in_directory(Path::new("/nonexistent")));
    }
}

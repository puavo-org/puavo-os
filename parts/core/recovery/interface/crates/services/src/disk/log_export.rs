//! Saves the log of the recovery to a USB stick the person inserted, so the
//! log of a device whose recovery failed can be read on another computer.
//! Nothing is written unless the person asks for it, and never to an EFI
//! partition.

use std::fs::{self, File};
use std::io;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use log::{debug, warn};

use super::block_device::{
    UdevProperty, WRITABLE_OPTIONS, describe_disk, disk_name_of,
    find_block_devices, is_efi_partition, mount, unmount,
};

const MOUNTPOINT: &str = "/run/puavo-recovery/log-export";
/// A partition of a USB disk with a FAT file system, which most computers
/// read.
const USB_FAT_PARTITION: [UdevProperty; 2] = [
    UdevProperty { name: "ID_BUS", value: "usb" },
    UdevProperty { name: "ID_FS_TYPE", value: "vfat" },
];
const FILE_PREFIX: &str = "puavo-recovery-log";
const TEMPORARY_EXTENSION: &str = "tmp";
/// The longest serial number a file name takes. The bundle that claims it
/// is not verified.
const MAX_SERIAL_NUMBER_LENGTH: usize = 32;
/// The journal of the interface, with the lines of the boot trust manager,
/// of the kernel and of the service manager. The other services are left
/// out, since nothing shows that their lines contain no secret.
const JOURNAL_SOURCES: [&str; 5] = [
    "_SYSTEMD_UNIT=puavo-recovery-interface.service",
    "+",
    "_TRANSPORT=kernel",
    "+",
    "_PID=1",
];

/// Why the log was not saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogExportFailure {
    /// No USB stick with a FAT file system is inserted.
    NoUsbStick,
    /// The log was saved, but the stick is still mounted.
    StickNotUnmounted,
    Failed,
}

/// Writes the journal of this start of the device to the first USB stick
/// with a FAT file system, in a file such as
/// puavo-recovery-log-PF3ABC12-1764835200.txt. Gives a description of the
/// disk it used.
pub fn save_log(serial_number: &str) -> Result<String, LogExportFailure> {
    let partitions = find_block_devices(&USB_FAT_PARTITION)
        .map_err(log_export_failure("look for USB sticks"))?;
    // The EFI partition of a stick, such as an install stick, stays clean.
    let partition = partitions
        .iter()
        .filter(|device| !is_efi_partition(device))
        .find_map(|device| device.devnode().map(Path::to_path_buf))
        .ok_or(LogExportFailure::NoUsbStick)?;

    let mountpoint = Path::new(MOUNTPOINT);
    mount(&partition, mountpoint, WRITABLE_OPTIONS)
        .map_err(log_export_failure("mount the USB stick"))?;
    // The stick is unmounted before the result is checked, so it can be
    // pulled out after a failed write too.
    let journal_written = write_journal(mountpoint, serial_number);
    let stick_unmounted = unmount(mountpoint);
    journal_written.map_err(log_export_failure("write the log"))?;
    debug!("saved the log to {}", partition.display());
    if let Err(error) = stick_unmounted {
        warn!("failed to unmount the USB stick: {error}");
        return Err(LogExportFailure::StickNotUnmounted);
    }
    Ok(describe_stick(&partition))
}

/// Writes the journal into a new file in a directory, and to the disk. A
/// failed write leaves no file.
fn write_journal(directory: &Path, serial_number: &str) -> io::Result<()> {
    let path = directory.join(log_file_name(serial_number));
    let temporary = path.with_extension(TEMPORARY_EXTENSION);
    let written = write_journal_to(&temporary);
    if let Err(error) = written {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    fs::rename(&temporary, &path)
}

fn write_journal_to(path: &Path) -> io::Result<()> {
    let file = File::create(path)?;
    let status = Command::new("journalctl")
        .args(["--boot", "--no-pager", "--output=short-monotonic"])
        .args(JOURNAL_SOURCES)
        .stdout(Stdio::from(file.try_clone()?))
        .status()?;
    if !status.success() {
        return Err(io::Error::other(format!(
            "journalctl ended with {status}"
        )));
    }
    file.sync_all()
}

/// A file name with the serial number when it is safe in one, and the
/// seconds since 1970.
fn log_file_name(serial_number: &str) -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|time| time.as_secs())
        .unwrap_or_default();
    match safe_serial_number(serial_number) {
        Some(serial_number) => {
            format!("{FILE_PREFIX}-{serial_number}-{seconds}.txt")
        }
        None => format!("{FILE_PREFIX}-{seconds}.txt"),
    }
}

/// A serial number of letters, digits and dashes, of a length a file name
/// takes.
fn safe_serial_number(serial_number: &str) -> Option<&str> {
    let safe = !serial_number.is_empty()
        && serial_number.len() <= MAX_SERIAL_NUMBER_LENGTH
        && serial_number
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-');
    safe.then_some(serial_number)
}

/// The description of the disk of a partition, or the partition when the
/// disk is not found.
fn describe_stick(partition: &Path) -> String {
    match disk_name_of(partition) {
        Ok(disk) => describe_disk(&disk),
        Err(error) => {
            warn!(
                "failed to find the disk of {}: {error}",
                partition.display()
            );
            partition.display().to_string()
        }
    }
}

/// A failure of a step of the export, with its cause in the log.
fn log_export_failure<E: std::fmt::Display>(
    step: &str,
) -> impl Fn(E) -> LogExportFailure + '_ {
    move |error| {
        warn!("failed to {step}: {error}");
        LogExportFailure::Failed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_safe_serial_number_goes_into_the_file_name() {
        assert_eq!(safe_serial_number("PF3ABC12"), Some("PF3ABC12"));
        assert_eq!(safe_serial_number("../../EFI"), None);
        assert_eq!(safe_serial_number(""), None);
        let long = "A".repeat(MAX_SERIAL_NUMBER_LENGTH + 1);
        assert_eq!(safe_serial_number(&long), None);
    }
}

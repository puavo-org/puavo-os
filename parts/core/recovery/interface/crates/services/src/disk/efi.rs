//! The files the installer leaves on the EFI partition of the device. It is
//! found on the disks by its recovery bundle, so the recovery may start from
//! another disk, such as a USB stick.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use log::{debug, warn};
use serde::Deserialize;

use super::block_device::{
    WRITABLE_OPTIONS, describe_disk, disk_name_of, disk_of,
    find_efi_partitions, mount, unmount,
};

const MOUNTPOINT: &str = "/run/puavo-recovery/efi";
/// Where each EFI partition is looked into for a bundle.
const PROBE_MOUNTPOINT: &str = "/run/puavo-recovery/probe";
/// A partition of another disk, such as a USB stick, is only read.
const READ_ONLY_OPTIONS: &str = "ro,nodev,nosuid,noexec";
const MOUNTS: &str = "/proc/self/mounts";

const BUNDLE: &str = "EFI/puavo/recovery.json";
const SAVED_REQUEST: &str = "EFI/puavo/recovery-request.json";
const MAX_SAVED_REQUEST_LENGTH: u64 = 16 * 1024;
const TEMPORARY_EXTENSION: &str = "tmp";
const MAX_BUNDLE_LENGTH: u64 = 8 * 1024;
const GRUB_ENVIRONMENT: &str = "EFI/puavo/grub/grubenv";
/// GRUB keeps its environment in a block of this size.
const MAX_GRUB_ENVIRONMENT_LENGTH: u64 = 1024;
const LOCALE_NAME: &str = "lang";
const SERVICE_ADDRESS: &str = "EFI/puavo/recovery/address";
/// An address is one line, so this is plenty.
const MAX_SERVICE_ADDRESS_LENGTH: u64 = 1024;

/// An EFI partition that contains a recovery bundle, as found on the disks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DevicePartition {
    /// The partition, such as /dev/nvme0n1p1.
    pub device: PathBuf,
    /// The serial number the bundle claims.
    pub serial_number: String,
    /// The disk of the partition, such as nvme0n1, with its model and size
    /// when the kernel tells them.
    pub disk: String,
}

/// The fields of the bundle that the person sees to recognise the device.
#[derive(Deserialize)]
struct BundleLabel {
    serial_number: String,
}

/// The EFI partition of the device.
pub struct EfiPartition {
    mountpoint: PathBuf,
    device: PathBuf,
}

impl EfiPartition {
    /// Mounts a partition as the EFI partition of the device, in place of
    /// one mounted earlier.
    pub fn mount_device(device: &Path) -> io::Result<Self> {
        let mountpoint = Path::new(MOUNTPOINT);
        if find_mounted_device(mountpoint)?.is_some() {
            unmount(mountpoint)?;
        }
        mount(device, mountpoint, WRITABLE_OPTIONS)?;
        debug!("mounted the EFI partition {}", device.display());
        Ok(EfiPartition {
            mountpoint: mountpoint.to_path_buf(),
            device: device.to_path_buf(),
        })
    }

    /// Finds the EFI partition of the device that is mounted.
    pub fn find_mounted() -> io::Result<Self> {
        let mountpoint = PathBuf::from(MOUNTPOINT);
        let device = find_mounted_device(&mountpoint)?.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "no EFI partition of the device is mounted",
            )
        })?;
        Ok(EfiPartition { mountpoint, device })
    }

    /// A partition of the tests in a directory.
    #[cfg(test)]
    pub fn in_directory(directory: &Path) -> Self {
        EfiPartition {
            mountpoint: directory.to_path_buf(),
            device: PathBuf::new(),
        }
    }

    /// Writes a recovery bundle, as the installer does.
    #[cfg(test)]
    pub fn write_bundle(&self, contents: &[u8]) -> io::Result<()> {
        let path = self.mountpoint.join(BUNDLE);
        if let Some(directory) = path.parent() {
            fs::create_dir_all(directory)?;
        }
        fs::write(path, contents)
    }

    /// The disk of the partition, such as /dev/nvme0n1.
    pub fn disk(&self) -> io::Result<PathBuf> {
        disk_of(&self.device)
    }

    /// The saved request, if there is one.
    pub fn read_saved_request(&self) -> io::Result<Option<Vec<u8>>> {
        self.read_optional_file(SAVED_REQUEST, MAX_SAVED_REQUEST_LENGTH)
    }

    /// Saves a request, so it continues after the device was turned off.
    /// A new file replaces the old one only when it is complete, and it is
    /// on the disk when this returns.
    pub fn write_saved_request(&self, contents: &[u8]) -> io::Result<()> {
        let path = self.mountpoint.join(SAVED_REQUEST);
        let temporary = path.with_extension(TEMPORARY_EXTENSION);
        let mut file = File::create(&temporary)?;
        file.write_all(contents)?;
        file.sync_all()?;
        fs::rename(&temporary, &path)?;
        // FAT keeps the size of a file in its directory entry, which only a
        // sync of the file under its new name writes.
        File::open(&path)?.sync_all()?;
        sync_directory(&path)?;
        debug!("saved the request");
        Ok(())
    }

    /// Removes the saved request, and a half written one that a power cut
    /// left behind. Each is overwritten with zeros first, since FAT leaves
    /// the bytes of a removed file in its free clusters.
    pub fn remove_saved_request(&self) -> io::Result<()> {
        let path = self.mountpoint.join(SAVED_REQUEST);
        for file in [path.with_extension(TEMPORARY_EXTENSION), path.clone()] {
            match overwrite_with_zeros(&file)
                .and_then(|()| fs::remove_file(&file))
            {
                Err(error) if error.kind() != io::ErrorKind::NotFound => {
                    return Err(error);
                }
                _ => {}
            }
        }
        debug!("removed the saved request");
        sync_directory(&path)
    }

    /// The recovery bundle, byte for byte as the installer wrote it.
    pub fn read_bundle(&self) -> io::Result<Vec<u8>> {
        self.read_file(BUNDLE, MAX_BUNDLE_LENGTH)
    }

    /// The locale the device was installed with, such as fi_FI.UTF-8,
    /// if its GRUB environment specifies one.
    pub fn read_locale(&self) -> io::Result<Option<String>> {
        let environment = self.read_optional_file(
            GRUB_ENVIRONMENT,
            MAX_GRUB_ENVIRONMENT_LENGTH,
        )?;
        Ok(environment.and_then(|bytes| {
            find_grub_variable(&String::from_utf8_lossy(&bytes), LOCALE_NAME)
        }))
    }

    /// The address of the recovery service the installer wrote, such as
    /// https://example.org, if there is one.
    pub fn read_service_address(&self) -> io::Result<Option<String>> {
        let address = self
            .read_optional_file(SERVICE_ADDRESS, MAX_SERVICE_ADDRESS_LENGTH)?;
        Ok(address
            .map(|bytes| String::from_utf8_lossy(&bytes).trim().to_string())
            .filter(|address| !address.is_empty()))
    }

    fn read_optional_file(
        &self,
        name: &str,
        max_length: u64,
    ) -> io::Result<Option<Vec<u8>>> {
        match self.read_file(name, max_length) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn read_file(&self, name: &str, max_length: u64) -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        // Reading one byte past the limit shows whether the file is longer
        // than the limit or exactly as long.
        File::open(self.mountpoint.join(name))?
            .take(max_length + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > max_length {
            return Err(io::Error::other(format!("{name} is too long")));
        }
        Ok(bytes)
    }
}

/// The EFI partitions that contain a recovery bundle, in the order of
/// their names.
pub fn find_device_partitions() -> io::Result<Vec<DevicePartition>> {
    let devices = find_efi_partitions()?;
    debug!("EFI partitions on the disks: {devices:?}");

    let mut partitions = Vec::new();
    for device in devices {
        match read_device_partition(&device) {
            Ok(Some(partition)) => partitions.push(partition),
            Ok(None) => debug!("no bundle on {}", device.display()),
            Err(error) => {
                warn!("failed to look into {}: {error}", device.display())
            }
        }
    }
    Ok(partitions)
}

/// The partition with the serial number its bundle claims, if it contains
/// a bundle.
fn read_device_partition(device: &Path) -> io::Result<Option<DevicePartition>> {
    let mountpoint = Path::new(PROBE_MOUNTPOINT);
    mount(device, mountpoint, READ_ONLY_OPTIONS)?;
    let partition = EfiPartition {
        mountpoint: mountpoint.to_path_buf(),
        device: device.to_path_buf(),
    };
    // Unmounted before the read result is checked, so a failed read does
    // not leave the probe mountpoint taken for the next partition.
    let bundle = partition.read_optional_file(BUNDLE, MAX_BUNDLE_LENGTH);
    unmount(mountpoint)?;

    let Some(bundle) = bundle? else {
        return Ok(None);
    };
    let label: BundleLabel = serde_json::from_slice(&bundle)
        .map_err(|error| io::Error::other(format!("bundle: {error}")))?;
    Ok(Some(DevicePartition {
        device: device.to_path_buf(),
        serial_number: label.serial_number,
        disk: describe_disk(&disk_name_of(device)?),
    }))
}

/// The value of a name in a GRUB environment, such as lang=fi_FI.UTF-8.
fn find_grub_variable(environment: &str, name: &str) -> Option<String> {
    environment
        .lines()
        // The block starts with a comment, and GRUB fills the rest of it
        // with #.
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once('='))
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value.to_string())
}

/// The device mounted at a mountpoint, if one is.
fn find_mounted_device(mountpoint: &Path) -> io::Result<Option<PathBuf>> {
    let mounts = fs::read_to_string(MOUNTS)?;
    Ok(mounts.lines().find_map(|line| {
        let mut fields = line.split(' ');
        let device = fields.next()?;
        let mounted = fields.next()?;
        (Path::new(mounted) == mountpoint).then(|| PathBuf::from(device))
    }))
}

/// Overwrites a file with zeros of its length and writes them to the disk.
/// FAT writes them over the same clusters.
fn overwrite_with_zeros(path: &Path) -> io::Result<()> {
    let length = fs::metadata(path)?.len();
    let mut file = fs::OpenOptions::new().write(true).open(path)?;
    file.write_all(&vec![0; length as usize])?;
    file.sync_all()
}

/// Writes the directory of a file to the disk, so a rename or a removal
/// in it survives a power cut.
fn sync_directory(path: &Path) -> io::Result<()> {
    match path.parent() {
        Some(directory) => File::open(directory)?.sync_all(),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grub_environment_gives_the_value_of_a_name() {
        let environment =
            "# GRUB Environment Block\nlang=fi_FI.UTF-8\n#########";
        let value = find_grub_variable(environment, LOCALE_NAME);
        assert_eq!(value.as_deref(), Some("fi_FI.UTF-8"));
        assert_eq!(find_grub_variable(environment, "other"), None);
    }
}

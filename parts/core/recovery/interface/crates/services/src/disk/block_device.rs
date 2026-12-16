//! The block devices of the system, as udev found them, and the FAT file
//! systems on them.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use log::debug;
use udev::{Device, Enumerator};

/// Each block device by name, a partition as a directory of its disk.
const BLOCK_DEVICES: &str = "/sys/class/block";
const DEVICE_DIRECTORY: &str = "/dev";
/// The unit of the size in sysfs, whatever the sector size of the disk.
const SECTOR_LENGTH: u64 = 512;
const BYTES_IN_GIGABYTE: u64 = 1000 * 1000 * 1000;
const PARTITION_TYPE_PROPERTY: &str = "ID_PART_ENTRY_TYPE";
/// The partition type of an EFI partition, in the lower case udev gives.
const EFI_PARTITION_TYPE: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";
pub const WRITABLE_OPTIONS: &str = "rw,nodev,nosuid,noexec";

/// A property of a block device as udev found it, such as ID_BUS=usb.
pub struct UdevProperty<'a> {
    pub name: &'a str,
    pub value: &'a str,
}

/// The block devices that have all the properties, in the order of their
/// device nodes, such as /dev/sda1.
pub fn find_block_devices(
    properties: &[UdevProperty],
) -> io::Result<Vec<Device>> {
    let mut enumerator = Enumerator::new()?;
    enumerator.match_subsystem("block")?;
    // udev joins several property matches with or, so each property is
    // checked here.
    let mut devices: Vec<Device> = enumerator
        .scan_devices()?
        .filter(|device| device.devnode().is_some())
        .filter(|device| {
            properties.iter().all(|property| has_property(device, property))
        })
        .collect();
    devices.sort_by(|first, second| first.devnode().cmp(&second.devnode()));

    let nodes: Vec<&Path> =
        devices.iter().filter_map(Device::devnode).collect();
    debug!("block devices with the properties: {nodes:?}");
    Ok(devices)
}

fn has_property(device: &Device, property: &UdevProperty) -> bool {
    device
        .property_value(property.name)
        .is_some_and(|value| value.eq_ignore_ascii_case(property.value))
}

/// The EFI partitions of the disks, in the order of their device nodes.
pub fn find_efi_partitions() -> io::Result<Vec<PathBuf>> {
    let devices = find_block_devices(&[UdevProperty {
        name: PARTITION_TYPE_PROPERTY,
        value: EFI_PARTITION_TYPE,
    }])?;
    Ok(devices
        .iter()
        .filter_map(|device| device.devnode().map(Path::to_path_buf))
        .collect())
}

pub fn is_efi_partition(device: &Device) -> bool {
    has_property(
        device,
        &UdevProperty {
            name: PARTITION_TYPE_PROPERTY,
            value: EFI_PARTITION_TYPE,
        },
    )
}

/// The disk of a partition, such as /dev/nvme0n1 for /dev/nvme0n1p1.
pub fn disk_of(partition: &Path) -> io::Result<PathBuf> {
    Ok(Path::new(DEVICE_DIRECTORY).join(disk_name_of(partition)?))
}

/// The name of the disk of a partition, such as nvme0n1 for
/// /dev/nvme0n1p1.
pub fn disk_name_of(partition: &Path) -> io::Result<String> {
    let name = partition
        .file_name()
        .ok_or_else(|| io::Error::other("partition without a name"))?;
    // The sysfs link of a partition leads into the directory of its disk,
    // such as .../nvme0n1/nvme0n1p1.
    let device = fs::canonicalize(Path::new(BLOCK_DEVICES).join(name))?;
    device
        .parent()
        .and_then(Path::file_name)
        .map(|disk| disk.to_string_lossy().into_owned())
        .ok_or_else(|| io::Error::other("partition without a disk"))
}

/// A description of a disk a person recognises, such as "SAMSUNG
/// MZVL2512, 512 GB, nvme0n1".
pub fn describe_disk(name: &str) -> String {
    let directory = Path::new(BLOCK_DEVICES).join(name);
    let model = fs::read_to_string(directory.join("device/model"))
        .map(|model| model.trim().to_string())
        .unwrap_or_default();
    let gigabytes = fs::read_to_string(directory.join("size"))
        .ok()
        .and_then(|sectors| sectors.trim().parse::<u64>().ok())
        .map(|sectors| sectors * SECTOR_LENGTH / BYTES_IN_GIGABYTE)
        .unwrap_or_default();

    let mut parts = Vec::new();
    if !model.is_empty() {
        parts.push(model);
    }
    if gigabytes > 0 {
        parts.push(format!("{gigabytes} GB"));
    }
    parts.push(name.to_string());
    parts.join(", ")
}

pub fn mount(
    device: &Path,
    mountpoint: &Path,
    options: &str,
) -> io::Result<()> {
    debug!("mounting {} at {}", device.display(), mountpoint.display());
    fs::create_dir_all(mountpoint)?;
    let status = Command::new("mount")
        .args(["--types", "vfat", "--options", options])
        .arg(device)
        .arg(mountpoint)
        .status()?;
    if !status.success() {
        return Err(io::Error::other(format!(
            "failed to mount {}",
            device.display()
        )));
    }
    Ok(())
}

pub fn unmount(mountpoint: &Path) -> io::Result<()> {
    debug!("unmounting {}", mountpoint.display());
    let status = Command::new("umount").arg(mountpoint).status()?;
    if !status.success() {
        return Err(io::Error::other(format!(
            "failed to unmount {}",
            mountpoint.display()
        )));
    }
    Ok(())
}

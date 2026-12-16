//! The disk of the device as the recovery sees it: the files the installer
//! leaves on the EFI partition and the boot vault, and the USB stick the
//! log is saved to.

mod block_device;
mod efi;
mod log_export;
mod vault_repair;

pub use efi::{DevicePartition, EfiPartition, find_device_partitions};
pub use log_export::{LogExportFailure, save_log};
pub use vault_repair::{
    FirmwareReadiness, FirmwareState, RepairFailure, read_firmware_state,
    repair_forgotten_pin, request_tpm_clear, reset_disk_encryption,
};

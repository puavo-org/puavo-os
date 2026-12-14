use std::{
    fs, mem,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};

use log::{debug, error, info, warn};
use udev::Device;

use crate::{
    configurators::{Configurator, configurators, with_postconfigure},
    devices::{
        block_device::{BlockDevice, GenericBlockDevice, holders},
        boot_vault::{
            BootVault, BootVaultUnlockMethod, VAULT_LUKS_DEVICE_NAME,
            VAULT_MOUNTPOINT, VAULT_PATH,
        },
        efi_boot_device::EFIBootDevice,
    },
    display::{UserDisplay, choose_display},
    error::PuavoError,
    luks::tokens::LuksTpmTokenManager,
    system::{
        diagnostics::{self, DiagnosticsKind},
        efi,
        locale::{self, Strings},
        mount::{MountGuard, unmount},
        reboot,
        udev::filesystem_type,
    },
    tpm,
};

/// LUKS device name for the root device
pub const ROOT_DEVICE_NAME: &str = "root";

/// Longest wait for diagnostics saves still running. A save takes a few
/// seconds, so this only caps a hung tool.
const DIAGNOSTICS_TIMEOUT: Duration = Duration::from_secs(30);

/// Longest wait for a RAID array on the boot disk that waits for a missing
/// member. The initrd starts such an array degraded only after two thirds
/// of its own wait for the root, so this waits as long as the initrd does.
const RAID_ASSEMBLY_TIMEOUT: Duration = Duration::from_secs(180);

/// Filesystem label of the extended boot partition, which contains the vault
/// where the EFI partition can not, as on RAID.
const EXTENDED_BOOT_LABEL: &str = "extended-boot";

/// Where the extended boot partition is mounted, and the vault image in it.
const EXTENDED_BOOT_MOUNTPOINT: &str = "/run/puavo/boot";
const EXTENDED_BOOT_VAULT_PATH: &str = "puavo/vault.img";

/// Configuration options for the boot trust manager.
#[derive(Debug, Clone, Default)]
pub struct BootTrustManagerConfiguration {
    /// Use console UI instead of Plymouth
    pub force_console: bool,
}

/// Coordinates detection of configurators and execution of configurators.
///
/// Responsibilities:
/// - Detect an active configurator.
/// - Safely mount and unmount the EFI partition and boot vault image.
/// - Invoke configurators to manage LUKS TPM tokens.
///
/// Behavior is controlled via `BootTrustManagerConfiguration`.
pub struct BootTrustManager {
    configuration: BootTrustManagerConfiguration,
}

impl BootTrustManager {
    /// Create a new `BootTrustManager` with the specified configuration.
    pub fn new(configuration: BootTrustManagerConfiguration) -> Self {
        Self { configuration }
    }

    /// Finds active configurators, shows progress on the
    /// selected display (console or Plymouth), executes any activated
    /// configurators sequentially.
    ///
    /// If no configurators are active, this returns immediately.
    pub fn manage(&self) -> Result<(), PuavoError> {
        // Process all activated configurators sequentially.
        // If no configurator is available, exit immediately.
        let configurators = match configurators() {
            Ok(configurators) => configurators,
            Err(error) => {
                error!("Failed to load configurators: {}", error);
                return Err(error);
            }
        };

        if configurators.is_empty() {
            info!("No configurators found, exiting...");
            return Ok(());
        }

        let display = choose_display(self.configuration.force_console);

        with_postconfigure(configurators, |configurators| {
            Self::configure(&*display, configurators)
        })
        .inspect_err(|error| {
            if matches!(error,
                        PuavoError::NoEFIBootDisk(_)
                          | PuavoError::NoBootVault
                          | PuavoError::NoEFIPartition
                          | PuavoError::NoPrimaryLuksPartition) {
                // these conditions are normal and we need not tell user
                warn!("Configuration failed: {} (this error condition is normal on some installation types)", error);

                return;
            }
            error!("Configuration failed: {}", error);
            let prefix = locale::strings().configuration_failed_prefix;
            let _ = display.show_message(&format!("{}: {}", prefix, error));
        })
    }

    /// Run configurators with the specified resources, if Secure Boot is enabled.
    ///
    /// Parameters:
    /// - `display`: display instance to show progress and messages.
    /// - `efi_partition_mount_path`: mount point of the EFI system partition.
    /// - `boot_vault`: mounted boot vault instance.
    /// - `primary_partition_manager`: LUKS TPM token manager for the primary partition.
    /// - `configurators`: configurator instances to run.
    ///
    /// Errors:
    /// Returns `PuavoError` if configurator execution fails.
    fn check_secure_boot_and_run_configurators(
        display: &dyn UserDisplay,
        boot_vault: BootVault,
        primary_partition_manager: LuksTpmTokenManager,
        configurators: &mut [Box<dyn Configurator>],
    ) -> Result<(), PuavoError> {
        if !efi::is_secure_boot_enabled()
            && !matches!(
                boot_vault.unlock_method(),
                Some(BootVaultUnlockMethod::RecoveryKey)
            )
        {
            info!("Secure Boot is disabled, skipping configuration...");

            return Ok(());
        }

        Self::run_configurators_inner(
            display,
            boot_vault,
            primary_partition_manager,
            configurators,
        )
    }

    /// Run configurators with the specified resources.
    ///
    /// Parameters:
    /// - `display`: display instance to show progress and messages.
    /// - `efi_partition_mount_path`: mount point of the EFI system partition.
    /// - `boot_vault`: mounted boot vault instance.
    /// - `primary_partition_manager`: LUKS TPM token manager for the primary partition.
    /// - `configurators`: configurator instances to run.
    ///
    /// Errors:
    /// Returns `PuavoError` if configurator execution fails.
    pub fn run_configurators(
        display: &dyn UserDisplay,
        boot_vault: BootVault,
        primary_partition_manager: LuksTpmTokenManager,
        configurators: Vec<Box<dyn Configurator>>,
    ) -> Result<(), PuavoError> {
        with_postconfigure(configurators, |configurators| {
            Self::run_configurators_inner(
                display,
                boot_vault,
                primary_partition_manager,
                configurators,
            )
        })
    }

    fn run_configurators_inner(
        display: &dyn UserDisplay,
        mut boot_vault: BootVault,
        mut primary_partition_manager: LuksTpmTokenManager,
        configurators: &mut [Box<dyn Configurator>],
    ) -> Result<(), PuavoError> {
        info!("Starting configuration...");
        for configurator in configurators {
            debug!("Processing configurator '{}'", configurator.name());

            if !configurator
                .activate(&mut boot_vault, &mut primary_partition_manager)?
            {
                debug!("Configurator did not activate");
                continue;
            }

            info!("Configurator activated");
            diagnostics::request(DiagnosticsKind::Update);
            configurator.configure(
                &mut boot_vault,
                &mut primary_partition_manager,
                display,
            )?;
            info!("Configuration completed");
            let _ = display.clear();
        }

        // Clear TPM dictionary attack lockout if we have the auth file.
        // This resets the lockout counter after configuration completes,
        // which is helpful if the device was unlocked with a recovery key
        // due to TPM lockout from failed PIN attempts.
        let lockout_auth_path = boot_vault.resources().tpm_lockout_auth_path();
        if let Err(error) = tpm::clear_dictionary_lockout(&lockout_auth_path) {
            warn!("Failed to clear TPM dictionary lockout: {}", error);
        }

        // Configurators may request a reboot upon exit
        // (e.g. Secure Boot update).
        if reboot::is_requested() {
            let _ = display.show_message(locale::strings().rebooting);
        }

        Ok(())

        // Boot vault is automatically unmounted once dropped
    }

    /// Find the current EFI boot device, mount its EFI partition, unlock the
    /// boot vault, and run any activated configurators.
    ///
    /// Behavior:
    /// 1. Find the current EFI boot device and enumerate its partitions.
    /// 2. Identify the booted EFI and primary LUKS partitions.
    /// 3. Mount the EFI partition to a temporary directory.
    /// 4. Locate and remove configurator trigger files.
    /// 5. Unlock the boot vault and run all activated configurators sequentially (see `unlock_boot_vault_and_configure`).
    /// 6. Close the boot vault and unmount the EFI partition.
    ///
    /// Returns:
    /// - `Ok(())` on success.
    /// - `Err(error)` if a failure occurred during mounting, unlocking, or configuration.
    ///
    /// Safety:
    /// The temporary directory's recursive delete is disabled to avoid risking
    /// accidental deletion of the EFI partition. Unmounting is handled by
    /// `MountGuard` on drop.
    fn configure(
        display: &dyn UserDisplay,
        configurators: &mut [Box<dyn Configurator>],
    ) -> Result<(), PuavoError> {
        let (efi_mount, _extended_boot_mount, primary_device_path, vault_path) =
            Self::setup(None)?;
        Self::install_locale(&efi_mount.mountpoint);
        diagnostics::enable(&efi_mount.mountpoint);

        let result = Self::configure_with_paths_inner(
            display,
            configurators,
            &vault_path,
            primary_device_path,
        );

        // Diagnostics saves write to the EFI partition, which is unmounted
        // next, and the machine may reboot right after.
        diagnostics::finish(DIAGNOSTICS_TIMEOUT);
        result

        // EFI partition is automatically unmounted here
    }

    fn install_locale(efi_mountpoint: &Path) {
        let locale_value =
            locale::read_locale_from_grub_environment(efi_mountpoint);
        locale::set_strings(Strings::for_locale(locale_value));
    }

    /// Configure the boot trust manager using explicitly specified paths.
    ///
    /// Parameters:
    /// - `display`: Display instance to show progress and messages.
    /// - `configurators`: Configurator instances to run.
    /// - `boot_vault_image_path`: Path to the boot vault LUKS image file.
    /// - `primary_device_path`: Path to the primary LUKS partition device.
    ///
    /// Returns:
    /// - `Ok(())` on success.
    /// - `Err(error)` if configuration fails.
    pub fn configure_with_paths(
        display: &dyn UserDisplay,
        configurators: Vec<Box<dyn Configurator>>,
        boot_vault_image_path: &PathBuf,
        primary_device_path: String,
    ) -> Result<(), PuavoError> {
        with_postconfigure(configurators, |configurators| {
            Self::configure_with_paths_inner(
                display,
                configurators,
                boot_vault_image_path,
                primary_device_path,
            )
        })
    }

    fn configure_with_paths_inner(
        display: &dyn UserDisplay,
        configurators: &mut [Box<dyn Configurator>],
        boot_vault_image_path: &PathBuf,
        primary_device_path: String,
    ) -> Result<(), PuavoError> {
        info!("Boot vault image path: {:?}", boot_vault_image_path);

        let mut boot_vault = BootVault::default();
        info!("Mounting boot vault");
        boot_vault.mount(boot_vault_image_path, display)?;
        info!("Boot vault mounted");

        // Check unlock restrictions before unlocking the primary partition.
        boot_vault.resources().check_unlock_restrictions()?;

        let mut primary_partition_manager =
            LuksTpmTokenManager::from_device_path(primary_device_path)?;

        boot_vault.activate(
            primary_partition_manager.device_mut(),
            ROOT_DEVICE_NAME,
        )?;

        // Use the resources for configuration
        Self::check_secure_boot_and_run_configurators(
            display,
            boot_vault,
            primary_partition_manager,
            configurators,
        )
    }

    /// Shared setup logic for both manage and open operations.
    ///
    /// This method handles:
    /// 1. Loading kernel modules and settling udev
    /// 2. Finding the EFI boot device and partitions
    /// 3. Mounting the EFI partition
    ///
    /// Parameters:
    /// - `device`: Optional device node path containing the EFI partition with boot vault and primary encrypted partition
    ///
    /// Returns:
    /// A tuple containing:
    /// - `MountGuard`: Guard for the mounted EFI partition that will unmount on drop.
    /// - `Option<MountGuard>`: Guard for the extended boot partition, mounted
    ///   when it contains the vault.
    /// - `String`: Path to the primary LUKS partition device.
    /// - `PathBuf`: Path to the boot vault image.
    ///
    /// Errors:
    /// Returns `PuavoError` if any setup step fails.
    fn setup(
        device: Option<String>,
    ) -> Result<(MountGuard, Option<MountGuard>, String, PathBuf), PuavoError>
    {
        // Ensure the loop kernel module is loaded
        let _ = Command::new("modprobe").arg("loop").status();
        // TODO(udev-settle): We currently wait for udev events to settle to
        // guarantee access to storage block devices. This adds latency to boot.
        // Ideally we should avoid global settles and instead wait only
        // for the boot disk devices. This is related to the helper script
        // puavo-current-efi-boot-disk which also waits for udev.
        let _ =
            Command::new("udevadm").arg("settle").arg("--timeout=30").status();

        let boot_device = device
            .map(EFIBootDevice::from_device_node_path)
            .unwrap_or_else(EFIBootDevice::current)?;

        debug!("Located EFI boot device");

        let partitions = boot_device.child_block_devices()?;
        debug!("Found {} child block devices", partitions.len());

        let efi_partition = partitions
            .iter()
            .find(|device| filesystem_type(device) == Some("vfat"))
            .ok_or(PuavoError::NoEFIPartition)?;
        info!("EFI partition found at {:?}", efi_partition.devpath());

        let primary_partition_device =
            Self::find_on_boot_disk(&boot_device, &partitions, &|device| {
                filesystem_type(device) == Some("crypto_LUKS")
            })?
            .ok_or(PuavoError::NoPrimaryLuksPartition)?;
        let primary_partition_device_path = primary_partition_device
            .devnode()
            .ok_or_else(|| {
                PuavoError::NotFound("Primary LUKS device node".into())
            })?
            .to_string_lossy()
            .to_string();
        info!(
            "Primary LUKS partition detected at {:?}",
            primary_partition_device_path
        );

        let efi_partition_mount_path = PathBuf::from("/boot/efi");
        fs::create_dir_all(efi_partition_mount_path.as_path())?;

        let efi_partition_device =
            GenericBlockDevice::new(efi_partition.clone());
        info!(
            "Mounting EFI partition {:?} to {:?}",
            efi_partition.devpath(),
            efi_partition_mount_path
        );
        efi_partition_device
            .mount(efi_partition_mount_path.to_str().unwrap(), "vfat")?;

        // Create mount guard that will unmount the EFI partition automatically at the end of scope
        let efi_mount_guard = MountGuard::new(efi_partition_mount_path.clone());

        // On RAID the vault is in the extended boot partition, since the EFI
        // partitions are not mirrored.
        let mut vault_path = efi_partition_mount_path.join(VAULT_PATH);
        let mut extended_boot_mount_guard = None;
        let extended_boot_partition = if vault_path.exists() {
            None
        } else {
            boot_device.find_stacked_device(&|device| {
                device
                    .property_value("ID_FS_LABEL")
                    .and_then(|label| label.to_str())
                    .is_some_and(|label| label == EXTENDED_BOOT_LABEL)
            })?
        };

        if let Some(extended_boot_partition) = extended_boot_partition {
            vault_path = Path::new(EXTENDED_BOOT_MOUNTPOINT)
                .join(EXTENDED_BOOT_VAULT_PATH);

            // The running system mounts the partition there for exam systems.
            // Then the vault is used where it is, and the mount stays.
            if !vault_path.exists() {
                fs::create_dir_all(EXTENDED_BOOT_MOUNTPOINT)?;
                GenericBlockDevice::new(extended_boot_partition)
                    .mount(EXTENDED_BOOT_MOUNTPOINT, "ext4")?;
                extended_boot_mount_guard =
                    Some(MountGuard::new(EXTENDED_BOOT_MOUNTPOINT));
            }
        }

        Ok((
            efi_mount_guard,
            extended_boot_mount_guard,
            primary_partition_device_path,
            vault_path,
        ))
    }

    /// Find the first device on the boot disk, or built on it, that matches.
    /// While a RAID array on the boot disk waits for a missing member, look
    /// again each second for a bounded time.
    fn find_on_boot_disk(
        boot_device: &EFIBootDevice,
        partitions: &[Device],
        matches: &dyn Fn(&Device) -> bool,
    ) -> Result<Option<Device>, PuavoError> {
        let deadline = Instant::now() + RAID_ASSEMBLY_TIMEOUT;
        let mut was_waiting = false;

        loop {
            let found = boot_device.find_stacked_device(matches)?;
            let is_waiting = partitions.iter().any(is_waiting_raid_member);

            // An array that just started may still be probed by udev, so
            // look once more after it starts.
            if found.is_some()
                || !(is_waiting || was_waiting)
                || Instant::now() >= deadline
            {
                return Ok(found);
            }

            was_waiting = is_waiting;
            thread::sleep(Duration::from_secs(1));
        }
    }

    /// Attempts to open the boot vault and leave it available for external access
    ///
    /// Parameters:
    /// - `device`: Optional device node path containing the EFI partition with boot vault and primary encrypted partition
    ///
    /// Returns:
    /// The mount path of the opened boot vault on success.
    pub fn try_open(
        &self,
        device: Option<String>,
    ) -> Result<String, PuavoError> {
        if BootVault::is_mounted(VAULT_MOUNTPOINT).unwrap_or(false) {
            return Err(PuavoError::BootVaultOpen);
        }

        let (efi_mount, extended_boot_mount, _, boot_vault_image_path) =
            Self::setup(device)?;
        Self::install_locale(&efi_mount.mountpoint);

        info!("Boot vault image path: {:?}", boot_vault_image_path);

        let mut boot_vault = BootVault::default();
        info!("Mounting boot vault");

        let display = choose_display(self.configuration.force_console);
        boot_vault.mount(&boot_vault_image_path, &*display)?;

        info!("Boot vault mounted at {}", VAULT_MOUNTPOINT);

        // Prevent automatic cleanup by forgetting the resources
        mem::forget(efi_mount);
        mem::forget(extended_boot_mount);
        mem::forget(boot_vault);

        Ok(VAULT_MOUNTPOINT.into())
    }

    /// Open the boot vault and print its mount path
    pub fn open(&self, device: Option<String>) -> Result<(), PuavoError> {
        self.try_open(device)
            .map(|mount_path| {
                println!("{}", mount_path);
            })
            .inspect_err(|error| {
                error!("Failed to open boot vault: {}", error);
                println!("Failed to open boot vault: {}", error);
            })
    }

    /// Attempts to close and clean up the boot vault that was previously opened
    pub fn try_close(
        &self,
        vault_mount_path: String,
    ) -> Result<(), PuavoError> {
        info!("Closing boot vault at mount path: {}", vault_mount_path);

        if !BootVault::is_mounted(&vault_mount_path).unwrap_or(false) {
            return Err(PuavoError::BootVaultNotMounted(vault_mount_path));
        }

        // Unmount the boot vault
        unmount(&PathBuf::from(&vault_mount_path))?;

        // Unmount the LUKS device
        LuksTpmTokenManager::from_name(VAULT_LUKS_DEVICE_NAME)?
            .unmount(VAULT_LUKS_DEVICE_NAME)?;

        // Automatically detach all unused loop devices. The extended boot
        // partition stays mounted, the running system uses it.
        let _ = Command::new("losetup").arg("--detach-all").status();

        // Unmount the EFI partition
        let efi_mount_path = PathBuf::from("/boot/efi");
        unmount(&efi_mount_path)?;

        info!("Boot vault closed successfully");
        Ok(())
    }

    /// Close the boot vault and display errors if any occur
    pub fn close(&self, vault_mount_path: String) -> Result<(), PuavoError> {
        self.try_close(vault_mount_path).inspect_err(|error| {
            error!("Failed to close boot vault: {}", error);
            println!("Failed to close boot vault: {}", error);
        })
    }
}

/// Return whether a partition is a RAID member whose array waits for another
/// member. Such an array has no size until it starts.
fn is_waiting_raid_member(partition: &Device) -> bool {
    filesystem_type(partition) == Some("linux_raid_member")
        && holders(partition).iter().any(|array| {
            array.attribute_value("size").is_some_and(|size| size == "0")
        })
}

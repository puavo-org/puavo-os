use std::{
    fs,
    io::{self, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use serde::Serialize;

use crate::{
    configurators::{Activation, Configurator},
    devices::boot_vault::{BootVault, BootVaultResources},
    display::UserDisplay,
    error::PuavoError,
    luks::{ciphers, tokens::LuksTpmTokenManager},
};

const INFO_PATH: &str = "/run/puavo/disk-encryption.json";

const RECOVERY_BUNDLE_PATH: &str = "/boot/efi/EFI/puavo/recovery.json";

#[derive(Serialize)]
struct DiskEncryptionInfo {
    encrypted: bool,
    tpm_pin_required: bool,
    disk_passphrase_set: bool,
    recovery_bundle_exists: bool,
    secure_boot_db_version: Option<u64>,
    secure_boot_dbx_version: Option<u64>,
}

impl DiskEncryptionInfo {
    fn collect(
        resources: &BootVaultResources,
        vault_device: &mut LuksTpmTokenManager,
        primary_partition: &mut LuksTpmTokenManager,
        recovery_bundle_path: &Path,
    ) -> Result<Self, PuavoError> {
        // The enrollment configurator may have changed
        // the LUKS metadata outside our libcryptsetup context, so reload it.
        vault_device.reload()?;
        let tokens = vault_device.list_tokens()?;

        let tpm_pin_required =
            !tokens.is_empty() && tokens.values().all(|token| token.use_pin);

        // The primary partition has one mandatory keyslot for the key
        // stored in the boot vault.  An additional keyslot indicates
        // a separately configured disk passphrase.
        let disk_passphrase_set =
            ciphers::find_used_keyslots(primary_partition.device_mut())?.len()
                > 1;

        let recovery_bundle_exists = recovery_bundle_path.try_exists()?;

        let secure_boot_db_version = database_version(resources, "db");
        let secure_boot_dbx_version = database_version(resources, "dbx");

        Ok(Self {
            encrypted: true,
            tpm_pin_required,
            disk_passphrase_set,
            recovery_bundle_exists,
            secure_boot_db_version,
            secure_boot_dbx_version,
        })
    }

    fn unencrypted() -> Self {
        Self {
            encrypted: false,
            tpm_pin_required: false,
            disk_passphrase_set: false,
            recovery_bundle_exists: false,
            secure_boot_db_version: None,
            secure_boot_dbx_version: None,
        }
    }

    fn write(&self, path: &Path) -> Result<(), PuavoError> {
        let report_error =
            |operation, source| PuavoError::DiskEncryptionReportError {
                operation,
                path: path.to_path_buf(),
                source,
            };

        let directory = path.parent().ok_or_else(|| {
            report_error(
                "determine parent directory",
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Path has no parent directory",
                ),
            )
        })?;

        fs::create_dir_all(directory)
            .map_err(|error| report_error("create directory", error))?;

        let mut file = tempfile::NamedTempFile::new_in(directory)
            .map_err(|error| report_error("create temporary file", error))?;

        serde_json::to_writer_pretty(&mut file, self).map_err(|error| {
            report_error("serialize JSON", io::Error::other(error))
        })?;

        writeln!(file).map_err(|error| report_error("write newline", error))?;

        file.as_file()
            .set_permissions(fs::Permissions::from_mode(0o600))
            .map_err(|error| report_error("set file permissions", error))?;

        file.persist(path).map_err(|error| {
            report_error("persist temporary file", error.error)
        })?;

        Ok(())
    }
}

fn database_version(resources: &BootVaultResources, name: &str) -> Option<u64> {
    match resources.enrolled_database(name) {
        Ok(database) => database.map(|database| database.built()),
        Err(error) => {
            log::warn!("Failed to read {name} version: {error}");
            None
        }
    }
}

/// Collect encryption information and write it to the specified report path.
/// Both LUKS managers must refer to the current installation.
pub fn report_to(
    resources: &BootVaultResources,
    vault_device: &mut LuksTpmTokenManager,
    primary_partition: &mut LuksTpmTokenManager,
    recovery_bundle_path: &Path,
    report_path: &Path,
) -> Result<(), PuavoError> {
    DiskEncryptionInfo::collect(
        resources,
        vault_device,
        primary_partition,
        recovery_bundle_path,
    )?
    .write(report_path)
}

/// Write an explicitly unencrypted installation report to the given path.
pub fn report_unencrypted_to(report_path: &Path) -> Result<(), PuavoError> {
    DiskEncryptionInfo::unencrypted().write(report_path)
}

pub struct DiskEncryptionInfoConfigurator {
    recovery_bundle_path: PathBuf,
    report_path: PathBuf,
    collected_info: Option<Result<DiskEncryptionInfo, PuavoError>>,
}

impl DiskEncryptionInfoConfigurator {
    pub fn new() -> Vec<Self> {
        vec![Self::with_paths(
            Path::new(RECOVERY_BUNDLE_PATH),
            Path::new(INFO_PATH),
        )]
    }

    /// Allow reporting to use alternate paths, including in integration tests.
    pub fn with_paths(recovery_bundle_path: &Path, report_path: &Path) -> Self {
        Self {
            recovery_bundle_path: recovery_bundle_path.to_path_buf(),
            report_path: report_path.to_path_buf(),
            collected_info: None,
        }
    }
}

impl Configurator for DiskEncryptionInfoConfigurator {
    fn activate(
        &self,
        _boot_vault: &mut BootVault,
        _primary_partition: &mut LuksTpmTokenManager,
    ) -> Result<Activation, PuavoError> {
        Ok(Activation::Passive)
    }

    fn configure(
        &mut self,
        boot_vault: &mut BootVault,
        primary_partition: &mut LuksTpmTokenManager,
        _display: &dyn UserDisplay,
    ) -> Result<(), PuavoError> {
        let resources = boot_vault.resources().clone();

        self.collected_info = Some(DiskEncryptionInfo::collect(
            &resources,
            boot_vault.device_mut(),
            primary_partition,
            &self.recovery_bundle_path,
        ));

        // return Ok also in case of errors above
        Ok(())
    }

    fn name(&self) -> &'static str {
        "Disk encryption info"
    }

    fn postconfigure(
        &mut self,
        result: &Result<(), PuavoError>,
    ) -> Result<(), PuavoError> {
        let collected_info = self.collected_info.take();

        match result {
            Ok(()) => {
                if let Some(info) = collected_info {
                    info?.write(&self.report_path)?;
                }
            }

            Err(
                PuavoError::NoEFIBootDisk(_)
                | PuavoError::NoBootVault
                | PuavoError::NoEFIPartition
                | PuavoError::NoPrimaryLuksPartition,
            ) => {
                report_unencrypted_to(&self.report_path)?;
            }

            Err(_) => {}
        }

        Ok(())
    }
}

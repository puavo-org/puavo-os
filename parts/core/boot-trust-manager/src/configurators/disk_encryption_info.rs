use std::{
    fs,
    io::{self, Write},
    os::unix::fs::PermissionsExt,
    path::Path,
};

use serde::Serialize;

use crate::{
    devices::boot_vault::BootVault,
    error::PuavoError,
    luks::{ciphers, tokens::LuksTpmTokenManager},
};

const INFO_PATH: &str = "/run/puavo/puavo-disk-encryption.json";

const RECOVERY_BUNDLE_PATH: &str = "/boot/efi/EFI/puavo/recovery.json";

#[derive(Serialize)]
struct DiskEncryptionInfo {
    encrypted: bool,
    tpm_pin_required: bool,
    disk_passphrase_set: bool,
    recovery_bundle_exists: bool,
}

impl DiskEncryptionInfo {
    fn collect(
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

        Ok(Self {
            encrypted: true,
            tpm_pin_required,
            disk_passphrase_set,
            recovery_bundle_exists,
        })
    }

    fn unencrypted() -> Self {
        Self {
            encrypted: false,
            tpm_pin_required: false,
            disk_passphrase_set: false,
            recovery_bundle_exists: false,
        }
    }

    fn write(&self, path: &Path) -> Result<(), PuavoError> {
        let directory = path.parent().unwrap();

        fs::create_dir_all(directory)?;
        let mut file = tempfile::NamedTempFile::new_in(directory)?;

        serde_json::to_writer_pretty(&mut file, self)
            .map_err(io::Error::other)?;

        writeln!(file)?;

        file.as_file().set_permissions(fs::Permissions::from_mode(0o600))?;

        file.persist(path).map_err(|error| error.error)?;

        Ok(())
    }
}

pub fn report(
    boot_vault: &mut BootVault,
    primary_partition: &mut LuksTpmTokenManager,
) -> Result<(), PuavoError> {
    report_to(
        boot_vault.device_mut(),
        primary_partition,
        Path::new(RECOVERY_BUNDLE_PATH),
        Path::new(INFO_PATH),
    )
}

/// Collect encryption information and write it to the specified report path.
/// Both LUKS managers must refer to the current installation.
pub fn report_to(
    vault_device: &mut LuksTpmTokenManager,
    primary_partition: &mut LuksTpmTokenManager,
    recovery_bundle_path: &Path,
    report_path: &Path,
) -> Result<(), PuavoError> {
    DiskEncryptionInfo::collect(
        vault_device,
        primary_partition,
        recovery_bundle_path,
    )?
    .write(report_path)
}

pub fn report_unencrypted() -> Result<(), PuavoError> {
    report_unencrypted_to(Path::new(INFO_PATH))
}

/// Write an explicitly unencrypted installation report to the given path.
pub fn report_unencrypted_to(report_path: &Path) -> Result<(), PuavoError> {
    DiskEncryptionInfo::unencrypted().write(report_path)
}

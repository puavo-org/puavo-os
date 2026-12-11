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
        boot_vault: &mut BootVault,
        primary_partition: &mut LuksTpmTokenManager,
    ) -> Result<Self, PuavoError> {
        // The enrollment configurator may have changed
        // the LUKS metadata outside our libcryptsetup context, so reload it.
        boot_vault.device_mut().reload()?;

        let tokens = boot_vault.device_mut().list_tokens()?;

        let tpm_pin_required =
            !tokens.is_empty() && tokens.values().all(|token| token.use_pin);

        // The primary partition has one mandatory keyslot for the key
        // stored in the boot vault.  An additional keyslot indicates
        // a separately configured disk passphrase.
        let disk_passphrase_set =
            ciphers::find_used_keyslots(primary_partition.device_mut())?.len()
                > 1;

        let recovery_bundle_exists =
            Path::new(RECOVERY_BUNDLE_PATH).try_exists()?;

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
    DiskEncryptionInfo::collect(boot_vault, primary_partition)?
        .write(Path::new(INFO_PATH))
}

pub fn report_unencrypted() -> Result<(), PuavoError> {
    DiskEncryptionInfo::unencrypted().write(Path::new(INFO_PATH))
}

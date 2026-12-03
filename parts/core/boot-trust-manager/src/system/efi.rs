use efivar::efi::{Variable, VariableFlags, VariableVendor};
use log::{debug, error, warn};
use std::sync::RwLock;
use uuid::Uuid;

use crate::error::PuavoError;

/// Puavo vendor GUID for EFI variables and signature owners.
pub const PUAVO_VENDOR: Uuid =
    Uuid::from_u128(0x7cb44677_9bb9_4504_bb8f_923def5fa3b1);

/// Vendor GUID of the UEFI global variables.
const EFI_GLOBAL_VENDOR: Uuid =
    Uuid::from_u128(0x8be4df61_93ca_11d2_aa0d_00e098032b8c);

/// Vendor GUID of the Secure Boot signature databases.
const SECURITY_DATABASE_VENDOR: Uuid =
    Uuid::from_u128(0xd719b2cb_3d3a_4596_a3bc_dad00e67656f);

/// UEFI variable holding the platform key. It is empty in Setup Mode.
const PLATFORM_KEY_VARIABLE: &str = "PK";

/// EFI variable name for requesting a PIN change from the OS
const PIN_CHANGE_REQUEST_VARIABLE: &str = "PuavoPinChangeRequest";

/// EFI variable name for the keymap used by the boot prompts
const BOOT_KEYMAP_VARIABLE: &str = "PuavoBootKeymap";

/// EFI variable name for requesting Secure Boot database updates. It is
/// cleared once every shipped database is enrolled.
const SECURE_BOOT_UPDATE_VARIABLE: &str = "PuavoSecureBootUpdate";

/// EFI variable name for the recovery bundle.
const RECOVERY_BUNDLE_VARIABLE: &str = "PuavoRecoveryBundle";

/// Reads a UEFI variable of any vendor. An unset variable reads as empty.
pub fn read_variable(vendor: Uuid, name: &str) -> Result<Vec<u8>, PuavoError> {
    let variable =
        Variable::new_with_vendor(name, VariableVendor::Custom(vendor));

    let manager = efivar::system().map_err(|error| {
        PuavoError::NotFound(format!(
            "UEFI variables are not available: {error}"
        ))
    })?;

    match manager.read(&variable) {
        Ok((contents, _)) => Ok(contents),
        Err(efivar::Error::VarNotFound { .. }) => {
            debug!("UEFI variable '{}' is not set, so it is empty", name);
            Ok(Vec::new())
        }
        Err(error) => Err(PuavoError::NotFound(format!(
            "UEFI variable '{name}' could not be read: {error}"
        ))),
    }
}

pub trait EfiProvider: Send + Sync {
    /// Check if Secure Boot is enabled.
    fn is_secure_boot_enabled(&self) -> bool;

    /// Check if the firmware is in Setup Mode.
    fn is_in_setup_mode(&self) -> bool;

    /// Check if a PIN change has been requested via EFI variable.
    fn is_pin_change_requested(&self) -> bool;

    /// Whether this device is permitted to enroll a Secure Boot database.
    fn is_secure_boot_update_allowed(&self) -> bool;

    /// Clear the Secure Boot database update request.
    fn clear_secure_boot_update_request(&self);

    /// Clear the PIN change request EFI variable.
    fn clear_pin_change_request(&self);

    /// Read the recovery bundle from the EFI variable.
    /// Returns `None` if the variable does not exist.
    fn read_recovery_bundle(&self) -> Option<String>;

    /// Read the keymap used by the boot prompts of this device.
    /// Returns None if the variable does not exist.
    fn read_boot_keymap(&self) -> Option<String>;

    /// Read a Secure Boot signature database such as db or dbx. An unset
    /// database reads as empty.
    fn read_secure_boot_database(
        &self,
        name: &str,
    ) -> Result<Vec<u8>, PuavoError>;
}

/// Default EFI provider that interacts with real EFI variables.
pub struct SystemEfiProvider;

impl SystemEfiProvider {
    /// Create a Puavo-namespaced EFI variable.
    fn puavo_variable(name: &str) -> Variable {
        Variable::new_with_vendor(name, VariableVendor::Custom(PUAVO_VENDOR))
    }

    /// Read a boolean flag from a Puavo EFI variable.
    fn read_bool_variable(name: &str) -> bool {
        match read_variable(PUAVO_VENDOR, name) {
            Ok(bytes) => {
                let set =
                    !bytes.is_empty() && bytes.iter().any(|&byte| byte != 0);
                debug!("EFI variable '{}': {:?} -> {}", name, bytes, set);
                set
            }
            Err(error) => {
                debug!("Failed to read EFI variable '{}': {}", name, error);
                false
            }
        }
    }

    /// Read text from a Puavo EFI variable.
    fn read_string_variable(name: &str) -> Option<String> {
        let variable = Self::puavo_variable(name);

        efivar::system()
            .ok()
            .and_then(|manager| manager.read(&variable).ok())
            .and_then(|(value, _)| {
                String::from_utf8(value)
                    .inspect_err(|error| {
                        error!(
                            "EFI variable '{}' is not valid UTF-8: {:?}",
                            name, error
                        )
                    })
                    .ok()
            })
    }

    /// Clear a Puavo EFI variable by writing a zero byte.
    fn clear_variable(name: &str) {
        let variable = Self::puavo_variable(name);
        let flags = VariableFlags::NON_VOLATILE
            | VariableFlags::BOOTSERVICE_ACCESS
            | VariableFlags::RUNTIME_ACCESS;

        let Ok(mut manager) = efivar::system() else {
            error!("EFI variables not available");
            return;
        };

        if let Err(error) = manager.write(&variable, flags, &[0]) {
            warn!("Failed to clear EFI variable '{}': {}", name, error);
        } else {
            debug!("Cleared EFI variable '{}'", name);
        }
    }
}

impl EfiProvider for SystemEfiProvider {
    fn is_secure_boot_enabled(&self) -> bool {
        let variable = Variable::new("SecureBoot");

        efivar::system()
            .ok()
            .and_then(|manager| manager.read(&variable).ok())
            .map(|(value, _)| value.ends_with(&[1]))
            .unwrap_or(false)
    }

    fn is_in_setup_mode(&self) -> bool {
        match read_variable(EFI_GLOBAL_VENDOR, PLATFORM_KEY_VARIABLE) {
            Ok(contents) => contents.is_empty(),
            Err(error) => {
                warn!("Failed to read the platform key: {}", error);
                false
            }
        }
    }

    fn is_pin_change_requested(&self) -> bool {
        Self::read_bool_variable(PIN_CHANGE_REQUEST_VARIABLE)
    }

    fn is_secure_boot_update_allowed(&self) -> bool {
        Self::read_bool_variable(SECURE_BOOT_UPDATE_VARIABLE)
    }

    fn clear_secure_boot_update_request(&self) {
        Self::clear_variable(SECURE_BOOT_UPDATE_VARIABLE)
    }

    fn clear_pin_change_request(&self) {
        Self::clear_variable(PIN_CHANGE_REQUEST_VARIABLE)
    }

    fn read_recovery_bundle(&self) -> Option<String> {
        Self::read_string_variable(RECOVERY_BUNDLE_VARIABLE)
    }

    fn read_boot_keymap(&self) -> Option<String> {
        Self::read_string_variable(BOOT_KEYMAP_VARIABLE)
    }

    fn read_secure_boot_database(
        &self,
        name: &str,
    ) -> Result<Vec<u8>, PuavoError> {
        read_variable(SECURITY_DATABASE_VENDOR, name)
    }
}

/// Global EFI provider instance.
static EFI_PROVIDER: RwLock<Option<Box<dyn EfiProvider>>> = RwLock::new(None);

/// Execute an operation with the current EFI provider.
fn with_provider<F, R>(operation: F) -> R
where
    F: FnOnce(&dyn EfiProvider) -> R,
{
    let guard = EFI_PROVIDER.read().unwrap();
    match guard.as_ref() {
        Some(provider) => operation(provider.as_ref()),
        None => operation(&SystemEfiProvider),
    }
}

/// Set a custom EFI provider
pub fn set_provider(provider: Box<dyn EfiProvider>) {
    let mut guard = EFI_PROVIDER.write().unwrap();
    *guard = Some(provider);
}

/// Reset to the default EFI provider.
pub fn reset_provider() {
    let mut guard = EFI_PROVIDER.write().unwrap();
    *guard = None;
}

/// Check if Secure Boot is enabled.
pub fn is_secure_boot_enabled() -> bool {
    with_provider(|provider| provider.is_secure_boot_enabled())
}

/// Check if Secure Boot updates are permitted on this device.
pub fn is_secure_boot_update_allowed() -> bool {
    with_provider(|provider| provider.is_secure_boot_update_allowed())
}

/// Clear the Secure Boot database update request.
pub fn clear_secure_boot_update_request() {
    with_provider(|provider| provider.clear_secure_boot_update_request())
}

/// Check whether the firmware is in Setup Mode.
pub fn is_in_setup_mode() -> bool {
    with_provider(|provider| provider.is_in_setup_mode())
}

/// Check if a PIN change has been requested via EFI variable.
pub fn is_pin_change_requested() -> bool {
    with_provider(|provider| provider.is_pin_change_requested())
}

/// Clear the PIN change request EFI variable.
pub fn clear_pin_change_request() {
    with_provider(|provider| provider.clear_pin_change_request())
}

/// Read the recovery bundle from the EFI variable.
pub fn read_recovery_bundle() -> Option<String> {
    with_provider(|provider| provider.read_recovery_bundle())
}

/// Read the keymap used by the boot prompts of this device.
pub fn read_boot_keymap() -> Option<String> {
    with_provider(|provider| provider.read_boot_keymap())
}

/// Read a Secure Boot signature database such as db or dbx.
pub fn read_secure_boot_database(name: &str) -> Result<Vec<u8>, PuavoError> {
    with_provider(|provider| provider.read_secure_boot_database(name))
}

#[cfg(test)]
pub mod testing {
    use super::*;
    use std::collections::HashMap;
    use std::sync::atomic::AtomicBool;

    /// Configurable EFI provider shared by the library unit tests.
    pub struct FakeEfiProvider {
        pub secure_boot_enabled: bool,
        pub setup_mode: bool,
        pub pin_change_requested: bool,
        pub secure_boot_update_allowed: bool,
        pub sbat_raise_requested: AtomicBool,
        pub recovery_bundle: Option<String>,
        pub boot_keymap: Option<String>,
        pub security_databases: HashMap<String, Vec<u8>>,
    }

    impl Default for FakeEfiProvider {
        fn default() -> Self {
            Self {
                secure_boot_enabled: false,
                setup_mode: false,
                pin_change_requested: false,
                secure_boot_update_allowed: false,
                sbat_raise_requested: AtomicBool::new(false),
                recovery_bundle: None,
                boot_keymap: None,
                security_databases: HashMap::new(),
            }
        }
    }

    impl EfiProvider for FakeEfiProvider {
        fn is_secure_boot_enabled(&self) -> bool {
            self.secure_boot_enabled
        }

        fn is_in_setup_mode(&self) -> bool {
            self.setup_mode
        }

        fn is_pin_change_requested(&self) -> bool {
            self.pin_change_requested
        }

        fn is_secure_boot_update_allowed(&self) -> bool {
            self.secure_boot_update_allowed
        }

        fn clear_secure_boot_update_request(&self) {}

        fn clear_pin_change_request(&self) {}

        fn read_recovery_bundle(&self) -> Option<String> {
            self.recovery_bundle.clone()
        }

        fn read_boot_keymap(&self) -> Option<String> {
            self.boot_keymap.clone()
        }

        fn read_secure_boot_database(
            &self,
            name: &str,
        ) -> Result<Vec<u8>, PuavoError> {
            Ok(self.security_databases.get(name).cloned().unwrap_or_default())
        }
    }
}

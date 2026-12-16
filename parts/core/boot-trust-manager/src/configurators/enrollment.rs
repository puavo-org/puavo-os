use std::{collections::HashMap, fs, hash::Hash, io::ErrorKind, path::Path};

use log::{debug, error, info};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{
    configurators::Configurator,
    devices::{
        boot_vault::{BootVault, BootVaultResources, BootVaultUnlockMethod},
        unlock_restrictions::UnlockRestrictions,
    },
    display::UserDisplay,
    error::PuavoError,
    hashing::Hashed,
    luks::tokens::{Bindings, LuksTpmEnrollmentPolicy, LuksTpmTokenManager},
    secure_boot::{chain::SystemDevice, quirks::Quirks},
    system::{efi, locale, usage::Usage},
    tpm::read_pcrs_as_string,
};

const CONFIGURATION_BASE_DIRECTORY: &str = "/etc/puavo/enrollment";

/// Directory of the enrollments generated during this boot. It is a tmpfs,
/// so they do not persist across boots.
pub const GENERATED_CONFIGURATION_DIRECTORY: &str = "/run/puavo/enrollment";

const STATE_FILENAME: &str = "enrollment.state.json";

/// Enrollment used for one boot after a reconfiguration. It binds no Secure
/// Boot state, because the new state is measured only after a restart.
const RESET_ENROLLMENT_PATH: &str = "/etc/puavo/reset/enrollment.json";

/// Adds the reset enrollment to the enrollments of this boot. They are kept
/// in a temporary directory, so it is used for one boot only.
pub fn add_reset_enrollment() -> Result<(), PuavoError> {
    let source = Path::new(RESET_ENROLLMENT_PATH);
    let directory = Path::new(GENERATED_CONFIGURATION_DIRECTORY);
    fs::create_dir_all(directory)?;

    let target = directory.join("reset.json");
    info!("Adding {:?} to the enrollments of this boot", source);
    fs::copy(source, &target)?;

    Ok(())
}

#[derive(Serialize, Deserialize, Debug, Clone, Hash)]
pub struct EnrollmentItemConfiguration {
    /// Name of the enrollment item
    pub name: String,
    /// Version of the enrollment item
    pub version: u32,
    /// Enrollment policy
    #[serde(rename = "policy")]
    pub policy: LuksTpmEnrollmentPolicy,
}

impl EnrollmentItemConfiguration {
    /// Reads an enrollment from a file and resolves the public keys its
    /// policy references.
    pub fn read(path: &Path) -> Result<Self, PuavoError> {
        debug!("Reading enrollment configuration file: {:?}", path);

        let data = fs::read_to_string(path)?;
        let mut enrollment =
            serde_json::from_str::<Self>(&data).map_err(|error| {
                PuavoError::MalformedPolicy {
                    path: path.display().to_string(),
                    why: error.to_string(),
                }
            })?;
        enrollment.policy.find_public_keys()?;

        Ok(enrollment)
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
struct EnrollmentSetConfiguration {
    /// All enrollment items to apply. The order matters and the first one
    /// wipes the existing tokens.
    enrollments: Vec<EnrollmentItemConfiguration>,
}

/// Stores the name of the enrollment and its configuration as a hash.
/// The hash is used for detecting changes between boots.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Hash)]
struct EnrollmentStateRecord {
    name: String,
    hash: u64,
}

/// Set of enrollment records.
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
struct EnrollmentSetState {
    enrollments: Vec<EnrollmentStateRecord>,
}

impl EnrollmentSetState {
    /// Serialize the state to JSON and store it in the boot vault.
    /// Used for detecting configuration changes between boots.
    fn save(self, resources: &BootVaultResources) -> Result<(), PuavoError> {
        let state_string = serde_json::to_string(&self)
            .map_err(PuavoError::EnrollmentStateError)?;
        resources.write_property(STATE_FILENAME, state_string)
    }

    /// Load the persisted state from the boot vault if it exists.
    ///
    /// Returns `Ok(Some(state))` when a previous state was found, or
    /// `Ok(None)` when no state has been persisted yet.
    fn load(
        resources: &BootVaultResources,
    ) -> Result<Option<Self>, PuavoError> {
        let json = resources.read_property(STATE_FILENAME)?;
        match json {
            Some(content) => {
                let state = serde_json::from_str(&content)
                    .map_err(PuavoError::EnrollmentStateError)?;
                Ok(Some(state))
            }
            None => Ok(None),
        }
    }

    /// Convert the state into a map of enrollment name to its recorded hash.
    fn as_map(&self) -> HashMap<String, u64> {
        self.enrollments
            .iter()
            .map(|record| (record.name.clone(), record.hash))
            .collect()
    }
}

/// Configurator that (re)enrolls LUKS TPM policies for the boot vault and
/// primary partition using a shared LUKS key, for a whole set of enrollments.
pub struct EnrollmentConfigurator {
    configuration: EnrollmentSetConfiguration,
}

impl EnrollmentConfigurator {
    /// Returns the loaded enrollment configurations.
    pub fn enrollments(&self) -> &[EnrollmentItemConfiguration] {
        &self.configuration.enrollments
    }

    /// Load enrollment configurations from the default system directory.
    pub fn new() -> Result<Vec<Self>, PuavoError> {
        Self::from_directory(CONFIGURATION_BASE_DIRECTORY)
    }

    /// Load enrollment configurations from the specified directory.
    ///
    /// Parameters:
    /// - `directory`: Path to directory containing enrollment JSON files.
    ///
    /// Returns:
    /// A vector of configurators, one per enrollment set found.
    pub fn from_directory(directory: &str) -> Result<Vec<Self>, PuavoError> {
        let enrollments = Self::read_directory(directory)?;

        if enrollments.is_empty() {
            return Ok(Vec::new());
        }

        Ok(vec![Self {
            configuration: EnrollmentSetConfiguration { enrollments },
        }])
    }

    /// Returns the names of the enrollments applied on the last successful
    /// enrollment.
    pub fn applied_names(
        resources: &BootVaultResources,
    ) -> Result<Vec<String>, PuavoError> {
        Ok(EnrollmentSetState::load(resources)?
            .map(|state| {
                state
                    .enrollments
                    .into_iter()
                    .map(|record| record.name)
                    .collect()
            })
            .unwrap_or_default())
    }

    /// Returns the enrollments installed in the image.
    pub fn read_shipped_configurations()
    -> Result<Vec<EnrollmentItemConfiguration>, PuavoError> {
        Self::read_directory(CONFIGURATION_BASE_DIRECTORY)
    }

    /// Reads the enrollments in a directory sorted by file name.
    /// Returns an empty list when the directory is missing.
    fn read_directory(
        directory: &str,
    ) -> Result<Vec<EnrollmentItemConfiguration>, PuavoError> {
        debug!("Loading enrollments from {}", directory);

        let listing = match fs::read_dir(directory) {
            Ok(listing) => listing,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                debug!("{} does not exist, skipping", directory);
                return Ok(Vec::new());
            }
            Err(error) => return Err(error.into()),
        };

        let mut paths: Vec<_> = listing
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|path| {
                path.extension().and_then(|extension| extension.to_str())
                    == Some("json")
            })
            .collect();
        paths.sort();

        paths
            .iter()
            .map(|path| EnrollmentItemConfiguration::read(path))
            .collect()
    }

    /// Returns the enrollments to apply, the installed ones followed by the
    /// ones generated during this boot.
    fn items(&self) -> Result<Vec<EnrollmentItemConfiguration>, PuavoError> {
        let mut items = self.configuration.enrollments.clone();
        items.extend(Self::read_directory(GENERATED_CONFIGURATION_DIRECTORY)?);

        Ok(items)
    }

    /// Return true if any token on the specified device is invalid.
    fn any_invalid_token(
        token_manager: &mut LuksTpmTokenManager,
        pin: Option<&Zeroizing<String>>,
    ) -> Result<bool, PuavoError> {
        let tokens = token_manager.list_tokens()?;

        if tokens.is_empty() {
            // No tokens present, treat as invalid state
            debug!("Device {} has no TPM tokens", token_manager.device_path());
            return Ok(true);
        }

        debug!("Validating tokens on device {}", token_manager.device_path());
        let mut any_invalid_token = false;

        for token_id in tokens.keys() {
            if token_manager.test_token(*token_id, pin) {
                debug!("Token {} is valid", token_id);
                continue;
            }

            debug!("Token {} is invalid", token_id);
            any_invalid_token = true;
        }

        Ok(any_invalid_token)
    }

    /// Compare the desired set (from configuration) with the stored state.
    /// Returns true if they differ in names or versions.
    fn any_configuration_changed(
        items: &[EnrollmentItemConfiguration],
        resources: &BootVaultResources,
    ) -> Result<bool, PuavoError> {
        let enrollment_hashes: HashMap<String, u64> = items
            .iter()
            .map(|enrollment| (enrollment.name.clone(), enrollment.hashed()))
            .collect();

        let installed_enrollment_state = EnrollmentSetState::load(resources)?;
        let installed_enrollment_hashes = installed_enrollment_state
            .as_ref()
            .map(|state| state.as_map())
            .unwrap_or_default();

        Ok(enrollment_hashes != installed_enrollment_hashes)
    }

    /// Collect all unique PCR indices used by the enrollment configurations.
    fn collect_pcr_indices(items: &[EnrollmentItemConfiguration]) -> Vec<u32> {
        let mut indices: Vec<u32> = items
            .iter()
            .flat_map(|enrollment| enrollment.policy.pcr_indices())
            .collect();

        indices.sort();
        indices.dedup();
        indices
    }

    /// Check if the cached PCR state matches the current PCR values.
    fn pcr_cache_matches(
        items: &[EnrollmentItemConfiguration],
        resources: &BootVaultResources,
    ) -> Result<bool, PuavoError> {
        let pcr_indices = Self::collect_pcr_indices(items);
        let pcr_state = read_pcrs_as_string(&pcr_indices)?;
        debug!("Current PCR state: {:?}", pcr_state);

        let cached_pcr_state = resources.read_pcr_state()?.unwrap_or_default();
        debug!("Cached PCR state: {:?}", cached_pcr_state);

        let matches = cached_pcr_state == pcr_state;
        debug!("PCR state unchanged: {}", matches);

        Ok(matches)
    }

    /// Save the current PCR state to the boot vault cache.
    fn save_pcr_cache(
        items: &[EnrollmentItemConfiguration],
        resources: &BootVaultResources,
    ) -> Result<(), PuavoError> {
        let pcr_indices = Self::collect_pcr_indices(items);
        let pcr_state = read_pcrs_as_string(&pcr_indices)?;
        debug!("Current PCR state: {:?}", pcr_state);

        resources.write_pcr_state(pcr_state)?;
        debug!("Saved PCR state");
        Ok(())
    }

    /// Builds the current enrollment state from the configuration.
    fn build_state_from_configurations(
        items: &[EnrollmentItemConfiguration],
    ) -> EnrollmentSetState {
        let enrollments = items
            .iter()
            .map(|enrollment| EnrollmentStateRecord {
                name: enrollment.name.clone(),
                hash: enrollment.hashed(),
            })
            .collect();
        EnrollmentSetState { enrollments }
    }

    /// Enroll all items to the specified device, one token for each
    /// binding of an item. Wipes all the previous TPM tokens.
    fn wipe_and_enroll_to_device(
        token_manager: &mut LuksTpmTokenManager,
        recovery_key_path: &Path,
        pin: Option<&Zeroizing<String>>,
        evaluated: &[(EnrollmentItemConfiguration, Vec<Bindings>)],
    ) -> Result<(), PuavoError> {
        let mut wipe = true;

        let items_with_bindings =
            evaluated.iter().flat_map(|(item, all_bindings)| {
                all_bindings.iter().map(move |bindings| (item, bindings))
            });

        for (item, bindings) in items_with_bindings {
            let policy = &item.policy;

            if policy.public_keys.is_empty() {
                token_manager.enroll(
                    recovery_key_path,
                    policy,
                    bindings,
                    pin,
                    None,
                    wipe,
                )?;
                wipe = false;
            } else {
                for (public_key, _) in &policy.public_keys {
                    token_manager.enroll(
                        recovery_key_path,
                        policy,
                        bindings,
                        pin,
                        Some(public_key),
                        wipe,
                    )?;
                    wipe = false;
                }
            }
        }

        Ok(())
    }

    /// Evaluates every enrollment, once for each chain that the quirks of
    /// this machine expand it into. At least one must match the current state
    /// of the machine, otherwise no token would match and the disk could not
    /// be unlocked. The others may match a future state. When the program is
    /// used as a tool, none needs to match the running system.
    fn evaluate(
        items: Vec<EnrollmentItemConfiguration>,
    ) -> Result<Vec<(EnrollmentItemConfiguration, Vec<Bindings>)>, PuavoError>
    {
        let policies: Vec<&LuksTpmEnrollmentPolicy> =
            items.iter().map(|item| &item.policy).collect();
        let quirks = Quirks::find_active(&policies, &SystemDevice);

        let mut evaluated = Vec::with_capacity(items.len());

        for item in items {
            let mut all_bindings = Vec::new();

            // A quirk measurement and each variant get a token of their own.
            for policy in quirks.expand(&item.policy) {
                match policy.evaluate(&SystemDevice) {
                    Ok(bindings) => all_bindings.push(bindings),
                    Err(error) => error!(
                        "Failed to evaluate '{}' on this machine: {}",
                        item.name, error
                    ),
                }
            }

            if !all_bindings.is_empty() {
                evaluated.push((item, all_bindings));
            }
        }

        let describing: Vec<&str> = evaluated
            .iter()
            .filter(|(_, all_bindings)| {
                all_bindings
                    .iter()
                    .any(|bindings| bindings.describes_current_state)
            })
            .map(|(item, _)| item.name.as_str())
            .collect();

        if describing.is_empty() && Usage::current() == Usage::Boot {
            return Err(PuavoError::NoEnrollmentDescribesMachine);
        }

        if describing.is_empty() {
            info!("No enrollment describes the running system");
        } else {
            info!("This machine is described by {}", describing.join(", "));
        }
        Ok(evaluated)
    }

    /// Enroll all configured TPM policies for the boot vault.
    pub fn enroll_all(
        &mut self,
        boot_vault: &mut BootVault,
        primary_partition: &mut LuksTpmTokenManager,
    ) -> Result<(), PuavoError> {
        let resources = boot_vault.resources().clone();
        let recovery_key = resources.read_recovery_key()?;
        let recovery_key_path = resources.recovery_key_path();

        // Verify we have control over both devices before proceeding
        debug!("Testing recovery key on both devices");
        boot_vault
            .device_mut()
            .test_passphrase(&recovery_key)
            .map_err(|_| PuavoError::InvalidRecoveryKey)?;
        primary_partition
            .test_passphrase(&recovery_key)
            .map_err(|_| PuavoError::InvalidRecoveryKey)?;

        let evaluated = Self::evaluate(self.items()?)?;
        info!("Applying {} enrollment(s)", evaluated.len());

        let pin = boot_vault.pin().cloned();

        // Update the TPM policy of boot vault
        Self::wipe_and_enroll_to_device(
            boot_vault.device_mut(),
            &recovery_key_path,
            pin.as_ref(),
            &evaluated,
        )?;

        let items: Vec<EnrollmentItemConfiguration> =
            evaluated.iter().map(|(item, _)| item.clone()).collect();
        Self::build_state_from_configurations(&items).save(&resources)?;

        // The unlock restrictions and the PCR cache record the running
        // system, and a tool runs on another system than the one it repairs.
        if Usage::current() == Usage::Tool {
            return Ok(());
        }

        let restrictions = UnlockRestrictions::from_current_state();
        if let Err(error) = resources.write_unlock_restrictions(&restrictions) {
            error!("Failed to save unlock restrictions: {}", error);
        }

        // Cache the PCR state after successful enrollment to skip token validation on future boots
        // when PCR values remain unchanged.
        if let Err(error) = Self::save_pcr_cache(&items, &resources) {
            error!("Failed to save PCR cache: {}", error);
        }

        Ok(())
    }
}

impl Configurator for EnrollmentConfigurator {
    fn activate(
        &self,
        boot_vault: &mut BootVault,
        _primary_partition: &mut LuksTpmTokenManager,
    ) -> Result<bool, PuavoError> {
        // Check if enrollment is explicitly required (e.g. PIN change)
        if boot_vault.is_enrollment_required() {
            info!("Enrollment is explicitly required");
            return Ok(true);
        }

        // The enrollments bind the Secure Boot state, so they are skipped
        // while Secure Boot is disabled.
        if !efi::is_secure_boot_enabled() {
            info!("Skipping enrollments, because Secure Boot is disabled");
            return Ok(false);
        }

        if !matches!(
            boot_vault.unlock_method(),
            Some(BootVaultUnlockMethod::TpmToken(..))
        ) {
            info!(
                "Skipping enrollments, because the device was not unlocked with TPM"
            );
            // NOTE: Enrollments might require the TPM PIN, which was not used for unlocking
            return Ok(false);
        }

        let resources = boot_vault.resources();
        let items = self.items()?;

        if Self::any_configuration_changed(&items, resources)? {
            debug!("Enrollment configurations have changed");
            return Ok(true);
        }

        // Check if PCR state matches the cache from last successful enrollment.
        // If PCRs match, we can skip the slow token validation.
        match Self::pcr_cache_matches(&items, resources) {
            Ok(true) => {
                debug!("PCR state matches cache, skipping token validation");
                return Ok(false);
            }
            Ok(false) => {
                debug!("PCR state differs from cache, will validate tokens");
            }
            Err(error) => {
                error!(
                    "Failed to check PCR cache: {}, falling back to token validation",
                    error
                );
            }
        }

        let pin = boot_vault.pin().cloned();
        let any_invalid_token =
            Self::any_invalid_token(boot_vault.device_mut(), pin.as_ref())?;

        Ok(any_invalid_token)
    }

    fn configure(
        &mut self,
        boot_vault: &mut BootVault,
        primary_partition: &mut LuksTpmTokenManager,
        display: &dyn UserDisplay,
    ) -> Result<(), PuavoError> {
        let _ =
            display.show_message(locale::strings().configuring_disk_encryption);
        self.enroll_all(boot_vault, primary_partition)
    }

    fn name(&self) -> &'static str {
        "Enrollment"
    }
}

/// Test helpers for the enrollment state file. They live here because the
/// file name and format are private to this module.
#[cfg(test)]
pub mod testing {
    use super::*;

    /// Writes the specified names as the last applied enrollments.
    pub fn write_applied_names(
        resources: &BootVaultResources,
        names: &[String],
    ) -> Result<(), PuavoError> {
        EnrollmentSetState {
            enrollments: names
                .iter()
                .map(|name| EnrollmentStateRecord {
                    name: name.clone(),
                    hash: 0,
                })
                .collect(),
        }
        .save(resources)
    }
}

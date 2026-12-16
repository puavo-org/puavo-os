use libcryptsetup_rs::consts::flags::{CryptActivate, CryptDeactivate};
use libcryptsetup_rs::consts::vals::EncryptionFormat;
use libcryptsetup_rs::{CryptDevice, CryptInit};
use log::{debug, info};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use zeroize::Zeroizing;

use crate::error::PuavoError;
use crate::luks::ciphers;
use crate::secure_boot::{
    chain::{Device, Measurement},
    validator::Validator,
};
use crate::system::{shell, usage::Usage};
use crate::tpm::pcr_index;

pub const MAX_TOKENS: u32 = 32;
pub const TPM_TOKEN_TYPE: &str = "systemd-tpm2";

// Name of the TPM token field defining whether PIN is required.
pub const TPM_TOKEN_PIN_FIELD: &str = "tpm2-pin";

pub const PCR_PUBLIC_KEY_PREFIX: &str = "tpm2-pcr-public-key";

/// Representation of a systemd TPM2 LUKS token stored in the LUKS header.
///
/// This mirrors the JSON structure returned by cryptsetup for tokens of type `systemd-tpm2`.
#[derive(Serialize, Deserialize, Debug)]
pub struct LuksTpmToken {
    /// PCR list for direct TPM binding (e.g. [7]).
    #[serde(rename = "tpm2-pcrs", default)]
    specific_pcrs: Vec<u8>,

    /// PCR list to be verified using a TPM public key policy.
    #[serde(rename = "tpm2-pubkey_pcrs", default)]
    public_key_pcrs: Option<Vec<u8>>,

    /// Whether a user PIN must be provided during unlock.
    #[serde(rename = "tpm2-pin", default)]
    pub use_pin: bool,
}

/// Enrollment policy used when creating a TPM2 token via `systemd-cryptenroll`.
#[derive(Serialize, Deserialize, Debug, Clone, Hash)]
pub struct LuksTpmEnrollmentPolicy {
    /// The PCRs to bind, each with the chain of measurements used to predict
    /// its value. A PCR without a chain is bound to its current value. The
    /// map is ordered, so the policy hashes and serializes the same way every
    /// time.
    #[serde(rename = "tpm2-pcrs")]
    pub specific_pcrs: Option<BTreeMap<String, Option<Vec<Measurement>>>>,

    /// PCR expressions to be validated using a TPM public key policy (e.g. ["11:sha256"]).
    #[serde(rename = "tpm2-public-key-pcrs", default)]
    pub public_key_pcrs_expressions: Vec<String>,

    /// Directory containing TPM2 public keys to enroll.
    #[serde(rename = "tpm2-public-key-directory", default)]
    pub public_key_directory: Option<String>,

    // List of public keys inside the directory and their digests.
    // The digest is stored, because it affects the hash of this policy,
    // which is used to detect changes.
    #[serde(skip)]
    pub public_keys: Vec<(PathBuf, String)>,
}

/// The PCR expressions passed to the enrollment tool, and whether they match
/// the current state of the machine.
pub struct Bindings {
    pub pcr_expressions: Vec<String>,
    pub describes_current_state: bool,
}

impl LuksTpmEnrollmentPolicy {
    /// Evaluates every chain of this policy.
    pub fn evaluate(
        &self,
        device: &impl Device,
    ) -> Result<Bindings, PuavoError> {
        let Some(pcrs) = &self.specific_pcrs else {
            info!("No specific PCRs in policy");
            return Ok(Bindings {
                pcr_expressions: Vec::new(),
                describes_current_state: true,
            });
        };

        let mut pcr_expressions = Vec::with_capacity(pcrs.len());
        let mut describes_current_state = true;

        for (register, chain) in pcrs {
            let Some(chain) = chain else {
                // Without a chain the tool reads the current PCR value.
                debug!("{register} is bound to its current value");
                pcr_expressions.push(register.clone());
                continue;
            };

            let comparison = Validator::new(device).check(register, chain)?;
            comparison.log_result();

            let register_holds_it = comparison.matches == Some(true);
            describes_current_state &= register_holds_it;
            pcr_expressions
                .push(format!("{register}={}", comparison.predicted));
        }

        debug!(
            "The policy binds {:?} and {} the current state",
            pcr_expressions,
            match describes_current_state {
                true => "matches",
                false => "does not match",
            }
        );

        Ok(Bindings { pcr_expressions, describes_current_state })
    }

    /// Extract unique PCR indices used by this enrollment policy.
    ///
    /// Returns a sorted, deduplicated vector of PCR indices from both
    /// specific PCR expressions and public key PCR expressions.
    pub fn pcr_indices(&self) -> Vec<u32> {
        let pcrs: Vec<String> = self
            .specific_pcrs
            .as_ref()
            .map(|pcrs| pcrs.keys().cloned().collect())
            .unwrap_or_default();

        let mut indices: Vec<u32> = pcrs
            .iter()
            .chain(self.public_key_pcrs_expressions.iter())
            .filter_map(|expression| pcr_index(expression))
            .collect();

        indices.sort();
        indices.dedup();
        indices
    }

    /// Finds the public keys in the configured directory and computes their digests.
    pub fn find_public_keys(&mut self) -> Result<(), PuavoError> {
        self.public_keys.clear();

        let directory = match &self.public_key_directory {
            Some(directory) => directory,
            None => return Ok(()), // No directory configured
        };

        debug!("Looking for PCR public keys in directory: {}", directory);

        // Collect the paths of each public key and compute its digest
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let path = entry.path();
            let is_pcr_public_key = path
                .file_name()
                .and_then(|file_name| file_name.to_str())
                .map(|file_name| file_name.starts_with(PCR_PUBLIC_KEY_PREFIX))
                .unwrap_or_default();

            if is_pcr_public_key {
                debug!("Found PCR public key: {}", path.display());
                let key_data = fs::read(&path)?;
                let key_digest = format!("{:X}", Sha256::digest(key_data));
                self.public_keys.push((path, key_digest));
            }
        }

        self.public_keys.sort_by(|key1, key2| key1.0.cmp(&key2.0));

        debug!("Found {} public key(s) for enrollment", self.public_keys.len());
        Ok(())
    }
}

/// Helper for interacting with a LUKS2 device to manage TPM2 tokens.
pub struct LuksTpmTokenManager {
    device: CryptDevice,
    device_path: String,
}

impl LuksTpmTokenManager {
    /// Returns whether the specified token requires PIN
    ///
    /// Parameters:
    /// - `device`: The crypt device handle used to inspect the token
    /// - `token_index`: The index of token
    ///
    /// Errors:
    /// Propagates cryptsetup errors.
    pub fn is_pin_required(
        device: &mut CryptDevice,
        token_index: u32,
    ) -> Result<bool, PuavoError> {
        let token = match device.token_handle().json_get(token_index)? {
            Value::Object(token) => token,
            value => {
                return Err(PuavoError::LuksError(format!(
                    "Unexpected token format: {0}",
                    value
                )));
            }
        };

        match token.get_key_value(TPM_TOKEN_PIN_FIELD) {
            Some((_, Value::Bool(pin))) => Ok(*pin),
            Some((_, value)) => Err(PuavoError::LuksError(format!(
                "Unexpected token PIN value: {0}",
                value
            ))),
            None => Ok(false),
        }
    }

    /// Construct a manager from an existing crypt device handle and its path.
    pub fn new(device: CryptDevice, device_path: String) -> Self {
        Self { device, device_path }
    }

    /// Construct a manager by initializing and loading a LUKS2 device from a device path (e.g. `/dev/nvme0n1p3`).
    ///
    /// Parameters:
    /// * `device_path` - Path to the LUKS2 device (e.g. `/dev/nvme0n1p3`).
    ///
    /// Errors:
    /// Returns `PuavoError` if initialization or loading fails.
    pub fn from_device_path(device_path: String) -> Result<Self, PuavoError> {
        debug!("Initializing LUKS device from {}", device_path);
        let mut device = CryptInit::init(Path::new(&device_path))?;
        debug!("Loading LUKS device from {}", device_path);
        device
            .context_handle()
            .load::<()>(Some(EncryptionFormat::Luks2), None)?;
        ciphers::refuse_null_cipher(&mut device)?;
        let manager = Self::new(device, device_path);
        Ok(manager)
    }

    /// Reload the LUKS2 device metadata from disk.
    ///
    /// Errors:
    /// Returns `PuavoError` if reloading fails.
    pub fn reload(&mut self) -> Result<(), PuavoError> {
        debug!("Reloading LUKS device from {}", self.device_path);
        self.device
            .context_handle()
            .load::<()>(Some(EncryptionFormat::Luks2), None)?;
        Ok(())
    }

    /// Construct a manager by attaching to an already opened LUKS2 device by its name.
    ///
    /// Parameters:
    /// * `name` - Name of the LUKS device mapping (`/dev/mapper/<name>`).
    ///
    /// Errors:
    /// Returns `PuavoError` if initialization or loading fails.
    pub fn from_name(name: &str) -> Result<Self, PuavoError> {
        debug!("Initializing LUKS device from name {}", name);
        let mut device = CryptInit::init_by_name_and_header(name, None)?;
        debug!("Loading LUKS device from name {}", name);
        device
            .context_handle()
            .load::<()>(Some(EncryptionFormat::Luks2), None)?;
        let device_path = device
            .status_handle()
            .get_device_path()?
            .to_string_lossy()
            .to_string();
        let manager = Self::new(device, device_path);
        Ok(manager)
    }

    /// List all TPM tokens present in the LUKS2 header.
    ///
    /// Errors:
    /// Returns `PuavoError` if token retrieval or parsing fails.
    pub fn list_tokens(
        &mut self,
    ) -> Result<HashMap<u32, LuksTpmToken>, PuavoError> {
        let luks_device = &mut self.device;

        let token_jsons = (0..MAX_TOKENS).filter_map(|token_index| {
            luks_device
                .token_handle()
                .json_get(token_index)
                .ok()
                .map(|json| (token_index, json))
        });

        let mut tokens = HashMap::new();

        for (token_index, token_json) in token_jsons {
            // Only consider systemd TPM2 tokens
            let token_type = token_json
                .get("type")
                .and_then(|value| value.as_str())
                .unwrap_or("");
            if token_type != TPM_TOKEN_TYPE {
                continue;
            }

            let token: LuksTpmToken = serde_json::from_value(token_json)
                .map_err(|_| {
                    PuavoError::LuksError(
                        "Failed to parse TPM token JSON".into(),
                    )
                })?;

            tokens.insert(token_index, token);
        }

        Ok(tokens)
    }

    /// Enroll a TPM2 token using `systemd-cryptenroll` according to `policy`.
    ///
    /// Parameters:
    /// * `recovery_key_path` - Path to the recovery key file.
    /// * `policy` - The enrollment policy specifying PCRs, PIN usage, and other options.
    /// * `bindings` - The PCR values the policy binds, computed for this machine.
    /// * `pin` - Optional PIN used for unlocking the device.
    /// * `public_key_path` - Path to a TPM PCR public key.
    /// * `wipe` - If true, any existing TPM token will be removed before enrolling the new one.
    ///
    /// Errors:
    /// Returns `PuavoError` if enrollment fails.
    pub fn enroll(
        &self,
        recovery_key_path: &Path,
        policy: &LuksTpmEnrollmentPolicy,
        bindings: &Bindings,
        pin: Option<&Zeroizing<String>>,
        public_key_path: Option<&PathBuf>,
        wipe: bool,
    ) -> Result<(), PuavoError> {
        let mut arguments: Vec<String> = Vec::new();
        arguments.push(self.device_path.clone());
        arguments.push("--tpm2-device=auto".to_string());

        if wipe {
            arguments.push("--wipe-slot=tpm2".to_string());
        }

        // Always passed, because without the option systemd-cryptenroll
        // binds PCR 7 by default.
        arguments.push(format!(
            "--tpm2-pcrs={}",
            bindings.pcr_expressions.join("+")
        ));

        // A public key is used only together with PCRs it signs.
        match public_key_path {
            Some(public_key_path)
                if !policy.public_key_pcrs_expressions.is_empty() =>
            {
                // A newer systemd refuses a bank after a signed PCR. The
                // index alone works with every systemd.
                let public_key_pcrs: Vec<String> = policy
                    .public_key_pcrs_expressions
                    .iter()
                    .map(|expression| match pcr_index(expression) {
                        Some(index) => index.to_string(),
                        None => expression.clone(),
                    })
                    .collect();
                arguments.push(format!(
                    "--tpm2-public-key-pcrs={}",
                    public_key_pcrs.join("+")
                ));
                arguments.push(format!(
                    "--tpm2-public-key={}",
                    public_key_path.display()
                ));

                // A tool runs on another system, which has no signature of
                // the PCRs of the system it repairs. The enrollment works
                // without one.
                //
                // Specify the signature file explicitly to enforce verification
                if Usage::current() == Usage::Boot {
                    arguments.push(
                        "--tpm2-signature=/run/systemd/tpm2-pcr-signature.json"
                            .to_string(),
                    );
                }
            }
            _ => {}
        }

        if pin.is_some() {
            arguments.push("--tpm2-with-pin=yes".to_string());
        }

        arguments
            .push(format!("--unlock-key-file={}", recovery_key_path.display()));

        debug!("Executing systemd-cryptenroll with: {:#?}", arguments);

        // TODO: Bound this with a timeout of multiple minutes, so
        // the process cannot hang boot indefinitely.
        // This is a critical operation, so the timeout must be
        // long enough to cover slow TPMs.
        shell::run(
            Command::new("systemd-cryptenroll")
                .args(&arguments)
                // Security note: NEWPIN must be passed via environment variable
                // as standard input does not work and there does not seem to be
                // any other reliable way. While systemd erases the variable, it
                // remains briefly visible via /proc.
                .env("NEWPIN", pin.map(|pin| pin.as_str()).unwrap_or_default())
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped()),
        )
    }

    /// Tests the validity of the specified token.
    ///
    /// Parameters:
    /// * `token_id` - The identifier of the token to test.
    /// * `pin` - Optional PIN used for unlocking the token
    ///
    /// Returns:
    /// Whether the token unlocks the device.
    pub fn test_token(
        &mut self,
        token_id: u32,
        pin: Option<&Zeroizing<String>>,
    ) -> bool {
        if let Some(pin) = pin {
            self.device
                .token_handle()
                .activate_by_token_pin::<()>(
                    None,
                    None,
                    Some(token_id),
                    pin.as_bytes(),
                    None,
                    CryptActivate::empty(),
                )
                .is_ok()
        } else {
            self.device
                .token_handle()
                .activate_by_token::<()>(
                    None,
                    Some(token_id),
                    None,
                    CryptActivate::empty(),
                )
                .is_ok()
        }
    }

    /// Mutable access to the underlying crypt device handle.
    pub fn device_mut(&mut self) -> &mut CryptDevice {
        &mut self.device
    }

    /// Get the device path managed by this token manager.
    pub fn device_path(&self) -> &String {
        &self.device_path
    }

    /// Validate that a passphrase can unlock the device by attempting to derive
    /// the volume key using the specified `passphrase`.
    ///
    /// Parameters:
    /// * `passphrase` - The passphrase to test.
    ///
    /// Errors:
    /// Returns `PuavoError` if the passphrase is invalid or internal errors occur.
    pub fn test_passphrase(
        &mut self,
        passphrase: &Zeroizing<String>,
    ) -> Result<(), PuavoError> {
        let volume_key_size = self.device.status_handle().get_volume_key_size();
        let mut volume_key_buffer: Zeroizing<Vec<u8>> =
            Zeroizing::new(vec![0u8; volume_key_size as usize]);

        let passphrase_bytes = passphrase.as_bytes();

        self.device.volume_key_handle().get(
            None,
            &mut volume_key_buffer,
            Some(passphrase_bytes),
        )?;

        Ok(())
    }

    /// Unmounts the device managed by this token manager.
    ///
    /// Parameters:
    /// - `name` - The name of the LUKS device mapping to unmount.
    ///
    /// Errors:
    /// Returns `PuavoError` if unmounting fails.
    pub fn unmount(&mut self, name: &str) -> Result<(), PuavoError> {
        debug!("Closing LUKS device: {}", name);
        self.device
            .activate_handle()
            .deactivate(name, CryptDeactivate::empty())?;
        Ok(())
    }
}

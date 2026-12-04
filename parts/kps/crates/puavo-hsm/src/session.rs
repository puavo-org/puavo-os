use cryptoki::context::Pkcs11;
use cryptoki::error::{Error, RvError};
use cryptoki::session::{Session, UserType};
use cryptoki::slot::Slot;
use cryptoki::types::AuthPin;
use r2d2::ManageConnection;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use zeroize::Zeroizing;

use crate::pkcs11;

/// Errors that can occur during HSM operations
#[derive(Debug, thiserror::Error)]
pub enum HsmSessionError {
    #[error("Failed to acquire HSM slot")]
    AcquireSessionFailed,

    #[error("Failed to initialize HSM: {0}")]
    InitializationFailed(Error),

    #[error("No free slots available for token initialization")]
    NoFreeSlots,

    #[error("Token with label '{0}' not found")]
    TokenNotFound(String),

    #[error("Failed to open HSM session: {0}")]
    SessionOpenFailed(Error),

    #[error("Authentication failed: {0}")]
    AuthenticationFailed(Error),

    #[error("Token '{0}' is on another device")]
    DeviceChanged(String),

    #[error("PIN not sent again after the token refused it")]
    PinRefused,
}

/// HSM session handle with automatic cleanup
pub struct HsmSession {
    session: Session,
    slot_id: u64,
}

/// Find slot by token label
///
/// Parameters:
/// * `pkcs11` - PKCS#11 context
/// * `slots` - Available slots to search
/// * `token_label` - Label to match
///
/// Returns:
/// Tuple of the slot and its ID if found
fn find_slot_by_label(
    pkcs11: &Pkcs11,
    slots: &[Slot],
    token_label: &str,
) -> Option<(Slot, u64)> {
    slots
        .iter()
        .enumerate()
        .find(|(_, slot)| {
            pkcs11
                .get_token_info(**slot)
                .map(|token_info| token_info.label().trim() == token_label)
                .unwrap_or(false)
        })
        .map(|(index, slot)| (*slot, index as u64))
}

/// What the module reports about the device of a token. Two devices are
/// the same when all of it is equal.
#[derive(Default, PartialEq)]
struct DeviceIdentity {
    slot_description: String,
    serial_number: String,
    model: String,
    manufacturer: String,
}

/// Read the identity of the device in the slot
fn read_device_identity(
    pkcs11: &Pkcs11,
    slot: Slot,
) -> Result<DeviceIdentity, HsmSessionError> {
    let slot_info = pkcs11
        .get_slot_info(slot)
        .map_err(HsmSessionError::InitializationFailed)?;
    let token_info = pkcs11
        .get_token_info(slot)
        .map_err(HsmSessionError::InitializationFailed)?;

    Ok(DeviceIdentity {
        slot_description: slot_info.slot_description().to_string(),
        serial_number: token_info.serial_number().to_string(),
        model: token_info.model().to_string(),
        manufacturer: token_info.manufacturer_id().to_string(),
    })
}

/// Whether the token refused the PIN itself, so that it would refuse the
/// same PIN again
fn is_pin_refused(error: &Error) -> bool {
    matches!(
        error,
        Error::Pkcs11(
            RvError::PinIncorrect
                | RvError::PinInvalid
                | RvError::PinLenRange
                | RvError::PinExpired
                | RvError::PinLocked
                | RvError::PinTooWeak,
            _
        )
    )
}

impl HsmSession {
    /// Initialize a new HSM session
    ///
    /// Parameters:
    /// * `module_path` - Path to PKCS#11 module library
    /// * `token_label` - Token label to find
    /// * `pin` - User PIN for authentication
    ///
    /// Returns:
    /// Authenticated HSM session
    ///
    /// Errors:
    /// Returns `HsmSessionError` if token is not found or authentication fails
    pub fn new(
        module_path: &Path,
        token_label: &str,
        pin: &Zeroizing<String>,
    ) -> Result<Self, HsmSessionError> {
        // Get or initialize the global PKCS#11 context
        let pkcs11 = pkcs11(module_path);

        // Find slot with matching token label
        let slots = pkcs11
            .get_slots_with_initialized_token()
            .map_err(HsmSessionError::InitializationFailed)?;

        let (slot, slot_id) = find_slot_by_label(pkcs11, &slots, token_label)
            .ok_or(HsmSessionError::TokenNotFound(
            token_label.to_string(),
        ))?;

        // Open session
        let session = pkcs11
            .open_rw_session(slot)
            .map_err(HsmSessionError::SessionOpenFailed)?;

        // Authenticate
        let pin = AuthPin::new(pin.as_str().to_owned());
        session
            .login(UserType::User, Some(&pin))
            // If we are already logged in, ignore the error.
            // Only one login is needed for multiple sessions to the same token.
            .or_else(|error| match error {
                Error::Pkcs11(RvError::UserAlreadyLoggedIn, ..) => Ok(()),
                _ => Err(error),
            })
            .map_err(HsmSessionError::AuthenticationFailed)?;

        tracing::info!(
            "HSM session initialized for token '{}' on slot {}",
            token_label,
            slot_id
        );

        Ok(Self { session, slot_id })
    }

    /// Get reference to the underlying PKCS#11 session
    ///
    /// Returns:
    /// Reference to the PKCS#11 session
    pub fn session(&self) -> &Session {
        &self.session
    }

    /// Get the slot ID
    ///
    /// Returns:
    /// HSM slot identifier
    pub fn slot_id(&self) -> u64 {
        self.slot_id
    }
}

/// A pool of HSM sessions
pub type HsmSessionPool = r2d2::Pool<HsmSessionManager>;

/// Session manager for HSM connections with error handling
pub struct HsmSessionManager {
    module_path: PathBuf,
    token_label: String,

    /// None after the token refused it
    pin: Mutex<Option<Zeroizing<String>>>,

    /// Identity of the device where the PIN was verified
    device_identity: DeviceIdentity,

    /// Called when the token refuses the PIN or is on another device
    on_unusable: Box<dyn Fn() + Send + Sync>,
}

impl HsmSessionManager {
    /// Create new session manager
    ///
    /// Parameters:
    /// * `module_path` - Path to PKCS#11 module library
    /// * `token_label` - Token label to find
    /// * `pin` - User PIN for session authentication
    /// * `on_unusable` - Called when the token refuses the PIN or is on
    ///   another device than at `verify_pin`
    ///
    /// Returns:
    /// New HSM session manager instance
    pub fn new(
        module_path: PathBuf,
        token_label: String,
        pin: Zeroizing<String>,
        on_unusable: Box<dyn Fn() + Send + Sync>,
    ) -> Self {
        Self {
            module_path,
            token_label,
            pin: Mutex::new(Some(pin)),
            device_identity: DeviceIdentity::default(),
            on_unusable,
        }
    }

    /// Verify the PIN by opening a single test session and authenticating.
    /// Records the identity of the token's device.
    ///
    /// Errors:
    /// Returns `HsmSessionError` if the token is not found or authentication fails
    pub fn verify_pin(&mut self) -> Result<(), HsmSessionError> {
        let pkcs11 = pkcs11(&self.module_path);
        let (slot, slot_id) = self.get_slot(pkcs11)?;
        self.device_identity = read_device_identity(pkcs11, slot)?;

        let session = pkcs11
            .open_rw_session(slot)
            .map_err(HsmSessionError::SessionOpenFailed)?;

        let pin_guard = self.pin.lock().unwrap_or_else(PoisonError::into_inner);
        let pin = pin_guard.as_ref().ok_or(HsmSessionError::PinRefused)?;
        let pin = AuthPin::new(pin.as_str().to_owned());
        session
            .login(UserType::User, Some(&pin))
            .or_else(|error| match error {
                Error::Pkcs11(RvError::UserAlreadyLoggedIn, ..) => Ok(()),
                _ => Err(error),
            })
            .map_err(HsmSessionError::AuthenticationFailed)?;

        tracing::info!(
            "PIN verified successfully for token on slot {}",
            slot_id
        );

        Ok(())
    }

    /// Attempt to get the slot for the configured token label
    ///
    /// Parameters:
    /// * `pkcs11` - PKCS#11 context
    ///
    /// Returns:
    /// Tuple of the slot and its ID
    ///
    /// Errors:
    /// Returns `HsmSessionError` if the token is not found
    fn get_slot(
        &self,
        pkcs11: &Pkcs11,
    ) -> Result<(Slot, u64), HsmSessionError> {
        // Find the configured slot from all initialized slots
        let slots = pkcs11
            .get_slots_with_initialized_token()
            .map_err(HsmSessionError::InitializationFailed)?;

        let (slot, slot_id) =
            find_slot_by_label(pkcs11, &slots, &self.token_label).ok_or_else(
                || HsmSessionError::TokenNotFound(self.token_label.clone()),
            )?;

        Ok((slot, slot_id))
    }
}

impl ManageConnection for HsmSessionManager {
    type Connection = HsmSession;
    type Error = HsmSessionError;

    /// Attempts to create a new connection
    fn connect(&self) -> Result<Self::Connection, Self::Error> {
        let pkcs11 = pkcs11(&self.module_path);
        let (slot, slot_id) = self.get_slot(pkcs11)?;

        if read_device_identity(pkcs11, slot)? != self.device_identity {
            tracing::warn!("Token on slot {} is another device", slot_id);
            (self.on_unusable)();
            return Err(HsmSessionError::DeviceChanged(
                self.token_label.clone(),
            ));
        }

        let session = pkcs11
            .open_rw_session(slot)
            .map_err(HsmSessionError::SessionOpenFailed)?;

        tracing::debug!("Authenticating HSM session on slot {}", slot_id);

        // Held through the login, so the other pool threads never send a PIN
        // the token has refused.
        let mut pin_guard =
            self.pin.lock().unwrap_or_else(PoisonError::into_inner);
        let pin = pin_guard.as_ref().ok_or(HsmSessionError::PinRefused)?;

        // Authenticate
        let pin = AuthPin::new(pin.as_str().to_owned());
        session
            .login(UserType::User, Some(&pin))
            // If we are already logged in, ignore the error.
            // Only one login is needed for multiple sessions to the same token.
            .or_else(|error| match error {
                Error::Pkcs11(RvError::UserAlreadyLoggedIn, ..) => Ok(()),
                _ => Err(error),
            })
            .inspect_err(|error| {
                if is_pin_refused(error) {
                    tracing::warn!("Token on slot {} refused the PIN", slot_id);
                    *pin_guard = None;
                    (self.on_unusable)();
                }
            })
            .map_err(HsmSessionError::AuthenticationFailed)?;

        Ok(HsmSession { session, slot_id })
    }

    /// Determines if the connection is still connected to the HSM
    fn is_valid(
        &self,
        connection: &mut Self::Connection,
    ) -> Result<(), Self::Error> {
        connection
            .session
            .get_session_info()
            .map(|_| ())
            .map_err(HsmSessionError::InitializationFailed)
    }

    /// *Quickly* determines if the HSM connection is no longer usable.
    fn has_broken(&self, connection: &mut Self::Connection) -> bool {
        connection.session.get_session_info().is_err()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::tests::initialize_test_token_via_pkcs11;
    use crate::{
        DEFAULT_PIN, DEFAULT_SOFTWARE_MODULE, TestHsmSession, default_pin,
    };

    #[test]
    fn token_on_another_device_gets_no_login() {
        let test_session = TestHsmSession::new().unwrap();

        let unusable_count = Arc::new(AtomicUsize::new(0));
        let counted_unusable_count = unusable_count.clone();
        let mut session_manager = HsmSessionManager::new(
            DEFAULT_SOFTWARE_MODULE.into(),
            test_session.token_label().into(),
            default_pin(),
            Box::new(move || {
                counted_unusable_count.fetch_add(1, Ordering::SeqCst);
            }),
        );
        session_manager.verify_pin().unwrap();
        assert!(session_manager.connect().is_ok());

        // The PIN is right, so only a refusal before the login fails this.
        session_manager.device_identity.serial_number =
            "changed-serial".to_string();
        assert!(matches!(
            session_manager.connect(),
            Err(HsmSessionError::DeviceChanged(_))
        ));
        assert_eq!(unusable_count.load(Ordering::SeqCst), 1);
    }

    /// Threads a session pool opens its sessions on
    const POOL_THREAD_COUNT: usize = 3;

    #[test]
    fn refused_pin_is_sent_once_and_makes_the_token_unusable() {
        let label = "puavo-hsm-refused-pin";
        let slot = initialize_test_token_via_pkcs11(label).unwrap();

        let unusable_count = Arc::new(AtomicUsize::new(0));
        let counted_unusable_count = unusable_count.clone();
        let mut session_manager = HsmSessionManager::new(
            DEFAULT_SOFTWARE_MODULE.into(),
            label.into(),
            default_pin(),
            Box::new(move || {
                counted_unusable_count.fetch_add(1, Ordering::SeqCst);
            }),
        );
        session_manager.verify_pin().unwrap();

        // Change the PIN on the token, nobody being logged in
        let session = pkcs11(Path::new(DEFAULT_SOFTWARE_MODULE))
            .open_rw_session(slot)
            .unwrap();
        let new_pin = AuthPin::new("654321".to_string());
        session
            .set_pin(&AuthPin::new(DEFAULT_PIN.to_string()), &new_pin)
            .unwrap();
        drop(session);

        let connect_results: Vec<_> = std::thread::scope(|scope| {
            let connect_threads: Vec<_> = (0..POOL_THREAD_COUNT)
                .map(|_| scope.spawn(|| session_manager.connect()))
                .collect();
            connect_threads
                .into_iter()
                .map(|connect_thread| connect_thread.join().unwrap())
                .collect()
        });

        let refused_login_count = connect_results
            .iter()
            .filter(|result| {
                matches!(result, Err(HsmSessionError::AuthenticationFailed(_)))
            })
            .count();
        assert_eq!(refused_login_count, 1);
        assert_eq!(unusable_count.load(Ordering::SeqCst), 1);
    }
}

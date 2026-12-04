use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use puavo_hsm::{
    HsmSessionError,
    session::{HsmSessionManager, HsmSessionPool},
};
use r2d2::PooledConnection;
use zeroize::Zeroizing;

use crate::{config::KpsConfig, error::Error};

/// How long to wait for HSM session when acquiring from pool?
pub const SESSION_TIMEOUT_SECONDS: u64 = 4;

/// Shared daemon context containing permanent objects
pub struct DaemonContext {
    /// KPS configuration
    config: KpsConfig,

    /// HSM session pool
    hsm_session_pool: Arc<Mutex<Option<HsmSessionPool>>>,
}

impl DaemonContext {
    /// Create new daemon context
    ///
    /// Returns:
    /// New daemon context instance
    pub fn new(config: KpsConfig) -> Result<Self, HsmSessionError> {
        Ok(Self { config, hsm_session_pool: Arc::new(Mutex::new(None)) })
    }

    /// Initializes the HSM session pool
    ///
    /// Parameters:
    /// * `pin` - HSM PIN to use for sessions
    pub fn initialize_session_pool(
        &self,
        pin: Zeroizing<String>,
    ) -> Result<(), Error> {
        // An unusable token returns the daemon to the uninitialized state.
        let hsm_session_pool = Arc::downgrade(&self.hsm_session_pool);
        let uninitialize = move || {
            let Some(hsm_session_pool) = hsm_session_pool.upgrade() else {
                return;
            };
            if let Ok(mut hsm_session_pool) = hsm_session_pool.lock() {
                *hsm_session_pool = None;
            }
        };

        let mut session_manager = HsmSessionManager::new(
            self.config.hsm.module_path.clone(),
            self.config.hsm.token_label.clone(),
            pin,
            Box::new(uninitialize),
        );

        // Verify the PIN with a single session before building the pool
        // to avoid burning multiple PIN retry attempts on incorrect PIN.
        session_manager.verify_pin().map_err(|error| {
            Error::SessionPoolInitializationFailed(error.to_string())
        })?;

        let session_pool = HsmSessionPool::builder()
            .build(session_manager)
            .map_err(|error| {
                Error::SessionPoolInitializationFailed(error.to_string())
            })?;

        let mut session_pool_guard = self
            .hsm_session_pool
            .lock()
            .map_err(|_| Error::SessionLockFailure)?;
        let _ = session_pool_guard.insert(session_pool);

        Ok(())
    }

    /// Get HSM session from pool
    ///
    /// Returns:
    /// Pooled HSM session
    ///
    /// Errors:
    /// Returns an error if the session could not be acquired.
    /// This can happen if the session pool is not initialized.
    pub fn get_hsm_session(
        &self,
    ) -> Result<PooledConnection<HsmSessionManager>, Error> {
        let session_pool_guard = self
            .hsm_session_pool
            .lock()
            .map_err(|_| Error::SessionLockFailure)?;

        let session_pool = session_pool_guard
            .as_ref()
            .ok_or(Error::SessionPoolNotInitialized)?;

        session_pool
            .get_timeout(Duration::from_secs(SESSION_TIMEOUT_SECONDS))
            .map_err(|_| Error::SessionAcquisitionTimeout)
    }

    /// Get reference to configuration
    pub fn config(&self) -> &KpsConfig {
        &self.config
    }
}

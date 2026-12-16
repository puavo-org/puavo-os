/// Main entry point for the Boot Trust Manager application.
///
/// This application manages boot trust state by maintaining a shared LUKS recovery key stored
/// inside a "boot vault" (a LUKS2 filesystem image on the EFI partition).
/// The vault and the primary encrypted system partition share the
/// same unlock policy (TPM-bound tokens and recovery key).
///
/// Configurators are small tasks discovered via JSON trigger
/// configuration files. Each encapsulates a specific maintenance or recovery
/// action such as TPM enrollment or displaying the recovery key.
///
/// This module initializes logging, parses configuration, and delegates management
/// to the `BootTrustManager`.
use clap::{Parser, Subcommand};

use boot_trust_manager::{
    boot_trust_manager::{BootTrustManager, BootTrustManagerConfiguration},
    error::PuavoError,
    secure_boot::{self, prediction, update::PENDING_DIRECTORY},
    system::{reboot, usage::Usage},
};
use std::path::{Path, PathBuf};

#[derive(Parser, Debug)]
#[command(author, version, about, long_about = None)]
struct ApplicationConfiguration {
    /// Use console UI instead of Plymouth
    #[arg(long = "force-console")]
    force_console: bool,

    /// How the manager is used: in the boot of its system, or as a tool on
    /// the disk of another. The command selects it by default
    #[arg(long = "usage", env = "PUAVO_BOOT_TRUST_MANAGER_USAGE", value_enum)]
    usage: Option<Usage>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug, Clone)]
enum Commands {
    /// Closes the boot vault
    Close {
        /// Path to the boot vault mountpoint
        mountpoint: String,
    },
    /// Run configurators and automatically unmount everything afterwards
    Manage,
    /// Unlock a disk with a recovery key and run the configurators as a
    /// tool. They ask what to repair. The key and the answers come from
    /// standard input
    Reset {
        /// Device node path containing the EFI partition with boot vault and
        /// primary encrypted partition
        #[arg(long = "device")]
        device: Option<String>,
    },
    /// Print the PCR values a policy predicts and their current values
    Predict {
        /// Path to an enrollment policy file
        #[arg(long = "policy")]
        policy: PathBuf,
    },
    /// Unlock the boot vault and leave it open for external access
    Open {
        /// Device node path containing the EFI partition with boot vault and primary encrypted partition
        #[arg(long = "device")]
        device: Option<String>,
    },
    /// Write newer Secure Boot databases with the keys in a directory
    UpdateSecureBoot {
        /// Directory of the databases installed in the image
        #[arg(long = "databases")]
        databases: PathBuf,

        /// Directory of the KEK, the device certificate and the records of
        /// the enrolled databases
        #[arg(long = "keys")]
        keys: PathBuf,
    },
}

fn main() -> Result<(), i32> {
    let configuration = ApplicationConfiguration::parse();

    let _ = env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("debug"),
    )
    .format_timestamp_secs()
    .try_init();

    let command = configuration.command.clone();
    let usage = configuration.usage.unwrap_or(match command {
        Commands::Reset { .. } => Usage::Tool,
        _ => Usage::Boot,
    });
    Usage::set_current(usage);

    let manager_config = BootTrustManagerConfiguration {
        force_console: configuration.force_console,
    };
    let manager = BootTrustManager::new(manager_config);

    let result = match command {
        Commands::Close { mountpoint } => manager.close(mountpoint),
        Commands::Manage => manager.manage(None),
        Commands::Reset { device } => manager.manage(device),
        Commands::Predict { policy } => prediction::predict(&policy),
        Commands::Open { device } => manager.open(device),
        Commands::UpdateSecureBoot { databases, keys } => {
            secure_boot::direct::update(
                &databases,
                &keys,
                Path::new(PENDING_DIRECTORY),
            )
            .map(|_| ())
        }
    };

    // Return with success code if the device is not encrypted,
    // the boot vault is not installed, or no EFI boot device
    // is found, which is expected on legacy systems. When the program is used
    // as a tool, the given disk should have them, so their absence is an
    // error.
    let exit = result.or_else(|error| match error {
        PuavoError::NoBootVault
        | PuavoError::NoPrimaryLuksPartition
        | PuavoError::NoEFIBootDisk(_)
        | PuavoError::NoEFIPartition
            if usage == Usage::Boot =>
        {
            Ok(())
        }
        // Printed to standard error so the cause is visible regardless of
        // the log level.
        error => {
            eprintln!("error: {error}");
            Err(1)
        }
    });

    reboot::reboot_if_requested();

    exit
}

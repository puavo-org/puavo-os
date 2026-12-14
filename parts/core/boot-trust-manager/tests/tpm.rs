use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use serial_test::serial;
use tempfile::NamedTempFile;

use crate::{
    common::{display::TestDisplay, luks, tpm},
    configurators::enrollment::common::enroll_and_tpm_unlock,
};
use boot_trust_manager::{
    devices::boot_vault::{
        BootVault, BootVaultUnlockMethod, MAX_LOCKED_OUT_ATTEMPTS,
    },
    display::UserDisplay,
    error::PuavoError,
    secure_boot::chain::{Device, SystemDevice},
    tpm::{
        clear_dictionary_lockout, is_in_lockout, read_pcrs, read_pcrs_as_string,
    },
};

#[test]
#[serial]
fn test_read_pcrs_matches_tpm2_tools() {
    tpm::reset();

    // Extend PCRs 16 and 23 to get non-zero values
    tpm::extend(
        16,
        "1111111111111111111111111111111111111111111111111111111111111111",
    );
    tpm::extend(
        23,
        "2222222222222222222222222222222222222222222222222222222222222222",
    );

    let result =
        read_pcrs_as_string(&[16, 23]).expect("Failed to read PCR values");

    let pcr16 = tpm::read(16);
    let pcr23 = tpm::read(23);

    assert!(
        result.contains(&pcr16),
        "Expected PCR 16 value {} not in {}",
        pcr16,
        result
    );
    assert!(
        result.contains(&pcr23),
        "Expected PCR 23 value {} not in {}",
        pcr23,
        result
    );
}

#[test]
#[serial]
fn test_read_pcrs_sees_extended_value() {
    tpm::reset();

    let hash =
        "0000000000000000000000000000000000000000000000000000000000000001";
    tpm::extend(16, hash);

    let after = tpm::read(16);
    let result = read_pcrs_as_string(&[16]).expect("Failed to read PCR values");

    assert!(
        result.contains(&after),
        "Extended PCR value {} not in {}",
        after,
        result
    );
}

#[test]
#[serial]
fn test_read_pcrs_empty_list() {
    tpm::reset();

    let result = read_pcrs(&[]).expect("Failed to read empty PCR list");

    assert_eq!(result.len(), 0, "Empty PCR list should return empty result");
}

#[test]
#[serial]
fn test_read_pcrs_invalid_index() {
    tpm::reset();

    let result = read_pcrs(&[32]);

    assert!(
        result.is_err(),
        "Reading invalid PCR index should return an error"
    );

    // Verify the error message mentions the invalid index
    let error = format!("{:?}", result.unwrap_err());
    assert!(
        error.contains("32") || error.to_lowercase().contains("invalid"),
        "Error should mention invalid PCR index, got: {}",
        error
    );
}

#[test]
#[serial]
fn test_read_pcrs_multiple_invalid_indices() {
    tpm::reset();

    // Multiple invalid PCR indices
    let result = read_pcrs(&[30, 31, 32]);

    assert!(
        result.is_err(),
        "Reading multiple invalid PCR indices should return an error"
    );
}

#[test]
#[serial]
fn test_read_pcrs_mixed_valid_invalid() {
    tpm::reset();

    // Mix of valid and invalid PCR indices
    let result = read_pcrs(&[7, 32]);

    assert!(
        result.is_err(),
        "Reading invalid PCR indices should return an error"
    );
}

#[test]
#[serial]
fn test_read_pcrs_sorted_output() {
    tpm::reset();

    // Request PCRs in non-sorted order
    let result = read_pcrs(&[23, 7, 16]).expect("Failed to read PCRs");

    // Verify the output is sorted by index
    let indices: Vec<u32> = result.iter().map(|(index, _)| *index).collect();
    assert_eq!(indices, vec![7, 16, 23], "PCRs should be sorted by index");
}

#[test]
#[serial]
fn test_clear_dictionary_lockout_missing_auth_file() {
    let non_existent_path = "/tmp/nonexistent_lockout_auth_file.txt";

    let result = clear_dictionary_lockout(non_existent_path);

    assert!(
        result.is_ok(),
        "Clearing dictionary lockout should skip and succeed when auth file is missing"
    );
}

#[test]
#[serial]
fn test_dictionary_lockout_and_clear() {
    tpm::reset();
    let images = luks::setup("dictionary_lockout");

    {
        // Enroll with PIN to enable TPM-based PIN unlock
        let (_boot_vault, _primary_manager) =
            enroll_and_tpm_unlock(&images, "simple-enrollment", Some("1234"));
    }

    // Verify TPM is not locked out initially
    assert!(
        !is_in_lockout().expect("Failed to check lockout status"),
        "TPM should not be locked out initially"
    );

    // The clear needs a lockout auth. On a device the installer or the PIN
    // reconfiguration sets it. The enrollment above does not.
    let auth_file = write_temporary_file(TEST_LOCKOUT_AUTH);
    set_lockout_auth(auth_file.path());

    // TPM is configured to allow 8 attempts
    let wrong_passwords: Vec<&str> = (0..9).map(|_| "wrong_password").collect();
    let display: Box<dyn UserDisplay> =
        Box::new(TestDisplay::with_passwords(wrong_passwords.clone()));

    let mut boot_vault = BootVault::default();

    for _ in 0..wrong_passwords.len() {
        let _ = boot_vault.mount(&PathBuf::from(&images.vault), &*display);
    }

    // Verify TPM is now locked out
    assert!(
        is_in_lockout().expect("Failed to check lockout status"),
        "TPM should be locked out after failed attempts"
    );

    // Now test clearing the lockout
    let result = clear_dictionary_lockout(auth_file.path());
    assert!(result.is_ok(), "Clearing lockout should succeed");

    // Verify lockout was cleared
    assert!(
        !is_in_lockout().expect("Failed to check lockout status"),
        "TPM should not be locked out after clearing"
    );
}

#[test]
#[serial]
fn test_clear_dictionary_lockout_skipped_without_lockout_auth() {
    let auth_file = write_temporary_file(TEST_LOCKOUT_AUTH);
    let wrong_auth_file = write_temporary_file(WRONG_LOCKOUT_AUTH);

    // When the TPM has a lockout auth, a clear with a wrong value is
    // attempted and locks the lockout auth out. The right value is then
    // refused too.
    tpm::reset();
    set_lockout_auth(auth_file.path());

    let result = clear_dictionary_lockout(wrong_auth_file.path());
    assert!(result.is_err(), "Clearing with a wrong lockout auth should fail");

    let result = clear_dictionary_lockout(auth_file.path());
    assert!(
        result.is_err(),
        "The lockout auth should be locked out after a wrong value"
    );

    // The test deliberately sets no lockout auth after this reset. Without
    // a lockout auth the same clear is skipped and locks nothing out.
    tpm::reset();

    let result = clear_dictionary_lockout(wrong_auth_file.path());
    assert!(
        result.is_ok(),
        "Clearing should be skipped on a TPM without a lockout auth: {:?}",
        result.err()
    );

    // Setting a lockout auth would fail if the lockout auth were locked out.
    set_lockout_auth(auth_file.path());

    let result = clear_dictionary_lockout(auth_file.path());
    assert!(
        result.is_ok(),
        "The lockout auth should not be locked out: {:?}",
        result.err()
    );
}

/// Lockout auth that the tests give the TPM.
const TEST_LOCKOUT_AUTH: &str = "test-lockout-auth";

/// Lockout auth that differs from the one the tests give the TPM.
const WRONG_LOCKOUT_AUTH: &str = "wrong-lockout-auth";

/// Writes content to a new temporary file.
fn write_temporary_file(content: &str) -> NamedTempFile {
    let file = NamedTempFile::new().expect("Failed to create temporary file");
    fs::write(file.path(), content).expect("Failed to write temporary file");

    file
}

/// Sets the TPM lockout auth to the value in a file.
fn set_lockout_auth(auth_file: &Path) {
    let status = Command::new("tpm2")
        .arg("changeauth")
        .arg("--object-context=lockout")
        .arg(format!("file:{}", auth_file.display()))
        .status()
        .expect("Failed to execute 'tpm2 changeauth'");
    assert!(status.success(), "Command 'tpm2 changeauth' failed");
}

/// Drive the TPM into lockout by mounting with many wrong PINs. A PIN bound
/// token must already be enrolled.
fn drive_into_lockout(images: &luks::TestImages) {
    let wrong_passwords: Vec<&str> = (0..12).map(|_| "wrong-pin").collect();
    let display: Box<dyn UserDisplay> =
        Box::new(TestDisplay::with_passwords(wrong_passwords));

    let mut boot_vault = BootVault::default();
    let _ = boot_vault.mount(&PathBuf::from(&images.vault), &*display);

    assert!(
        is_in_lockout().expect("Failed to check lockout status"),
        "TPM should be locked out after repeated wrong PIN attempts"
    );
}

#[test]
#[serial]
fn recovery_key_unlocks_while_tpm_locked_out() {
    tpm::reset();
    let images = luks::setup("recovery_while_locked_out");

    {
        // Enroll a PIN bound TPM token on both devices.
        let (_boot_vault, _primary_manager) =
            enroll_and_tpm_unlock(&images, "simple-enrollment", Some("1234"));
    }

    drive_into_lockout(&images);

    // With the TPM locked out, the recovery key must still unlock the vault.
    let display: Box<dyn UserDisplay> =
        Box::new(TestDisplay::with_password(luks::RECOVERY_KEY));

    let mut boot_vault = BootVault::default();
    let result = boot_vault.mount(&PathBuf::from(&images.vault), &*display);

    assert!(
        result.is_ok(),
        "Recovery key should unlock while TPM is locked out: {:?}",
        result.err()
    );
    assert!(
        matches!(
            boot_vault.unlock_method(),
            Some(BootVaultUnlockMethod::RecoveryKey)
        ),
        "Expected unlock via recovery key while the TPM is locked out"
    );
}

#[test]
#[serial]
fn unlock_gives_up_after_repeated_attempts_while_locked_out() {
    tpm::reset();
    let images = luks::setup("give_up_when_locked_out");

    {
        // Enroll a PIN bound TPM token on both devices.
        let (_boot_vault, _primary_manager) =
            enroll_and_tpm_unlock(&images, "simple-enrollment", Some("1234"));
    }

    drive_into_lockout(&images);

    let wrong: Vec<&str> = (0..10).map(|_| "still-wrong").collect();
    let recording = TestDisplay::with_passwords(wrong);

    let mut boot_vault = BootVault::default();
    let result = boot_vault.mount(&PathBuf::from(&images.vault), &recording);

    assert!(result.is_err(), "Unlock should fail with only wrong entries");
    assert_eq!(
        recording.recorded_prompts().len(),
        MAX_LOCKED_OUT_ATTEMPTS,
        "Unlock should give up after the locked attempt limit"
    );
}

#[test]
#[serial]
fn existing_register_can_be_read() {
    const SPARE_REGISTER: u32 = 16;

    tpm::reset();
    tpm::extend(
        SPARE_REGISTER,
        "3333333333333333333333333333333333333333333333333333333333333333",
    );

    let read = SystemDevice.read_register(SPARE_REGISTER).unwrap();

    assert_eq!(read, tpm::read(SPARE_REGISTER));
}

#[test]
#[serial]
fn non_existent_register_is_refused() {
    tpm::reset();

    let error = SystemDevice.read_register(u32::MAX).err().unwrap();

    assert!(matches!(error, PuavoError::TpmError(_)), "{error}");
}

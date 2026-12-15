use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use serde_json::{Value, json};
use serial_test::serial;

use crate::common::luks::{self, TestImages, open_image, tpm_token};
use boot_trust_manager::{
    configurators::disk_encryption_info::{report_to, report_unencrypted_to},
    devices::boot_vault::BootVaultResources,
    luks::tokens::LuksTpmTokenManager,
};

fn setup() -> TestImages {
    luks::setup("disk-encryption-info")
}

fn expected_report(
    encrypted: bool,
    tpm_pin_required: bool,
    disk_passphrase_set: bool,
    recovery_bundle_exists: bool,
    secure_boot_db_version: Option<u64>,
    secure_boot_dbx_version: Option<u64>,
) -> Value {
    json!({
        "encrypted": encrypted,
        "tpm_pin_required": tpm_pin_required,
        "disk_passphrase_set": disk_passphrase_set,
        "recovery_bundle_exists": recovery_bundle_exists,
        "secure_boot_db_version": secure_boot_db_version,
        "secure_boot_dbx_version": secure_boot_dbx_version,
    })
}

fn read_report(path: &Path) -> Value {
    serde_json::from_reader(fs::File::open(path).unwrap()).unwrap()
}

fn recovery_bundle_path(images: &TestImages) -> PathBuf {
    Path::new(&images.directory).join("recovery.json")
}

fn report(
    images: &TestImages,
    vault: &mut LuksTpmTokenManager,
    primary: &mut LuksTpmTokenManager,
) -> Value {
    let directory = Path::new(&images.directory);
    let resources = BootVaultResources::new(directory);
    let report_path = directory.join("report.json");
    report_to(
        &resources,
        vault,
        primary,
        &recovery_bundle_path(images),
        &report_path,
    )
    .unwrap();
    read_report(&report_path)
}

#[test]
#[serial]
fn unencrypted_report() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("puavo/report.json");
    report_unencrypted_to(&path).unwrap();
    assert_eq!(
        read_report(&path),
        expected_report(false, false, false, false, None, None),
    );
}

#[test]
#[serial]
fn secure_boot_database_versions() {
    let images = setup();
    let mut vault = open_image(&images.vault);
    let mut primary = open_image(&images.primary);

    let db_path = Path::new(&images.directory).join("db.enrolled.json");
    let dbx_path = Path::new(&images.directory).join("dbx.enrolled.json");

    // Neither database has been enrolled.
    assert_eq!(
        report(&images, &mut vault, &mut primary),
        expected_report(true, false, false, false, None, None),
    );

    // Only db has been enrolled.
    fs::write(&db_path, r#"{"digest":"test-db","built":20261214093000}"#)
        .unwrap();
    assert_eq!(
        report(&images, &mut vault, &mut primary),
        expected_report(true, false, false, false, Some(20261214093000), None),
    );

    // Both databases have been enrolled, with different versions.
    fs::write(&dbx_path, r#"{"digest":"test-dbx","built":20261212081500}"#)
        .unwrap();
    assert_eq!(
        report(&images, &mut vault, &mut primary),
        expected_report(
            true,
            false,
            false,
            false,
            Some(20261214093000),
            Some(20261212081500),
        ),
    );

    // Only dbx remains.
    fs::remove_file(&db_path).unwrap();
    assert_eq!(
        report(&images, &mut vault, &mut primary),
        expected_report(true, false, false, false, None, Some(20261212081500)),
    );
}

#[test]
#[serial]
fn secure_boot_database_version_update() {
    let images = setup();
    let mut vault = open_image(&images.vault);
    let mut primary = open_image(&images.primary);
    let path = Path::new(&images.directory).join("db.enrolled.json");

    fs::write(&path, r#"{"digest":"old-db","built":20261214093000}"#).unwrap();
    assert_eq!(
        report(&images, &mut vault, &mut primary),
        expected_report(true, false, false, false, Some(20261214093000), None),
    );

    fs::write(&path, r#"{"digest":"new-db","built":20261215093000}"#).unwrap();
    assert_eq!(
        report(&images, &mut vault, &mut primary),
        expected_report(true, false, false, false, Some(20261215093000), None),
    );
}

#[test]
#[serial]
fn malformed_secure_boot_database_record() {
    let images = setup();
    let mut vault = open_image(&images.vault);
    let mut primary = open_image(&images.primary);
    let db_path = Path::new(&images.directory).join("db.enrolled.json");
    let dbx_path = Path::new(&images.directory).join("dbx.enrolled.json");

    fs::write(&dbx_path, r#"{"digest":"test-dbx","built":20261212081500}"#)
        .unwrap();

    for malformed in [
        "",
        "not JSON",
        "{}",
        r#"{"digest":"test-db"}"#,
        r#"{"digest":"test-db","built":"invalid"}"#,
        r#"{"digest":"test-db","built":-1}"#,
    ] {
        fs::write(&db_path, malformed).unwrap();
        assert_eq!(
            report(&images, &mut vault, &mut primary),
            expected_report(
                true,
                false,
                false,
                false,
                None,
                Some(20261212081500),
            ),
            "Unexpected report for malformed record: {malformed:?}",
        );
    }
}

#[test]
#[serial]
fn disk_passphrase_is_detected_on_primary_partition() {
    let images = setup();
    // An additional vault passphrase must not affect the disk flag.
    images.add_passphrase(&images.vault);
    let mut vault = open_image(&images.vault);
    {
        let mut primary = open_image(&images.primary);
        assert_eq!(
            report(&images, &mut vault, &mut primary),
            expected_report(true, false, false, false, None, None),
        );
    }

    images.add_passphrase(&images.primary);
    {
        // Reopening the primary manager simulates the next boot.
        let mut primary = open_image(&images.primary);
        assert_eq!(
            report(&images, &mut vault, &mut primary),
            expected_report(true, false, true, false, None, None),
        );
    }

    images.remove_passphrase(&images.primary);
    let mut primary = open_image(&images.primary);
    assert_eq!(
        report(&images, &mut vault, &mut primary),
        expected_report(true, false, false, false, None, None),
    );
}

#[test]
#[serial]
fn recovery_bundle_presence() {
    let images = setup();
    let mut vault = open_image(&images.vault);
    let mut primary = open_image(&images.primary);
    let path = recovery_bundle_path(&images);

    assert_eq!(
        report(&images, &mut vault, &mut primary),
        expected_report(true, false, false, false, None, None),
    );
    fs::write(&path, b"{}").unwrap();
    assert_eq!(
        report(&images, &mut vault, &mut primary),
        expected_report(true, false, false, true, None, None),
    );
    fs::remove_file(&path).unwrap();
    assert_eq!(
        report(&images, &mut vault, &mut primary),
        expected_report(true, false, false, false, None, None),
    );
}

#[test]
#[serial]
fn tpm_pin_requirement() {
    let images = setup();
    let assert_pin = |pin| {
        let mut vault = open_image(&images.vault);
        let mut primary = open_image(&images.primary);
        assert_eq!(
            report(&images, &mut vault, &mut primary),
            expected_report(true, pin, false, false, None, None),
        );
    };

    assert_pin(false); // No tokens.
    images.import_token(
        7,
        json!({
            "type": "puavo-test",
            "keyslots": ["0"],
            "tpm2-pin": true,
        }),
        false,
    );
    assert_pin(false); // Unrelated tokens are ignored.

    images.import_token(0, tpm_token(Some(true)), false);
    assert_pin(true);
    images.import_token(1, tpm_token(Some(true)), false);
    assert_pin(true); // All TPM tokens require a PIN.
    images.import_token(1, tpm_token(Some(false)), true);
    assert_pin(false); // A PIN-less token is sufficient.
    images.import_token(1, tpm_token(None), true);
    assert_pin(false); // A missing PIN field defaults to false.
    images.import_token(0, tpm_token(Some(false)), true);
    assert_pin(false);
}

#[test]
#[serial]
fn reloads_tpm_metadata() {
    let images = setup();
    let mut vault = open_image(&images.vault);
    let mut primary = open_image(&images.primary);

    assert_eq!(
        report(&images, &mut vault, &mut primary),
        expected_report(true, false, false, false, None, None),
    );
    // Change the header externally while retaining the original manager,
    // as happens during systemd-cryptenroll.
    images.import_token(0, tpm_token(Some(true)), false);
    assert_eq!(
        report(&images, &mut vault, &mut primary),
        expected_report(true, true, false, false, None, None),
    );
    images.import_token(0, tpm_token(Some(false)), true);
    assert_eq!(
        report(&images, &mut vault, &mut primary),
        expected_report(true, false, false, false, None, None),
    );
    images.remove_token(0);
    assert_eq!(
        report(&images, &mut vault, &mut primary),
        expected_report(true, false, false, false, None, None),
    );
}

#[test]
#[serial]
fn replaces_existing_report() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("report.json");
    let old_report = expected_report(true, true, true, true, None, None);
    fs::write(&path, serde_json::to_vec(&old_report).unwrap()).unwrap();
    let old_file = fs::File::open(&path).unwrap();

    report_unencrypted_to(&path).unwrap();
    assert_eq!(
        read_report(&path),
        expected_report(false, false, false, false, None, None),
    );

    // A reader holding the previous inode must still see the old report.
    // This distinguishes atomic replacement from truncation and rewriting.
    let old_contents: Value = serde_json::from_reader(old_file).unwrap();
    assert_eq!(old_contents, old_report);
}

#[test]
#[serial]
fn report_permissions() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("report.json");
    report_unencrypted_to(&path).unwrap();
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );

    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    report_unencrypted_to(&path).unwrap();
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

#[test]
#[serial]
fn report_write_failure() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("not-a-directory");
    fs::write(&path, b"regular file").unwrap();
    // This fails even when the tests run as root.
    assert!(report_unencrypted_to(&path.join("report.json")).is_err());
}

use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use serde_json::{Value, json};
use serial_test::serial;

use boot_trust_manager::{
    configurators::disk_encryption_info::{report_to, report_unencrypted_to},
    luks::tokens::LuksTpmTokenManager,
};

// Only disposable files are used. No mappings, mounts or TPM operations
// are needed to inspect LUKS2 metadata.
const IMAGE_SIZE: u64 = 32 * 1024 * 1024;

fn cryptsetup(command: &mut Command) {
    let output = command.stdin(Stdio::null()).output().unwrap();
    assert!(
        output.status.success(),
        "{command:?} failed: {}",
        String::from_utf8_lossy(&output.stderr),
    );
}

fn format_image(path: &Path, key: &Path) {
    fs::File::create(path).unwrap().set_len(IMAGE_SIZE).unwrap();
    // Use a low PBKDF cost only for these disposable test images.
    cryptsetup(
        Command::new("cryptsetup")
            .args([
                "luksFormat",
                "--type",
                "luks2",
                "--batch-mode",
                "--pbkdf",
                "pbkdf2",
                "--pbkdf-force-iterations",
                "1000",
                "--key-file",
            ])
            .arg(key)
            .arg(path),
    );
}

fn open_image(path: &Path) -> LuksTpmTokenManager {
    LuksTpmTokenManager::from_device_path(path.to_str().unwrap().to_string())
        .unwrap()
}

fn expected_report(
    encrypted: bool,
    tpm_pin_required: bool,
    disk_passphrase_set: bool,
    recovery_bundle_exists: bool,
) -> Value {
    json!({
        "encrypted": encrypted,
        "tpm_pin_required": tpm_pin_required,
        "disk_passphrase_set": disk_passphrase_set,
        "recovery_bundle_exists": recovery_bundle_exists,
    })
}

fn read_report(path: &Path) -> Value {
    serde_json::from_reader(fs::File::open(path).unwrap()).unwrap()
}

struct TestImages {
    directory: tempfile::TempDir,
    vault: PathBuf,
    primary: PathBuf,
}

impl TestImages {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let key = directory.path().join("recovery.key");
        let additional_key = directory.path().join("additional.key");
        fs::write(&key, b"test-recovery-key").unwrap();
        fs::write(&additional_key, b"test-separate-passphrase").unwrap();
        let vault = directory.path().join("vault.img");
        let primary = directory.path().join("primary.img");
        format_image(&vault, &key);
        format_image(&primary, &key);
        Self { directory, vault, primary }
    }

    fn add_passphrase(&self, image: &Path) {
        cryptsetup(
            Command::new("cryptsetup")
                .args([
                    "luksAddKey",
                    "--batch-mode",
                    "--pbkdf",
                    "pbkdf2",
                    "--pbkdf-force-iterations",
                    "1000",
                    "--key-file",
                ])
                .arg(self.directory.path().join("recovery.key"))
                .arg(image)
                .arg(self.directory.path().join("additional.key")),
        );
    }

    fn remove_passphrase(&self, image: &Path) {
        cryptsetup(
            Command::new("cryptsetup")
                .args(["luksRemoveKey", "--batch-mode"])
                .arg(image)
                .arg(self.directory.path().join("additional.key")),
        );
    }

    fn import_token(&self, id: u32, token: Value, replace: bool) {
        let path = self.directory.path().join("token.json");
        fs::write(&path, serde_json::to_vec(&token).unwrap()).unwrap();

        // These are synthetic token records, not usable TPM enrollments.
        // Disable the external plugin when importing the fixture metadata.
        let mut command = Command::new("cryptsetup");
        command.args([
            "token",
            "import",
            "--disable-external-tokens",
            "--token-id",
        ]);
        command.arg(id.to_string()).arg("--json-file").arg(path);
        if replace {
            command.arg("--token-replace");
        }
        cryptsetup(command.arg(&self.vault));
    }

    fn remove_token(&self, id: u32) {
        cryptsetup(
            Command::new("cryptsetup")
                .args(["token", "remove", "--token-id"])
                .arg(id.to_string())
                .arg(&self.vault),
        );
    }

    fn recovery_bundle_path(&self) -> PathBuf {
        self.directory.path().join("recovery.json")
    }

    fn report(
        &self,
        vault: &mut LuksTpmTokenManager,
        primary: &mut LuksTpmTokenManager,
    ) -> Value {
        let report_path = self.directory.path().join("report.json");
        report_to(vault, primary, &self.recovery_bundle_path(), &report_path)
            .unwrap();
        read_report(&report_path)
    }
}

fn tpm_token(pin: Option<bool>) -> Value {
    let mut token = json!({
        "type": "systemd-tpm2",
        "keyslots": ["0"],
    });
    if let Some(pin) = pin {
        token["tpm2-pin"] = json!(pin);
    }
    token
}

#[test]
#[serial]
fn unencrypted_report() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("puavo/report.json");
    report_unencrypted_to(&path).unwrap();
    assert_eq!(read_report(&path), expected_report(false, false, false, false));
}

#[test]
#[serial]
fn disk_passphrase_is_detected_on_primary_partition() {
    let images = TestImages::new();
    // An additional vault passphrase must not affect the disk flag.
    images.add_passphrase(&images.vault);
    let mut vault = open_image(&images.vault);
    {
        let mut primary = open_image(&images.primary);
        assert_eq!(
            images.report(&mut vault, &mut primary),
            expected_report(true, false, false, false),
        );
    }

    images.add_passphrase(&images.primary);
    {
        // Reopening the primary manager simulates the next boot.
        let mut primary = open_image(&images.primary);
        assert_eq!(
            images.report(&mut vault, &mut primary),
            expected_report(true, false, true, false),
        );
    }

    images.remove_passphrase(&images.primary);
    let mut primary = open_image(&images.primary);
    assert_eq!(
        images.report(&mut vault, &mut primary),
        expected_report(true, false, false, false),
    );
}

#[test]
#[serial]
fn recovery_bundle_presence() {
    let images = TestImages::new();
    let mut vault = open_image(&images.vault);
    let mut primary = open_image(&images.primary);
    let path = images.recovery_bundle_path();

    assert_eq!(
        images.report(&mut vault, &mut primary),
        expected_report(true, false, false, false),
    );
    fs::write(&path, b"{}").unwrap();
    assert_eq!(
        images.report(&mut vault, &mut primary),
        expected_report(true, false, false, true),
    );
    fs::remove_file(&path).unwrap();
    assert_eq!(
        images.report(&mut vault, &mut primary),
        expected_report(true, false, false, false),
    );
}

#[test]
#[serial]
fn tpm_pin_requirement() {
    let images = TestImages::new();
    let assert_pin = |pin| {
        let mut vault = open_image(&images.vault);
        let mut primary = open_image(&images.primary);
        assert_eq!(
            images.report(&mut vault, &mut primary),
            expected_report(true, pin, false, false),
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
    let images = TestImages::new();
    let mut vault = open_image(&images.vault);
    let mut primary = open_image(&images.primary);

    assert_eq!(
        images.report(&mut vault, &mut primary),
        expected_report(true, false, false, false),
    );
    // Change the header externally while retaining the original manager,
    // as happens during systemd-cryptenroll.
    images.import_token(0, tpm_token(Some(true)), false);
    assert_eq!(
        images.report(&mut vault, &mut primary),
        expected_report(true, true, false, false),
    );
    images.import_token(0, tpm_token(Some(false)), true);
    assert_eq!(
        images.report(&mut vault, &mut primary),
        expected_report(true, false, false, false),
    );
    images.remove_token(0);
    assert_eq!(
        images.report(&mut vault, &mut primary),
        expected_report(true, false, false, false),
    );
}

#[test]
#[serial]
fn replaces_existing_report() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("report.json");
    let old_report = expected_report(true, true, true, true);
    fs::write(&path, serde_json::to_vec(&old_report).unwrap()).unwrap();
    let old_file = fs::File::open(&path).unwrap();

    report_unencrypted_to(&path).unwrap();
    assert_eq!(read_report(&path), expected_report(false, false, false, false));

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

    // Also check a failure when persisting the temporary file.
    let target = directory.path().join("target-directory");
    fs::create_dir(&target).unwrap();
    assert!(report_unencrypted_to(&target).is_err());
}

#[test]
#[serial]
fn recovery_bundle_access_failure() {
    let images = TestImages::new();
    let mut vault = open_image(&images.vault);
    let mut primary = open_image(&images.primary);
    let path = images.recovery_bundle_path();
    // A symlink loop produces ELOOP even when running as root.
    symlink("recovery.json", &path).unwrap();
    let report_path = images.directory.path().join("report.json");
    assert!(report_to(&mut vault, &mut primary, &path, &report_path).is_err());
    assert!(!report_path.exists());
}

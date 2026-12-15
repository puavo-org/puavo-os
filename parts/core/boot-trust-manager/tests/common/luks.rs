use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

use crate::common::{TEST_ROOT, script};
use boot_trust_manager::luks::tokens::LuksTpmTokenManager;

pub const RECOVERY_KEY: &str = "test-key-12345";

#[allow(dead_code)]
pub struct TestImages {
    pub directory: String,
    pub vault: String,
    pub primary: String,
}

impl TestImages {
    fn new(directory: &str) -> Self {
        Self {
            directory: directory.to_string(),
            vault: format!("{}/vault.img", directory),
            primary: format!("{}/primary.img", directory),
        }
    }

    pub fn add_passphrase(&self, image: &str) {
        let directory = Path::new(&self.directory);
        let key = directory.join("recovery.key");
        let additional_key = directory.join("additional.key");
        fs::write(&key, RECOVERY_KEY).unwrap();
        fs::write(&additional_key, b"test-separate-passphrase").unwrap();

        run(Command::new("cryptsetup")
            .args([
                "luksAddKey",
                "--batch-mode",
                "--pbkdf",
                "pbkdf2",
                "--pbkdf-force-iterations",
                "1000",
                "--key-file",
            ])
            .arg(key)
            .arg(image)
            .arg(additional_key));
    }

    pub fn remove_passphrase(&self, image: &str) {
        run(Command::new("cryptsetup")
            .args(["luksRemoveKey", "--batch-mode"])
            .arg(image)
            .arg(Path::new(&self.directory).join("additional.key")));
    }

    pub fn import_token(&self, id: u32, token: Value, replace: bool) {
        let path = Path::new(&self.directory).join("token.json");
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
        run(command.arg(&self.vault));
    }

    pub fn remove_token(&self, id: u32) {
        run(Command::new("cryptsetup")
            .args(["token", "remove", "--token-id"])
            .arg(id.to_string())
            .arg(&self.vault));
    }
}

fn run(command: &mut Command) {
    let output = command.stdin(Stdio::null()).output().unwrap();
    assert!(
        output.status.success(),
        "{command:?} failed: {}",
        String::from_utf8_lossy(&output.stderr),
    );
}

/// Open LUKS metadata directly from an image, without a loop mapping.
pub fn open_image(path: &str) -> LuksTpmTokenManager {
    LuksTpmTokenManager::from_device_path(path.to_string())
        .expect("Failed to open LUKS image")
}

pub fn tpm_token(pin: Option<bool>) -> Value {
    let mut token = json!({
        "type": "systemd-tpm2",
        "keyslots": ["0"],
    });
    if let Some(pin) = pin {
        token["tpm2-pin"] = json!(pin);
    }
    token
}

fn base_directory() -> String {
    format!("{}/base", TEST_ROOT)
}

/// Ensure base images exist, creating them if needed.
fn ensure_base_images() {
    let base_vault = format!("{}/vault.img", base_directory());
    if fs::metadata(&base_vault).is_ok() {
        return;
    }

    fs::create_dir_all(base_directory())
        .expect("Failed to create base directory");

    let status = Command::new(script("luks.sh"))
        .arg(base_directory())
        .arg(RECOVERY_KEY)
        .status()
        .expect("Failed to execute setup script");
    assert!(status.success(), "LUKS base image setup failed");
}

/// Create test images by copying from base images.
pub fn setup(test_name: &str) -> TestImages {
    reset();
    ensure_base_images();

    let directory = format!("{}/{}", TEST_ROOT, test_name);
    let _ = fs::remove_dir_all(&directory);
    fs::create_dir_all(&directory).expect("Failed to create test directory");

    fs::copy(
        format!("{}/vault.img", base_directory()),
        format!("{}/vault.img", directory),
    )
    .expect("Failed to copy vault image");
    fs::copy(
        format!("{}/primary.img", base_directory()),
        format!("{}/primary.img", directory),
    )
    .expect("Failed to copy primary image");

    TestImages::new(directory.as_str())
}

/// Close any open test LUKS devices and detach loop devices.
pub fn reset() {
    println!("Resetting LUKS state...");

    fn quiet(command: &mut Command) -> &mut Command {
        command.stdout(Stdio::null()).stderr(Stdio::null())
    }

    let _ = quiet(&mut Command::new("umount"))
        .arg("/run/puavo/boot-vault")
        .status();
    let _ = quiet(&mut Command::new("cryptsetup"))
        .args(["close", "puavo-boot-vault"])
        .status();
    let _ = quiet(&mut Command::new("cryptsetup"))
        .args(["close", "vault"])
        .status();
    let _ = quiet(&mut Command::new("losetup")).arg("-D").status();
}

/// Remove the entire test root directory.
pub fn clean_all() {
    reset();
    println!("Removing the test root directory...");
    let _ = fs::remove_dir_all(TEST_ROOT);
}

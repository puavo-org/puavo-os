//! Pictures of every view in each language, drawn in memory as the device
//! draws them, with an index of the state of each view. Run from the
//! workspace with
//!
//! ```text
//! RECOVERY_VIEWS_DIRECTORY=<directory> \
//! RECOVERY_SUPPORT_ADDRESSES=<the support addresses> \
//! cargo test -- --ignored every_view_is_drawn
//! ```
//!
//! Each view becomes a PPM file, numbered in the order of the flow, in a
//! directory of its language. The
//! interface builds it as a test of its presenter, which reaches the screens
//! without a device.

use std::fs;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use flow::{CodeRefusal, FirmwareSetupAction, Notice, Problem, View};
use services::disk::{
    DevicePartition, FirmwareReadiness, LogExportFailure, RepairFailure,
};
use services::network::{NetworkFailure, Security, WirelessNetwork};
use services::recovery_service::{QueuePlace, RecoveryFailure};
use services::support::support_addresses;
use slint::platform::software_renderer::{
    MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType,
};
use slint::platform::{Platform, WindowAdapter};
use slint::{ComponentHandle, PhysicalSize};

use super::screen::{Screen, screen_of_view};
use super::show_screen;
use crate::{RecoveryWindow, ViewState};

/// The screen of the virtual machines of the end test.
const WIDTH: usize = 1280;
const HEIGHT: usize = 800;
/// Keeps the drawn pointer off the screen.
const POINTER_AWAY: f32 = -100.0;
const VIEWS_DIRECTORY: &str = "RECOVERY_VIEWS_DIRECTORY";
const INDEX: &str = "index.md";
/// The languages, by the directory of their translation. English has the
/// empty name.
const LANGUAGES: [(&str, &str); 4] =
    [("en", ""), ("fi", "fi"), ("sv", "sv"), ("de", "de")];
const SERIAL_NUMBER: &str = "PF3ABC12";
const SERVICE_ADDRESS: &str = "https://example.org";
/// A failure the boot trust manager reports in its own words.
const MANAGER_ERROR: &str = "Failed to unlock device";

/// Gives Slint one window that draws into memory.
struct MemoryPlatform {
    window: Rc<MinimalSoftwareWindow>,
    start: Instant,
}

impl Platform for MemoryPlatform {
    fn create_window_adapter(
        &self,
    ) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.window.clone())
    }

    fn duration_since_start(&self) -> Duration {
        self.start.elapsed()
    }
}

/// A view, the progress the phases view shows, and the name of its picture
/// after its number.
struct NamedView {
    name: &'static str,
    view: View,
    progress: Option<(Problem, usize)>,
}

fn named(name: &'static str, view: View) -> NamedView {
    NamedView { name, view, progress: None }
}

fn phases(name: &'static str, problem: Problem, phase: usize) -> NamedView {
    NamedView { name, view: View::Phases, progress: Some((problem, phase)) }
}

fn wireless_network(name: &str, security: Security) -> WirelessNetwork {
    WirelessNetwork {
        name: name.into(),
        access_point_address: "AA:BB:CC:DD:EE:FF".into(),
        signal: 70,
        security,
    }
}

fn queued(position: u32) -> View {
    View::WaitingForKey { queue: Some(QueuePlace { position }) }
}

fn code_entry(refusal: Option<CodeRefusal>) -> View {
    View::EnterCode { serial_number: SERIAL_NUMBER.into(), refusal }
}

fn partition(device: &str, serial_number: &str, disk: &str) -> DevicePartition {
    DevicePartition {
        device: device.into(),
        serial_number: serial_number.into(),
        disk: disk.into(),
    }
}

fn firmware_setup(readiness: FirmwareReadiness) -> View {
    let mut actions = vec![FirmwareSetupAction::OpenFirmwareSetup];
    // The pictures assume a firmware that takes the request to clear the
    // TPM, so the request is offered whenever the TPM needs clearing.
    if readiness != FirmwareReadiness::KeysNotCleared {
        actions.push(FirmwareSetupAction::RequestTpmClear);
    }
    actions.push(FirmwareSetupAction::Back);
    View::FirmwareSetup { readiness, actions }
}

/// Every view, in the order of the flow.
fn every_view() -> Vec<NamedView> {
    let notice = |name, notice| named(name, View::Notice(notice));
    let service_failure = |name, failure| {
        named(name, View::Notice(Notice::RecoveryFailed(failure)))
    };
    let network_failure = |name, failure| {
        named(name, View::Notice(Notice::ConnectFailed(failure)))
    };
    vec![
        named("starting", View::FindingSavedRequest),
        named(
            "disk-choice",
            View::ChoosePartition {
                partitions: vec![
                    partition(
                        "/dev/nvme0n1p1",
                        SERIAL_NUMBER,
                        "SAMSUNG MZVL2512HCJQ, 512 GB, nvme0n1",
                    ),
                    partition(
                        "/dev/sda1",
                        "5CG1234XYZ",
                        "SanDisk Ultra, 32 GB, sda",
                    ),
                ],
            },
        ),
        notice("disk-none", Notice::NoDevicePartition),
        named("start", View::Start),
        phases("phases-full-reset", Problem::FullReset, 0),
        phases("phases-forgotten-pin", Problem::ForgottenPin, 0),
        phases("phases-kernel-command-line", Problem::CommandLine, 0),
        named("firmware-checking", View::CheckingFirmware),
        phases("firmware-ready", Problem::FullReset, 1),
        named(
            "firmware-keys-not-cleared",
            firmware_setup(FirmwareReadiness::KeysNotCleared),
        ),
        named(
            "firmware-tpm-not-cleared",
            firmware_setup(FirmwareReadiness::TpmNotCleared),
        ),
        named(
            "firmware-nothing-cleared",
            firmware_setup(FirmwareReadiness::NothingCleared),
        ),
        notice(
            "firmware-tpm-clear-failed",
            Notice::RepairFailed(RepairFailure::Failed(
                "failed to request a TPM clear: exit status: 1".into(),
            )),
        ),
        named("network-checking-wired", View::CheckingConnection),
        named(
            "network-scanning",
            View::Networks { networks: Vec::new(), scanning: true },
        ),
        named(
            "network-none-found",
            View::Networks { networks: Vec::new(), scanning: false },
        ),
        named(
            "network-list",
            View::Networks {
                networks: vec![
                    wireless_network("School", Security::Personal),
                    wireless_network("Guests", Security::Open),
                    wireless_network("Staff", Security::Enterprise),
                ],
                scanning: false,
            },
        ),
        named(
            "network-passphrase",
            View::Passphrase {
                network: wireless_network("School", Security::Personal),
            },
        ),
        named(
            "network-connecting",
            View::Connecting { network_name: "School".into() },
        ),
        network_failure("network-refused", NetworkFailure::Refused),
        network_failure("network-no-answer", NetworkFailure::NoAnswer),
        network_failure("network-failed", NetworkFailure::Failed),
        notice("network-scan-failed", Notice::ScanFailed),
        notice(
            "network-enterprise-not-supported",
            Notice::EnterpriseNotSupported,
        ),
        phases("phases-network-done", Problem::ForgottenPin, 1),
        named(
            "service",
            View::Service {
                address: SERVICE_ADDRESS.into(),
                address_failure: None,
                plain_http: false,
                warning_accepted: false,
            },
        ),
        named(
            "service-plain-http",
            View::Service {
                address: SERVICE_ADDRESS.into(),
                address_failure: None,
                plain_http: true,
                warning_accepted: false,
            },
        ),
        named("code-contacting", View::Requesting),
        named("code-entry", code_entry(None)),
        named("code-malformed", code_entry(Some(CodeRefusal::Malformed))),
        named("code-not-accepted", code_entry(Some(CodeRefusal::NotAccepted))),
        named("code-in-use", code_entry(Some(CodeRefusal::InUse))),
        named("code-ended", code_entry(Some(CodeRefusal::Ended))),
        named(
            "code-not-answered",
            code_entry(Some(CodeRefusal::Failed(RecoveryFailure::Unreachable))),
        ),
        named("code-waiting", View::WaitingForCode),
        named("queue-joined", View::WaitingForKey { queue: None }),
        named("queue-next", queued(1)),
        named("queue-place", queued(3)),
        service_failure("service-no-bundle", RecoveryFailure::NoBundle),
        service_failure("service-unreachable", RecoveryFailure::Unreachable),
        service_failure("service-untrusted", RecoveryFailure::Untrusted),
        service_failure("service-recovery-ended", RecoveryFailure::Ended),
        service_failure(
            "service-device-refused",
            RecoveryFailure::DeviceRefused,
        ),
        service_failure("service-not-cancelled", RecoveryFailure::NotCancelled),
        service_failure(
            "service-key-service-failed",
            RecoveryFailure::KeyServiceFailed,
        ),
        service_failure("service-failed", RecoveryFailure::Failed),
        phases("phases-code-done", Problem::ForgottenPin, 2),
        named("repairing", View::Repairing),
        notice("finished", Notice::Finished),
        notice(
            "repair-failed-manager-error",
            Notice::RepairFailed(RepairFailure::Failed(MANAGER_ERROR.into())),
        ),
        notice("repair-no-key", Notice::RepairFailed(RepairFailure::NoKey)),
        notice(
            "repair-secure-boot-disabled",
            Notice::RepairFailed(RepairFailure::SecureBootDisabled),
        ),
        notice(
            "repair-tpm-not-working",
            Notice::RepairFailed(RepairFailure::TpmNotWorking),
        ),
        notice("kernel-command-line-not-available", Notice::StepNotAvailable),
        named("log-saving", View::SavingLog),
        notice(
            "log-saved",
            Notice::LogSaved { disk: "SanDisk Ultra, 16 GB, sdb".into() },
        ),
        notice(
            "log-no-usb-stick",
            Notice::LogNotSaved(LogExportFailure::NoUsbStick),
        ),
        notice("log-not-saved", Notice::LogNotSaved(LogExportFailure::Failed)),
    ]
}

/// The state a picture shows, for the index. The texts are in the
/// pictures.
fn describe(name: &str, screen: &Screen) -> String {
    format!(
        "## {name}.png\n\n- View: {:?}\n- Content: {:?}\n\n",
        screen.kind, screen.content
    )
}

fn write_picture(
    path: &Path,
    pixels: &[PremultipliedRgbaColor],
) -> std::io::Result<()> {
    let mut picture = format!("P6\n{WIDTH} {HEIGHT}\n255\n").into_bytes();
    for pixel in pixels {
        picture.extend([pixel.red, pixel.green, pixel.blue]);
    }
    fs::write(path, picture)
}

#[test]
#[ignore = "writes a picture of every view into RECOVERY_VIEWS_DIRECTORY"]
fn every_view_is_drawn() {
    let directory = std::env::var(VIEWS_DIRECTORY).expect(
        "RECOVERY_VIEWS_DIRECTORY specifies the directory of the pictures",
    );
    fs::create_dir_all(&directory).unwrap();

    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    window.set_size(PhysicalSize::new(WIDTH as u32, HEIGHT as u32));
    slint::platform::set_platform(Box::new(MemoryPlatform {
        window: window.clone(),
        start: Instant::now(),
    }))
    .unwrap();

    let interface = RecoveryWindow::new().unwrap();
    let state = interface.global::<ViewState>();
    state.set_support(support_addresses().join(" ").into());
    interface.set_pointer_x(POINTER_AWAY);
    interface.set_pointer_y(POINTER_AWAY);
    interface.show().unwrap();

    let mut pixels = vec![PremultipliedRgbaColor::default(); WIDTH * HEIGHT];
    for (language, translation) in LANGUAGES {
        slint::select_bundled_translation(translation).unwrap();
        let language_directory = Path::new(&directory).join(language);
        fs::create_dir_all(&language_directory).unwrap();
        let mut index = format!(
            "# The views of the recovery interface\n\n\
             Drawn in the language {language} by the test \
             every_view_is_drawn.\n\n"
        );
        for (index_in_flow, named_view) in every_view().iter().enumerate() {
            let name = format!("{:02}-{}", index_in_flow + 1, named_view.name);
            let screen = screen_of_view(&named_view.view, named_view.progress);
            index.push_str(&describe(&name, &screen));
            show_screen(&interface, screen);

            slint::platform::update_timers_and_animations();
            window.request_redraw();
            window.draw_if_needed(|renderer| {
                renderer.render(&mut pixels, WIDTH);
            });
            let path = language_directory.join(format!("{name}.ppm"));
            write_picture(&path, &pixels).unwrap();
        }
        fs::write(language_directory.join(INDEX), index).unwrap();
    }
}

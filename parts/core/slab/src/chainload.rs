//! Loading and handing off to the next stage. The next stage is read, its
//! version checked against the revocation list, then the exact bytes that were
//! checked are loaded and started.

use crate::debug;
use crate::pe;
use crate::revocations::{self, VERSION_SECTION_NAME};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::ptr;
use uefi::boot::{
    self, LoadImageSource, OpenProtocolAttributes, OpenProtocolParams,
};
use uefi::fs::{FileSystem, Path};
use uefi::proto::device_path::build::DevicePathBuilder;
use uefi::proto::device_path::build::media::FilePath;
use uefi::proto::device_path::media::FilePath as FilePathNode;
use uefi::proto::loaded_image::LoadedImage;
use uefi::proto::network::IpAddress;
use uefi::proto::network::pxe::{self, DhcpV4Packet};
use uefi::{CStr8, CStr16, CString16, Handle, Status, cstr8, cstr16};
use uefi_raw::Boolean;
use uefi_raw::protocol::loaded_image::LoadedImageProtocol;
use uefi_raw::protocol::network::pxe::{
    PxeBaseCodeProtocol, PxeBaseCodeTftpOpcode,
};

// The paths of the next stage on the partition and on the server.
include!(concat!(env!("OUT_DIR"), "/paths.rs"));

/// Largest next stage accepted, since the server decides the size.
const NEXT_STAGE_SIZE_LIMIT: usize = 64 * 1024 * 1024;
/// Block size asked for when reading from a server. Many servers report the
/// size of a file only when the client also asks for a block size.
const NEXT_STAGE_BLOCK_SIZE: usize = 1468;

/// A bootable image and the path it was read from.
pub struct BootableImage {
    pub image: Vec<u8>,
    path: CString16,
}

/// Reads the next stage from partition or network.
/// Returns `None` when it is absent or unreadable.
pub fn read() -> Option<BootableImage> {
    match device() {
        Some(device) if is_network(device) => read_from_server(device),
        _ => read_from_partition(),
    }
}

/// Reads the next stage from the partition. A next stage that the load
/// options specify is read when it is there, and the default one otherwise.
fn read_from_partition() -> Option<BootableImage> {
    let file_system = boot::get_image_file_system(boot::image_handle()).ok()?;
    let mut file_system = FileSystem::new(file_system);

    if let Some(path) = path_from_load_options() {
        match file_system.read(Path::new(&path)) {
            Ok(image) => {
                debug!("read next stage {path} specified by the load options");
                return Some(BootableImage { image, path });
            }
            Err(error) => debug!(
                "failed to read next stage {path} specified by the load options, reading the default: {error:?}"
            ),
        }
    }

    let image = file_system.read(Path::new(NEXT_STAGE_PATH)).ok()?;
    Some(BootableImage { image, path: NEXT_STAGE_PATH.into() })
}

/// Returns the path of the file that the load options of this image specify.
/// The path is read relative to the directory this image was loaded from.
/// Other directories are not supported.
fn path_from_load_options() -> Option<CString16> {
    let loaded_image =
        boot::open_protocol_exclusive::<LoadedImage>(boot::image_handle())
            .ok()?;

    let Some(options) = loaded_image.load_options_as_bytes() else {
        debug!("no load options");
        return None;
    };
    debug!("load options: {}", debug::hex(options));

    // The name ends at the first null. Firmware may append data of its own
    // after it, and a boot entry may store the name without a null.
    let options: Vec<u16> = options
        .chunks_exact(size_of::<u16>())
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .take_while(|unit| *unit != 0)
        .collect();
    let Ok(options) = String::from_utf16(&options) else {
        debug!("load options are not valid UTF-16 text");
        return None;
    };

    // The load options may give the name with a leading separator.
    let name = options.strip_prefix('\\').unwrap_or(&options);

    // The directory this image was loaded from.
    let Some(image_path) = loaded_image.file_path() else {
        debug!("firmware does not provide a path for the current image");
        return None;
    };
    let file_path_node: &FilePathNode =
        image_path.node_iter().last()?.try_into().ok()?;
    let image_path =
        CString16::try_from(&file_path_node.path_name()).ok()?.to_string();
    let Some((directory, _)) = image_path.rsplit_once('\\') else {
        debug!("image path {image_path} does not contain a directory");
        return None;
    };

    CString16::try_from(format!("{directory}\\{name}").as_str()).ok()
}

/// Reads the next stage from the server.
fn read_from_server(device: Handle) -> Option<BootableImage> {
    let mut base = open_network_protocol(device)?;
    let server = server_address(&base)?;

    // If the server does not answer how large the next stage file is,
    // allocate the largest allowed buffer for it.
    let size = match file_size(&mut base, &server) {
        Ok(size) => usize::try_from(size).ok()?,
        Err(status) => {
            error!(
                "next stage size unavailable ({status:?}), allocating largest allowed buffer"
            );
            NEXT_STAGE_SIZE_LIMIT
        }
    };
    if size > NEXT_STAGE_SIZE_LIMIT {
        error!("next stage of {size} bytes is too large, refusing");
        return None;
    }

    // Attempt allocating the buffer for receiving the next stage.
    let mut image = Vec::new();
    if image.try_reserve_exact(size).is_err() {
        error!("failed to reserve {size} bytes for the next stage");
        return None;
    }
    image.resize(size, 0);

    let read = base
        .tftp_read_file(&server, NEXT_STAGE_SERVER_PATH, Some(&mut image))
        .inspect_err(|error| error!("next stage unreadable: {error:?}"))
        .ok()?;
    image.truncate(usize::try_from(read).ok()?);

    debug!("read {read} bytes of next stage from the server");
    let path = CString16::try_from(NEXT_STAGE_SERVER_PATH.to_string().as_str())
        .ok()?;
    Some(BootableImage { image, path })
}

/// Asks the server how large the next stage is.
fn file_size(
    base: &mut pxe::BaseCode,
    server: &IpAddress,
) -> Result<u64, Status> {
    let mut size = 0;
    let block_size = NEXT_STAGE_BLOCK_SIZE;

    let protocol: *mut PxeBaseCodeProtocol = ptr::from_mut(base).cast();

    // SAFETY: The pointer comes from a borrow that outlives the call. The
    // path is static and the other arguments point to local variables. The
    // firmware writes only to the size.
    let status = unsafe {
        let mtftp = (*protocol).mtftp;
        mtftp(
            protocol,
            PxeBaseCodeTftpOpcode::TFTP_GET_FILE_SIZE,
            // No buffer, only the size is requested.
            ptr::null_mut(),
            // Overwrite applies only to writing a file.
            Boolean::FALSE,
            &mut size,
            &block_size,
            (server as *const IpAddress).cast(),
            NEXT_STAGE_SERVER_PATH.as_ptr().cast(),
            // Multicast settings, which a plain read does not need.
            ptr::null(),
            // The data is skipped by passing no buffer, not by this flag.
            Boolean::FALSE,
        )
    };

    if status.is_success() { Ok(size) } else { Err(status) }
}

/// Returns whether the handle reaches the network.
fn is_network(device: Handle) -> bool {
    open_network_protocol(device).is_some()
}

/// Opens the network protocol without exclusive access, because the firmware
/// keeps using it during the read.
fn open_network_protocol(
    device: Handle,
) -> Option<boot::ScopedProtocol<pxe::BaseCode>> {
    let parameters = OpenProtocolParams {
        handle: device,
        agent: boot::image_handle(),
        controller: None,
    };

    // SAFETY: The protocol is opened without exclusive access, so the firmware
    // can keep using it. The interface stays valid as long as the caller
    // holds the returned value.
    unsafe {
        boot::open_protocol::<pxe::BaseCode>(
            parameters,
            OpenProtocolAttributes::GetProtocol,
        )
    }
    .ok()
}

/// Returns the device this image was loaded from.
fn device() -> Option<Handle> {
    boot::open_protocol_exclusive::<LoadedImage>(boot::image_handle())
        .ok()
        .and_then(|loaded| loaded.device())
}

/// Returns the address of the server that served this bootloader.
fn server_address(base: &pxe::BaseCode) -> Option<IpAddress> {
    let mode = base.mode();
    if !mode.dhcp_ack_received() {
        error!("no address configuration from the network, refusing");
        return None;
    }

    let acknowledgement: &DhcpV4Packet = mode.dhcp_ack().as_ref();
    Some(IpAddress::new_v4(acknowledgement.bootp_si_addr))
}

/// Returns whether the next stage meets the revocation list minimum.
/// A stage that declares no version is refused.
/// A component that is not in the list has no floor.
pub fn is_allowed(image: &[u8]) -> bool {
    let Some(section) = pe::read_section(image, VERSION_SECTION_NAME) else {
        security_violation!("next stage declares no version, refusing");
        return false;
    };
    let Some((name, version)) = revocations::parse_identity(section) else {
        error!("next stage identity malformed, refusing");
        return false;
    };
    match revocations::minimum_version(name) {
        Some(minimum) if version < minimum => {
            security_violation!(
                "next stage version {version} below minimum {minimum}, refusing"
            );
            false
        }
        _ => {
            debug!("next stage version {version} allowed");
            true
        }
    }
}

/// Loads and starts the checked buffer. Using the same buffer means the bytes
/// cannot change between the check and the load.
pub fn start(next_stage: &BootableImage) -> Result<(), Status> {
    let mut path_buffer = Vec::new();
    let file_path = DevicePathBuilder::with_vec(&mut path_buffer)
        .push(&FilePath { path_name: &next_stage.path })
        .ok()
        .and_then(|builder| builder.finalize().ok());

    // The next stage runs from this buffer. The file path only
    // tells it the directory it was loaded from.
    let handle = boot::load_image(
        boot::image_handle(),
        LoadImageSource::FromBuffer { buffer: &next_stage.image, file_path },
    )
    .map_err(|error| error.status())?;

    // Point the next stage at the device this image was loaded from.
    set_device(handle);

    // Hand control to the next stage.
    boot::start_image(handle).map_err(|error| error.status())
}

/// Points the next stage at the device this image was loaded from. Firmware
/// leaves the device unset for a buffer load, so without this the next stage
/// cannot find where it was loaded from.
fn set_device(handle: Handle) {
    let Some(device) = device() else {
        debug!("no device handle, the next stage may not find its files");
        return;
    };

    let opened = boot::open_protocol_exclusive::<LoadedImage>(handle);
    let Ok(mut loaded) = opened else {
        debug!("failed to open the next stage image to set its device");
        return;
    };
    let Some(loaded) = loaded.get_mut() else {
        debug!("next stage image interface is null");
        return;
    };

    // SAFETY: Unfortunately, in order to access the fields of
    // LoadedImageProtocol, we have to cast using pointers.
    // LoadedImage and LoadedImageProtocol have identical
    // structure due to repr(transparent).
    let raw = loaded as *mut LoadedImage as *mut LoadedImageProtocol;
    unsafe {
        (*raw).device_handle = device.as_ptr();
    }
}

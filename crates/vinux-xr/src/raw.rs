//! Everything that needs `unsafe`: loading the OpenXR loader and calling the
//! parts of OpenXR its Rust bindings do not cover. The functions here are
//! safe to call; each says what it relies on.
#![allow(unsafe_code)]

use std::ffi::{CStr, c_char, c_void};

use openxr as xr;
use xr::sys::{self, Handle as _};

/// Loads the system's OpenXR loader, `libopenxr_loader.so.1`.
pub fn load_entry() -> Result<xr::Entry, xr::EntryError> {
    // SAFETY: the loader is the one the distro ships, which conforms to the
    // OpenXR specification as far as this crate uses it.
    unsafe { xr::Entry::load(&()) }
}

/// Creates a session that draws nothing (`XR_MND_headless`).
pub fn create_headless_session(
    instance: &xr::Instance,
    system: xr::SystemId,
) -> xr::Result<xr::Session<xr::Headless>> {
    // SAFETY: a headless session has no graphics binding whose lifetime the
    // caller would have to guarantee.
    let (session, _frame_waiter, _frame_stream) =
        unsafe { instance.create_session::<xr::Headless>(system, &xr::headless::SessionCreateInfo {}) }?;
    Ok(session)
}

// ---- XR_MNDX_xdev_space ----------------------------------------------------
//
// Monado's extension for locating any device it drives, without input
// actions. It is not in the Khronos registry, so the bindings have to be
// written by hand, from Monado's `XR_MNDX_xdev_space.h` (spec version 3).

pub const XDEV_SPACE_EXTENSION: &str = "XR_MNDX_xdev_space";

const TYPE_CREATE_XDEV_LIST_INFO: i32 = 1_000_444_002;
const TYPE_GET_XDEV_INFO: i32 = 1_000_444_003;
const TYPE_XDEV_PROPERTIES: i32 = 1_000_444_004;
const TYPE_CREATE_XDEV_SPACE_INFO: i32 = 1_000_444_005;

/// `XrXDevListMNDX`, an opaque handle.
type XDevList = u64;
/// `XrXDevIdMNDX`, an atom.
type XDevId = u64;

#[repr(C)]
struct CreateXDevListInfo {
    ty: sys::StructureType,
    next: *const c_void,
}

#[repr(C)]
struct GetXDevInfo {
    ty: sys::StructureType,
    next: *const c_void,
    id: XDevId,
}

#[repr(C)]
struct XDevProperties {
    ty: sys::StructureType,
    next: *mut c_void,
    name: [c_char; 256],
    serial: [c_char; 256],
    can_create_space: sys::Bool32,
}

#[repr(C)]
struct CreateXDevSpaceInfo {
    ty: sys::StructureType,
    next: *const c_void,
    xdev_list: XDevList,
    id: XDevId,
    offset: sys::Posef,
}

type CreateXDevList =
    unsafe extern "system" fn(sys::Session, *const CreateXDevListInfo, *mut XDevList) -> sys::Result;
type EnumerateXDevs = unsafe extern "system" fn(XDevList, u32, *mut u32, *mut XDevId) -> sys::Result;
type GetXDevProperties =
    unsafe extern "system" fn(XDevList, *const GetXDevInfo, *mut XDevProperties) -> sys::Result;
type CreateXDevSpace =
    unsafe extern "system" fn(sys::Session, *const CreateXDevSpaceInfo, *mut sys::Space) -> sys::Result;

/// A device the runtime drives.
pub struct XDev {
    pub id: u64,
    pub name: String,
    pub serial: String,
    /// `None` for a device the runtime cannot locate.
    pub space: Option<xr::Space>,
}

fn check(result: sys::Result) -> xr::Result<()> {
    if result.into_raw() >= 0 { Ok(()) } else { Err(result) }
}

/// Looks up an extension function by name.
///
/// # Safety
///
/// `F` must be the `extern "system"` function pointer type of `name` as the
/// extension's header declares it.
unsafe fn function<F: Copy>(instance: &xr::Instance, name: &CStr) -> xr::Result<F> {
    let mut pointer: Option<sys::pfn::VoidFunction> = None;
    // SAFETY: both pointers are valid for the call and `name` is NUL-terminated.
    check(unsafe { (instance.fp().get_instance_proc_addr)(instance.as_raw(), name.as_ptr(), &mut pointer) })?;
    let pointer = pointer.ok_or(sys::Result::ERROR_FUNCTION_UNSUPPORTED)?;
    // SAFETY: function pointers all have the same size, and the caller
    // guarantees `F` is this function's real type.
    Ok(unsafe { std::mem::transmute_copy(&pointer) })
}

/// A fixed-size C string field as text.
fn text(field: &[c_char]) -> String {
    let bytes: Vec<u8> = field.iter().map(|&c| c as u8).take_while(|&byte| byte != 0).collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Every device the runtime drives, each with a space that follows it.
///
/// The instance must have been created with [`XDEV_SPACE_EXTENSION`] enabled.
/// The list is a snapshot: Monado has no hotplug, so it is taken once.
pub fn xdevs(instance: &xr::Instance, session: &xr::Session<xr::Headless>) -> xr::Result<Vec<XDev>> {
    // SAFETY: each type is the one `XR_MNDX_xdev_space.h` declares for that name.
    let (create_list, enumerate, properties, create_space) = unsafe {
        (
            function::<CreateXDevList>(instance, c"xrCreateXDevListMNDX")?,
            function::<EnumerateXDevs>(instance, c"xrEnumerateXDevsMNDX")?,
            function::<GetXDevProperties>(instance, c"xrGetXDevPropertiesMNDX")?,
            function::<CreateXDevSpace>(instance, c"xrCreateXDevSpaceMNDX")?,
        )
    };
    let structure = sys::StructureType::from_raw;

    // The list is destroyed with the session, its parent.
    let mut list: XDevList = 0;
    let info = CreateXDevListInfo { ty: structure(TYPE_CREATE_XDEV_LIST_INFO), next: std::ptr::null() };
    // SAFETY: `info` and `list` outlive the call and the session is alive.
    check(unsafe { create_list(session.as_raw(), &info, &mut list) })?;

    let mut count = 0;
    // SAFETY: a capacity of zero asks for the count only.
    check(unsafe { enumerate(list, 0, &mut count, std::ptr::null_mut()) })?;
    let mut ids: Vec<XDevId> = vec![0; count as usize];
    // SAFETY: `ids` has room for `count` ids, the capacity passed.
    check(unsafe { enumerate(list, count, &mut count, ids.as_mut_ptr()) })?;
    ids.truncate(count as usize);

    let describe = |id: XDevId| -> xr::Result<XDev> {
        let info = GetXDevInfo { ty: structure(TYPE_GET_XDEV_INFO), next: std::ptr::null(), id };
        let mut found = XDevProperties {
            ty: structure(TYPE_XDEV_PROPERTIES),
            next: std::ptr::null_mut(),
            name: [0; 256],
            serial: [0; 256],
            can_create_space: false.into(),
        };
        // SAFETY: both structures are initialised and typed as the header says.
        check(unsafe { properties(list, &info, &mut found) })?;

        let follow = || -> xr::Result<xr::Space> {
            let info = CreateXDevSpaceInfo {
                ty: structure(TYPE_CREATE_XDEV_SPACE_INFO),
                next: std::ptr::null(),
                xdev_list: list,
                id,
                offset: xr::Posef::IDENTITY,
            };
            let mut space = sys::Space::NULL;
            // SAFETY: `info` and `space` outlive the call.
            check(unsafe { create_space(session.as_raw(), &info, &mut space) })?;
            // SAFETY: the runtime just created `space` for this session, and
            // nothing else owns it.
            Ok(unsafe { xr::Space::reference_from_raw(session.clone(), space) })
        };
        let can_create_space: bool = found.can_create_space.into();
        let space = if can_create_space { Some(follow()?) } else { None };
        Ok(XDev { id, name: text(&found.name), serial: text(&found.serial), space })
    };
    ids.into_iter().map(describe).collect()
}

// ---- libmonado --------------------------------------------------------
//
// Monado's own management library, separate from OpenXR: no extension gets a
// headless client a way to recenter the spaces it is only watching, so this
// loads libmonado directly, the way `monado-ctl` does.

/// `mnd_result_t`. Negative on failure.
type MndResult = i32;
const MND_SUCCESS: MndResult = 0;
const MND_ERROR_RECENTERING_NOT_SUPPORTED: MndResult = -5;
type RootCreate = unsafe extern "C" fn(*mut *mut c_void) -> MndResult;
type RootDestroy = unsafe extern "C" fn(*mut *mut c_void);
type RootRecenter = unsafe extern "C" fn(*mut c_void) -> MndResult;

/// Why `recenter` could not move the runtime's local spaces to where the
/// headset is now.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RecenterError {
    /// libmonado is not installed, or not next to this runtime.
    #[error("libmonado could not be loaded: {0}")]
    NoLibrary(String),
    /// Connected to libmonado, but not to a running service.
    #[error("not connected to a running VR session")]
    NotConnected,
    /// The runtime has no recenter support for the devices it is driving.
    #[error("this runtime cannot recenter its spaces")]
    Unsupported,
    /// Connected, but the recenter call itself failed.
    #[error("the runtime refused to recenter ({0})")]
    Refused(i32),
}

/// Whether `mnd_root_create` produced state the rest can use.
fn created_ok(created: MndResult, root: *mut c_void) -> bool {
    created == MND_SUCCESS && !root.is_null()
}

/// What `mnd_root_recenter_local_spaces` said, translated.
fn interpret(result: MndResult) -> Result<(), RecenterError> {
    match result {
        MND_SUCCESS => Ok(()),
        MND_ERROR_RECENTERING_NOT_SUPPORTED => Err(RecenterError::Unsupported),
        other => Err(RecenterError::Refused(other)),
    }
}

/// Moves the runtime's local and local-floor spaces to where the headset is
/// right now, through `libmonado`'s `mnd_root_recenter_local_spaces`.
pub fn recenter(library: &std::path::Path) -> Result<(), RecenterError> {
    // SAFETY: `library` is loaded as a plain shared object; nothing here
    // assumes anything about what else is loaded in this process.
    let lib = unsafe { libloading::Library::new(library) }
        .map_err(|error| RecenterError::NoLibrary(error.to_string()))?;
    // SAFETY: each symbol is the function `monado.h` declares under that
    // exact name, and the library stays loaded for every call below.
    let (create, destroy, do_recenter) = unsafe {
        let create: libloading::Symbol<RootCreate> = lib
            .get(c"mnd_root_create".to_bytes_with_nul())
            .map_err(|error| RecenterError::NoLibrary(error.to_string()))?;
        let destroy: libloading::Symbol<RootDestroy> = lib
            .get(c"mnd_root_destroy".to_bytes_with_nul())
            .map_err(|error| RecenterError::NoLibrary(error.to_string()))?;
        let recenter: libloading::Symbol<RootRecenter> = lib
            .get(c"mnd_root_recenter_local_spaces".to_bytes_with_nul())
            .map_err(|error| RecenterError::NoLibrary(error.to_string()))?;
        (create.into_raw(), destroy.into_raw(), recenter.into_raw())
    };

    let mut root: *mut c_void = std::ptr::null_mut();
    // SAFETY: `root` outlives the call and is zero-initialised, as the
    // header requires for an output parameter.
    let created = unsafe { create(&mut root) };
    if !created_ok(created, root) {
        return Err(RecenterError::NotConnected);
    }

    // SAFETY: `root` was just created above and nothing else can free it
    // before `destroy` runs, below.
    let result = unsafe { do_recenter(root) };

    // SAFETY: `root` points at the state `create` returned; `destroy`
    // null-checks and zeroes it, so this is the last use of the pointer.
    unsafe { destroy(&mut root) };

    interpret(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_c_string_field_ends_at_its_first_nul() {
        let mut field = [0 as c_char; 256];
        for (slot, byte) in field.iter_mut().zip(b"HP Reverb\0left over") {
            *slot = *byte as c_char;
        }

        assert_eq!(text(&field), "HP Reverb");
        assert_eq!(text(&[0; 256]), "");
        assert_eq!(text(&[b'x' as c_char; 4]), "xxxx", "a field without a NUL is taken whole");
    }

    #[test]
    fn only_negative_results_are_errors() {
        assert_eq!(check(sys::Result::SUCCESS), Ok(()));
        assert_eq!(check(sys::Result::SESSION_LOSS_PENDING), Ok(()));
        assert_eq!(check(sys::Result::ERROR_RUNTIME_FAILURE), Err(sys::Result::ERROR_RUNTIME_FAILURE));
    }

    #[test]
    fn the_structures_are_laid_out_as_the_header_declares() {
        use std::mem::{offset_of, size_of};

        // type (4) + padding (4) + next (8), then the fields.
        assert_eq!(size_of::<CreateXDevListInfo>(), 16);
        assert_eq!((offset_of!(GetXDevInfo, id), size_of::<GetXDevInfo>()), (16, 24));
        assert_eq!(offset_of!(XDevProperties, serial), 16 + 256);
        assert_eq!(offset_of!(XDevProperties, can_create_space), 16 + 512);
        assert_eq!(size_of::<XDevProperties>(), 536);
        assert_eq!(offset_of!(CreateXDevSpaceInfo, offset), 32);
        assert_eq!(size_of::<CreateXDevSpaceInfo>(), 32 + 28 + 4);
    }

    #[test]
    fn a_library_that_does_not_exist_is_reported_without_touching_anything_else() {
        let error = recenter(std::path::Path::new("/does/not/exist/libmonado.so"));

        assert!(matches!(error, Err(RecenterError::NoLibrary(_))), "{error:?}");
    }

    #[test]
    fn root_creation_needs_success_and_a_real_pointer() {
        let dummy = std::ptr::dangling_mut::<c_void>();

        assert!(created_ok(MND_SUCCESS, dummy));
        assert!(!created_ok(MND_SUCCESS, std::ptr::null_mut()), "no state, whatever the code said");
        assert!(!created_ok(-3, dummy), "a non-zero code is a failure even with a pointer");
    }

    #[test]
    fn the_recenter_result_is_translated_one_way_each() {
        assert_eq!(interpret(MND_SUCCESS), Ok(()));
        assert_eq!(interpret(-5), Err(RecenterError::Unsupported), "monado.h pins this code to -5");
        assert_eq!(interpret(-4), Err(RecenterError::Refused(-4)), "the code itself is kept");
    }
}

//! What a COM library has to export, and registering it with Windows.

use windows::core::{implement, IUnknown, Interface, Ref, Result, BOOL, GUID, HRESULT, PCWSTR};
use windows::Win32::Foundation::{
    CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_POINTER, E_UNEXPECTED, HMODULE, S_FALSE,
    S_OK,
};
use windows::Win32::System::Com::{IClassFactory, IClassFactory_Impl};
use windows::Win32::System::LibraryLoader::{
    GetModuleFileNameW, GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
    GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
};

use vanishcam_camera_link::registration::{register, unregister};
use vanishcam_camera_link::CLSID_U128;

use crate::log::log;
use crate::source::Activator;

#[implement(IClassFactory)]
struct ClassFactory;

#[allow(non_snake_case)]
impl IClassFactory_Impl for ClassFactory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<IUnknown>,
        iid: *const GUID,
        object: *mut *mut core::ffi::c_void,
    ) -> Result<()> {
        if iid.is_null() || object.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe { *object = core::ptr::null_mut() };
        if outer.is_some() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let activator = Activator::create()
            .inspect_err(|error| log!("factory: could not create the camera: {error}"))?;
        unsafe { activator.query(iid, object).ok() }
    }

    fn LockServer(&self, _lock: BOOL) -> Result<()> {
        Ok(())
    }
}

/// COM asks here for the object that creates cameras.
///
/// # Safety
/// Called by COM with valid pointers.
#[no_mangle]
pub unsafe extern "system" fn DllGetClassObject(
    class: *const GUID,
    iid: *const GUID,
    object: *mut *mut core::ffi::c_void,
) -> HRESULT {
    if class.is_null() || iid.is_null() || object.is_null() {
        return E_POINTER;
    }
    unsafe { *object = core::ptr::null_mut() };
    if unsafe { *class } != GUID::from_u128(CLSID_U128) {
        return CLASS_E_CLASSNOTAVAILABLE;
    }
    // This code runs inside Windows' camera service, with nowhere to print.
    // If it ever fails outright, leave the reason in the log first.
    static HOOKED: std::sync::Once = std::sync::Once::new();
    HOOKED.call_once(|| {
        std::panic::set_hook(Box::new(|failure| {
            log!("FAILED and must stop: {failure}");
        }));
    });
    log!(
        "loaded: Windows asked for the VanishCam camera (camera part {})",
        vanishcam_camera_link::VERSION
    );
    let factory: IClassFactory = ClassFactory.into();
    unsafe { factory.query(iid, object) }
}

/// The library stays loaded for the life of the process: it runs a worker
/// thread whose code must not disappear under it.
#[no_mangle]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    S_FALSE
}

/// `regsvr32 vanishcam_camera.dll`, run as administrator.
#[no_mangle]
pub extern "system" fn DllRegisterServer() -> HRESULT {
    match module_path().and_then(|path| register(&path)) {
        Ok(()) => S_OK,
        Err(error) => error.code(),
    }
}

/// `regsvr32 /u vanishcam_camera.dll`, run as administrator.
#[no_mangle]
pub extern "system" fn DllUnregisterServer() -> HRESULT {
    match unregister() {
        Ok(()) => S_OK,
        Err(error) => error.code(),
    }
}

/// Full path of this library, wherever Windows loaded it from.
fn module_path() -> Result<String> {
    let mut module = HMODULE::default();
    let inside_this_library = module_path as *const u16;
    unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            PCWSTR(inside_this_library),
            &mut module,
        )?;
        let mut buffer = vec![0u16; 1024];
        let length = GetModuleFileNameW(Some(module), &mut buffer) as usize;
        if length == 0 || length >= buffer.len() {
            return Err(E_UNEXPECTED.into());
        }
        Ok(String::from_utf16_lossy(&buffer[..length]))
    }
}

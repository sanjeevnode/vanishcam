//! The shared memory itself, on Windows.
//!
//! The camera part runs inside Windows' camera service: the Local Service
//! account, session 0. The background program runs as the signed-in user in
//! their own session. Only the service side is allowed to create an object in
//! the cross-session `Global\` namespace, so the camera part creates the
//! memory and the background program opens it.

use windows::core::{Error, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL, INVALID_HANDLE_VALUE};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::System::Memory::{
    CreateFileMappingW, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_READ,
    FILE_MAP_WRITE, MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE,
};

use crate::{Link, MAPPING_BYTES, SHARED_MEMORY_NAME};

/// Who may touch the memory:
/// SYSTEM, Local Service (the camera service) and administrators in full;
/// people signed in at this PC may read and write. Nobody over the network.
/// The label keeps ordinary (medium integrity) programs able to write even
/// though a service created it.
const ACCESS_WITH_LABEL: &str =
    "D:(A;;GA;;;SY)(A;;GA;;;LS)(A;;GA;;;BA)(A;;GRGW;;;IU)S:(ML;;NW;;;ME)";
const ACCESS: &str = "D:(A;;GA;;;SY)(A;;GA;;;LS)(A;;GA;;;BA)(A;;GRGW;;;IU)";

/// An open view of the shared memory.
pub struct Mapping {
    handle: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    link: Link,
    created: bool,
}

// The handle and the view belong to this value alone and are only released in
// `drop`; `Link` is already shareable.
unsafe impl Send for Mapping {}
unsafe impl Sync for Mapping {}

impl Mapping {
    /// For the camera part: creates the memory, or opens it if it is already
    /// there. Falls back to opening when this process may not create it.
    pub fn create_or_open() -> Result<Mapping> {
        match Self::create() {
            Ok(mapping) => Ok(mapping),
            Err(_) => Self::open(),
        }
    }

    fn create() -> Result<Mapping> {
        let name = HSTRING::from(SHARED_MEMORY_NAME);
        let descriptor = SecurityDescriptor::parse(ACCESS_WITH_LABEL)
            .or_else(|_| SecurityDescriptor::parse(ACCESS))?;
        let attributes = SECURITY_ATTRIBUTES {
            nLength: core::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0 .0,
            bInheritHandle: false.into(),
        };
        // An existing mapping of the same name is opened instead of created;
        // either way we end up with the one shared block.
        let handle = unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                Some(&attributes),
                PAGE_READWRITE,
                0,
                MAPPING_BYTES as u32,
                PCWSTR(name.as_ptr()),
            )?
        };
        let already_there = Error::from_thread().code()
            == windows::Win32::Foundation::ERROR_ALREADY_EXISTS.to_hresult();
        let mapping = Self::map(handle, !already_there)?;
        mapping.link.init();
        Ok(mapping)
    }

    /// For the background program: opens memory the camera part has created.
    /// Fails until some app has started the camera for the first time.
    pub fn open() -> Result<Mapping> {
        let name = HSTRING::from(SHARED_MEMORY_NAME);
        let handle = unsafe {
            OpenFileMappingW(
                (FILE_MAP_READ | FILE_MAP_WRITE).0,
                false,
                PCWSTR(name.as_ptr()),
            )?
        };
        Self::map(handle, false)
    }

    fn map(handle: HANDLE, created: bool) -> Result<Mapping> {
        let view =
            unsafe { MapViewOfFile(handle, FILE_MAP_READ | FILE_MAP_WRITE, 0, 0, MAPPING_BYTES) };
        if view.Value.is_null() {
            let error = Error::from_thread();
            unsafe {
                let _ = CloseHandle(handle);
            }
            return Err(error);
        }
        // Safety: the view is MAPPING_BYTES long, page-aligned, and stays
        // mapped until `drop`.
        let Some(link) = (unsafe { Link::from_ptr(view.Value as *mut u8, MAPPING_BYTES) }) else {
            unsafe {
                let _ = UnmapViewOfFile(view);
                let _ = CloseHandle(handle);
            }
            return Err(Error::from_hresult(
                windows::Win32::Foundation::E_UNEXPECTED,
            ));
        };
        Ok(Mapping {
            handle,
            view,
            link,
            created,
        })
    }

    pub fn link(&self) -> &Link {
        &self.link
    }

    /// True when this call created the memory rather than finding it.
    pub fn created(&self) -> bool {
        self.created
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        unsafe {
            let _ = UnmapViewOfFile(self.view);
            let _ = CloseHandle(self.handle);
        }
    }
}

struct SecurityDescriptor(PSECURITY_DESCRIPTOR);

impl SecurityDescriptor {
    fn parse(sddl: &str) -> Result<SecurityDescriptor> {
        let text = HSTRING::from(sddl);
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(text.as_ptr()),
                SDDL_REVISION_1,
                &mut descriptor,
                None,
            )?
        };
        Ok(SecurityDescriptor(descriptor))
    }
}

impl Drop for SecurityDescriptor {
    fn drop(&mut self) {
        unsafe {
            let _ = LocalFree(Some(HLOCAL(self.0 .0)));
        }
    }
}

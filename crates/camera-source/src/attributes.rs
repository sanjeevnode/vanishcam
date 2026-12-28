//! The activator, the source and the stream each have to *be* an attribute
//! store (`IMFAttributes`) as well as what they are. Each keeps a real store
//! made by Media Foundation and forwards all thirty methods to it. This macro
//! writes that forwarding once.

/// A COM pointer that may be used from any thread.
///
/// Media Foundation objects are free-threaded, but the Rust bindings do not
/// mark them `Send` or `Sync`. This wrapper states that they are.
pub struct Shared<T>(pub T);

unsafe impl<T> Send for Shared<T> {}
unsafe impl<T> Sync for Shared<T> {}

impl<T> core::ops::Deref for Shared<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

/// Implements `IMFAttributes_Impl` for a COM object whose struct has a field
/// `attributes: Shared<IMFAttributes>`.
macro_rules! forward_attributes {
    ($imp:ty) => {
        #[allow(non_snake_case)]
        impl windows::Win32::Media::MediaFoundation::IMFAttributes_Impl for $imp {
            fn GetItem(
                &self,
                key: *const windows::core::GUID,
                value: *mut windows::Win32::System::Com::StructuredStorage::PROPVARIANT,
            ) -> windows::core::Result<()> {
                unsafe {
                    self.attributes
                        .GetItem(key, if value.is_null() { None } else { Some(value) })
                }
            }
            fn GetItemType(
                &self,
                key: *const windows::core::GUID,
            ) -> windows::core::Result<windows::Win32::Media::MediaFoundation::MF_ATTRIBUTE_TYPE>
            {
                unsafe { self.attributes.GetItemType(key) }
            }
            fn CompareItem(
                &self,
                key: *const windows::core::GUID,
                value: *const windows::Win32::System::Com::StructuredStorage::PROPVARIANT,
            ) -> windows::core::Result<windows::core::BOOL> {
                unsafe { self.attributes.CompareItem(key, value) }
            }
            fn Compare(
                &self,
                theirs: windows::core::Ref<windows::Win32::Media::MediaFoundation::IMFAttributes>,
                match_type: windows::Win32::Media::MediaFoundation::MF_ATTRIBUTES_MATCH_TYPE,
            ) -> windows::core::Result<windows::core::BOOL> {
                unsafe { self.attributes.Compare(theirs.as_ref(), match_type) }
            }
            fn GetUINT32(&self, key: *const windows::core::GUID) -> windows::core::Result<u32> {
                unsafe { self.attributes.GetUINT32(key) }
            }
            fn GetUINT64(&self, key: *const windows::core::GUID) -> windows::core::Result<u64> {
                unsafe { self.attributes.GetUINT64(key) }
            }
            fn GetDouble(&self, key: *const windows::core::GUID) -> windows::core::Result<f64> {
                unsafe { self.attributes.GetDouble(key) }
            }
            fn GetGUID(
                &self,
                key: *const windows::core::GUID,
            ) -> windows::core::Result<windows::core::GUID> {
                unsafe { self.attributes.GetGUID(key) }
            }
            fn GetStringLength(
                &self,
                key: *const windows::core::GUID,
            ) -> windows::core::Result<u32> {
                unsafe { self.attributes.GetStringLength(key) }
            }
            fn GetString(
                &self,
                key: *const windows::core::GUID,
                value: windows::core::PWSTR,
                size: u32,
                length: *mut u32,
            ) -> windows::core::Result<()> {
                use windows::core::Interface;
                unsafe {
                    (Interface::vtable(&self.attributes.0).GetString)(
                        Interface::as_raw(&self.attributes.0),
                        key,
                        value,
                        size,
                        length,
                    )
                    .ok()
                }
            }
            fn GetAllocatedString(
                &self,
                key: *const windows::core::GUID,
                value: *mut windows::core::PWSTR,
                length: *mut u32,
            ) -> windows::core::Result<()> {
                unsafe { self.attributes.GetAllocatedString(key, value, length) }
            }
            fn GetBlobSize(&self, key: *const windows::core::GUID) -> windows::core::Result<u32> {
                unsafe { self.attributes.GetBlobSize(key) }
            }
            fn GetBlob(
                &self,
                key: *const windows::core::GUID,
                buffer: *mut u8,
                size: u32,
                written: *mut u32,
            ) -> windows::core::Result<()> {
                use windows::core::Interface;
                unsafe {
                    (Interface::vtable(&self.attributes.0).GetBlob)(
                        Interface::as_raw(&self.attributes.0),
                        key,
                        buffer,
                        size,
                        written,
                    )
                    .ok()
                }
            }
            fn GetAllocatedBlob(
                &self,
                key: *const windows::core::GUID,
                buffer: *mut *mut u8,
                size: *mut u32,
            ) -> windows::core::Result<()> {
                unsafe { self.attributes.GetAllocatedBlob(key, buffer, size) }
            }
            fn GetUnknown(
                &self,
                key: *const windows::core::GUID,
                iid: *const windows::core::GUID,
                object: *mut *mut core::ffi::c_void,
            ) -> windows::core::Result<()> {
                use windows::core::Interface;
                unsafe {
                    (Interface::vtable(&self.attributes.0).GetUnknown)(
                        Interface::as_raw(&self.attributes.0),
                        key,
                        iid,
                        object,
                    )
                    .ok()
                }
            }
            fn SetItem(
                &self,
                key: *const windows::core::GUID,
                value: *const windows::Win32::System::Com::StructuredStorage::PROPVARIANT,
            ) -> windows::core::Result<()> {
                unsafe { self.attributes.SetItem(key, value) }
            }
            fn DeleteItem(&self, key: *const windows::core::GUID) -> windows::core::Result<()> {
                unsafe { self.attributes.DeleteItem(key) }
            }
            fn DeleteAllItems(&self) -> windows::core::Result<()> {
                unsafe { self.attributes.DeleteAllItems() }
            }
            fn SetUINT32(
                &self,
                key: *const windows::core::GUID,
                value: u32,
            ) -> windows::core::Result<()> {
                unsafe { self.attributes.SetUINT32(key, value) }
            }
            fn SetUINT64(
                &self,
                key: *const windows::core::GUID,
                value: u64,
            ) -> windows::core::Result<()> {
                unsafe { self.attributes.SetUINT64(key, value) }
            }
            fn SetDouble(
                &self,
                key: *const windows::core::GUID,
                value: f64,
            ) -> windows::core::Result<()> {
                unsafe { self.attributes.SetDouble(key, value) }
            }
            fn SetGUID(
                &self,
                key: *const windows::core::GUID,
                value: *const windows::core::GUID,
            ) -> windows::core::Result<()> {
                unsafe { self.attributes.SetGUID(key, value) }
            }
            fn SetString(
                &self,
                key: *const windows::core::GUID,
                value: &windows::core::PCWSTR,
            ) -> windows::core::Result<()> {
                unsafe { self.attributes.SetString(key, *value) }
            }
            fn SetBlob(
                &self,
                key: *const windows::core::GUID,
                buffer: *const u8,
                size: u32,
            ) -> windows::core::Result<()> {
                use windows::core::Interface;
                unsafe {
                    (Interface::vtable(&self.attributes.0).SetBlob)(
                        Interface::as_raw(&self.attributes.0),
                        key,
                        buffer,
                        size,
                    )
                    .ok()
                }
            }
            fn SetUnknown(
                &self,
                key: *const windows::core::GUID,
                unknown: windows::core::Ref<windows::core::IUnknown>,
            ) -> windows::core::Result<()> {
                unsafe { self.attributes.SetUnknown(key, unknown.as_ref()) }
            }
            fn LockStore(&self) -> windows::core::Result<()> {
                unsafe { self.attributes.LockStore() }
            }
            fn UnlockStore(&self) -> windows::core::Result<()> {
                unsafe { self.attributes.UnlockStore() }
            }
            fn GetCount(&self) -> windows::core::Result<u32> {
                unsafe { self.attributes.GetCount() }
            }
            fn GetItemByIndex(
                &self,
                index: u32,
                key: *mut windows::core::GUID,
                value: *mut windows::Win32::System::Com::StructuredStorage::PROPVARIANT,
            ) -> windows::core::Result<()> {
                unsafe {
                    self.attributes.GetItemByIndex(
                        index,
                        key,
                        if value.is_null() { None } else { Some(value) },
                    )
                }
            }
            fn CopyAllItems(
                &self,
                destination: windows::core::Ref<
                    windows::Win32::Media::MediaFoundation::IMFAttributes,
                >,
            ) -> windows::core::Result<()> {
                unsafe { self.attributes.CopyAllItems(destination.as_ref()) }
            }
        }
    };
}
pub(crate) use forward_attributes;

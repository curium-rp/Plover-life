//! A system library that is loaded when first needed, so the app links
//! neither X11 nor xkbcommon and starts without them.

use std::ffi::{c_void, CStr};

pub struct Library(*mut c_void);

impl Library {
    /// Loaded for the life of the process: it is never closed, so its
    /// functions stay valid.
    pub fn open(name: &CStr) -> Result<Library, String> {
        // SAFETY: the name is NUL-terminated. These are system libraries.
        let handle = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW) };
        if handle.is_null() { Err(format!("{} is not installed.", name.to_string_lossy())) } else { Ok(Library(handle)) }
    }

    /// # Safety
    /// `T` must be the `extern "C"` function pointer type that `name` has in C.
    pub unsafe fn get<T: Copy>(&self, name: &CStr) -> Result<T, String> {
        const { assert!(size_of::<T>() == size_of::<*mut c_void>()) };
        // SAFETY: the handle is open and the name NUL-terminated.
        let found = unsafe { libc::dlsym(self.0, name.as_ptr()) };
        if found.is_null() {
            return Err(format!("{} is missing from its library.", name.to_string_lossy()));
        }
        // SAFETY: the caller vouches for `T`, and it has a pointer's size.
        Ok(unsafe { std::mem::transmute_copy(&found) })
    }
}

//! Owners for what Apple's functions hand over.

use std::ffi::c_void;

use super::ffi;

/// A reference from a `Create` or `Copy` function: released when dropped.
pub(super) struct Owned<T>(*const T);

impl<T> Owned<T> {
    /// `None` for NULL.
    ///
    /// # Safety
    /// `reference` is NULL or a +1 CoreFoundation reference that nothing else releases.
    pub(super) unsafe fn new(reference: *const T) -> Option<Owned<T>> {
        // Not `then_some`: it would make, drop and so release an owner of NULL.
        (!reference.is_null()).then(|| Owned(reference))
    }

    pub(super) fn get(&self) -> *mut T {
        self.0.cast_mut()
    }
}

impl<T> Drop for Owned<T> {
    fn drop(&mut self) {
        // SAFETY: `new`'s caller gave this reference to be released here, once.
        unsafe { ffi::CFRelease(self.0.cast()) };
    }
}

pub(super) fn string(text: &str) -> Option<Owned<c_void>> {
    // SAFETY: the bytes are live UTF-8 of that length, and the string copies them.
    unsafe {
        Owned::new(ffi::CFStringCreateWithBytes(
            std::ptr::null(),
            text.as_ptr(),
            text.len() as ffi::CFIndex,
            ffi::kCFStringEncodingUTF8,
            0,
        ))
    }
}

/// An autorelease pool. A thread without a run loop has none of its own.
pub(super) struct Pool(*mut c_void);

impl Pool {
    pub(super) fn new() -> Pool {
        // SAFETY: it takes nothing.
        Pool(unsafe { ffi::objc_autoreleasePoolPush() })
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        // SAFETY: pushed on this thread (the pointer keeps `Pool` from being
        // Send), and popped once, in the reverse order.
        unsafe { ffi::objc_autoreleasePoolPop(self.0) };
    }
}

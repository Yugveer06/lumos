//! Calls interfaces of Windows that `windows-sys` leaves out.

use std::ffi::c_void;

const RELEASE: usize = 2;

type Release = unsafe extern "system" fn(*mut c_void) -> u32;

/// Released when dropped.
pub struct Object(pub *mut c_void);

impl Object {
    /// # Safety
    /// `F` must be the type of the function at `index` of the object's table.
    pub unsafe fn method<F: Copy>(&self, index: usize) -> F {
        // SAFETY: A COM object starts with a pointer to its table of functions.
        unsafe {
            let table = *self.0.cast::<*const *const c_void>();
            table.add(index).cast::<F>().read()
        }
    }
}

impl Drop for Object {
    fn drop(&mut self) {
        // SAFETY: Every interface has this function, and nothing uses it afterwards.
        unsafe { self.method::<Release>(RELEASE)(self.0) };
    }
}

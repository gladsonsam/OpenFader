//! The few calls to the system's own classes that are needed on macOS.
use std::ffi::{c_char, c_void, CStr};

pub type Id = *mut c_void;

#[link(name = "objc")]
extern "C" {
    fn objc_getClass(name: *const c_char) -> Id;
    fn sel_registerName(name: *const c_char) -> Id;
    pub fn objc_msgSend();
    /// For methods that return a large structure.
    #[cfg(target_arch = "x86_64")]
    pub fn objc_msgSend_stret();
    fn objc_autoreleasePoolPush() -> *mut c_void;
    fn objc_autoreleasePoolPop(pool: *mut c_void);
}

#[link(name = "AppKit", kind = "framework")]
extern "C" {}

pub fn class(name: &CStr) -> Id {
    // SAFETY: a valid C string.
    unsafe { objc_getClass(name.as_ptr()) }
}

pub fn selector(name: &CStr) -> Id {
    // SAFETY: a valid C string.
    unsafe { sel_registerName(name.as_ptr()) }
}

/// `objc_msgSend` has to be called with the exact type of the method.
macro_rules! send {
    ($to:expr, $name:literal, ($($kind:ty),*) -> $result:ty $(, $value:expr)*) => {{
        let call: unsafe extern "C" fn(
            $crate::objc::Id,
            $crate::objc::Id
            $(, $kind)*
        ) -> $result = std::mem::transmute(
            $crate::objc::objc_msgSend as unsafe extern "C" fn(),
        );
        call($to, $crate::objc::selector($name) $(, $value)*)
    }};
}
pub(crate) use send;

/// Objects made inside are released afterwards.
pub fn with_pool<T>(run: impl FnOnce() -> T) -> T {
    // SAFETY: push and pop on one thread, in order. After a panic the outer
    // pool takes care of it.
    unsafe {
        let pool = objc_autoreleasePoolPush();
        let result = run();
        objc_autoreleasePoolPop(pool);
        result
    }
}

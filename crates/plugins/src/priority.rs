//! Priority of the thread that runs a chain's audio.

/// As far as it is allowed without special rights, and below the callbacks of
/// the audio interface: a slow plugin must not hold them up.
pub fn raise(sample_rate: u32, block: u32) {
    #[cfg(not(target_os = "macos"))]
    let _ = (sample_rate, block);
    #[cfg(target_os = "linux")]
    // SAFETY: valid values for the calling thread. A refusal changes nothing.
    unsafe {
        let mut param: libc::sched_param = std::mem::zeroed();
        // The callbacks of live inserts have 20.
        param.sched_priority = 10;
        let policy = libc::SCHED_FIFO | libc::SCHED_RESET_ON_FORK;
        libc::sched_setscheduler(0, policy, &param);
    }
    #[cfg(target_os = "macos")]
    time_constraint(f64::from(block) / f64::from(sample_rate.max(1)));
    #[cfg(windows)]
    multimedia();
}

/// The kind of thread the system uses for its own audio callbacks. Without it
/// a wake-up can take longer than a small block.
#[cfg(target_os = "macos")]
#[allow(deprecated)] // The clock's unit; another crate only for that is too much.
fn time_constraint(block: f64) {
    // SAFETY: valid structures; applies to the calling thread only. A refusal
    // leaves the class set first.
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE, 0);
        let mut unit = libc::mach_timebase_info { numer: 0, denom: 0 };
        if libc::mach_timebase_info(&mut unit) != 0 || unit.numer == 0 {
            return;
        }
        // The system allows 50 ms of work at most.
        let block = block.clamp(0.000_5, 0.1);
        let ticks =
            |seconds: f64| (seconds * 1e9 * f64::from(unit.denom) / f64::from(unit.numer)) as u32;
        let mut policy = libc::thread_time_constraint_policy_data_t {
            period: ticks(block),
            computation: ticks(block / 2.0),
            constraint: ticks(block),
            preemptible: 1,
        };
        libc::thread_policy_set(
            libc::pthread_mach_thread_np(libc::pthread_self()),
            libc::THREAD_TIME_CONSTRAINT_POLICY as libc::thread_policy_flavor_t,
            (&raw mut policy).cast(),
            libc::THREAD_TIME_CONSTRAINT_POLICY_COUNT,
        );
    }
}

#[cfg(windows)]
fn multimedia() {
    use crate::wake::wide;
    use std::ffi::c_void;
    use windows_sys::Win32::System::{
        LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32},
        Threading::{
            GetCurrentThread, SetThreadPriority, AVRT_PRIORITY_LOW, THREAD_PRIORITY_TIME_CRITICAL,
        },
    };
    type Plain = unsafe extern "system" fn() -> isize;
    type Join = unsafe extern "system" fn(*const u16, *mut u32) -> *mut c_void;
    type Place = unsafe extern "system" fn(*mut c_void, i32) -> i32;
    // SAFETY: the functions are taken from the system's own library and called
    // with their documented signatures; the names end with a zero.
    unsafe {
        let library = LoadLibraryExW(
            wide("avrt.dll").as_ptr(),
            std::ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
        let find = |name: &std::ffi::CStr| match library.is_null() {
            true => None,
            false => GetProcAddress(library, name.as_ptr().cast()),
        };
        let mut task = std::ptr::null_mut();
        if let Some(join) = find(c"AvSetMmThreadCharacteristicsW") {
            let join = std::mem::transmute::<Plain, Join>(join);
            task = join(wide("Pro Audio").as_ptr(), &mut 0);
        }
        if task.is_null() {
            SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        } else if let Some(place) = find(c"AvSetMmThreadPriority") {
            // Drivers use the middle of this class for their callbacks.
            std::mem::transmute::<Plain, Place>(place)(task, AVRT_PRIORITY_LOW);
        }
    }
}

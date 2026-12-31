//! Settings of the running process.

/// Switch transparent huge pages off for this process. Where the host has them
/// on `always`, the kernel charges the container for a whole page of 2 MB as
/// long as any part of it is used, also for what the allocator gave back.
pub fn without_huge_pages() -> bool {
    #[cfg(target_os = "linux")]
    {
        extern "C" {
            fn prctl(option: std::ffi::c_int, ...) -> std::ffi::c_int;
        }
        const PR_SET_THP_DISABLE: std::ffi::c_int = 41;
        let (on, unused): (std::ffi::c_ulong, std::ffi::c_ulong) = (1, 0);
        // SAFETY: takes numbers only and changes a setting of this process.
        unsafe { prctl(PR_SET_THP_DISABLE, on, unused, unused, unused) == 0 }
    }
    #[cfg(not(target_os = "linux"))]
    true
}

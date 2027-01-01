//! Single-instance guard backed by a named Win32 mutex.
//!
//! The daemon creates the mutex `Local\Loop4WinDaemon` (docs/02 §1, §7.1 step 3);
//! a second instance sees `ERROR_ALREADY_EXISTS` and acquirement returns `None`
//! (i.e. "false") so the second process can exit and forward its request through the
//! named pipe instead.
//!
//! The mutex handle is closed when the [`SingleInstance`] guard is dropped, after which
//! the name can be acquired again.

use std::fmt;

use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};

/// Mutex name of the daemon (`Local\` = per-session namespace, docs/02 §1).
pub const DAEMON_MUTEX_NAME: &str = r"Local\Loop4WinDaemon";

// Raw `CreateMutexW` binding.
//
// The `windows` crate gates `CreateMutexW` behind the `Win32_Security` feature (for the
// `SECURITY_ATTRIBUTES` parameter), which `loop-win` does not enable. The binding is
// therefore declared directly against `kernel32`; `bInitialOwner` is passed as a
// `BOOL` (`0` = not owned, the handle is only used as a presence token).
#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateMutexW(
        lp_mutex_attributes: *const core::ffi::c_void,
        b_initial_owner: i32,
        lp_name: *const u16,
    ) -> *mut core::ffi::c_void;
}

/// Held single-instance mutex. Releases the name when dropped.
pub struct SingleInstance {
    handle: HANDLE,
    name: String,
}

impl SingleInstance {
    /// Acquires the daemon mutex ([`DAEMON_MUTEX_NAME`]). Returns `None` when another
    /// instance (in this session) already holds it or when the mutex cannot be created.
    pub fn acquire() -> Option<SingleInstance> {
        Self::acquire_named(DAEMON_MUTEX_NAME)
    }

    /// Acquires the named mutex. Returns `None` when it already exists.
    pub fn acquire_named(name: &str) -> Option<SingleInstance> {
        let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: `wide` is a NUL-terminated UTF-16 string that lives for the duration
        // of the call; null security attributes request the default descriptor.
        let raw = unsafe { CreateMutexW(core::ptr::null(), 0, wide.as_ptr()) };
        if raw.is_null() {
            // SAFETY: `GetLastError` is always safe to call.
            let error = unsafe { GetLastError() };
            tracing::warn!("CreateMutexW({name}) failed: {error:?}");
            return None;
        }
        let handle = HANDLE(raw);
        // `GetLastError` must be read immediately after the successful `CreateMutexW`:
        // `ERROR_ALREADY_EXISTS` means another instance owns the name.
        // SAFETY: `GetLastError` is always safe to call.
        let already_exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        if already_exists {
            // SAFETY: `handle` is a valid handle returned by `CreateMutexW`.
            let _ = unsafe { CloseHandle(handle) };
            return None;
        }
        Some(SingleInstance {
            handle,
            name: name.to_owned(),
        })
    }

    /// The mutex name this guard holds.
    pub fn name(&self) -> &str {
        &self.name
    }
}

impl Drop for SingleInstance {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.handle) };
    }
}

impl fmt::Debug for SingleInstance {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SingleInstance")
            .field("name", &self.name)
            .field("handle", &self.handle.0)
            .finish()
    }
}

/// Free-function form of [`SingleInstance::acquire`]: returns `Some` guard when this
/// process is the first instance, `None` when the daemon mutex already exists.
pub fn acquire() -> Option<SingleInstance> {
    SingleInstance::acquire()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Unique mutex name per test/process so parallel runs cannot collide.
    fn test_mutex_name(tag: &str) -> String {
        format!(r"Local\LoopTest-{tag}-{}", std::process::id())
    }

    #[test]
    fn second_acquisition_returns_none() {
        let name = test_mutex_name("second");
        let first = SingleInstance::acquire_named(&name).expect("first acquisition succeeds");
        assert_eq!(first.name(), name);
        assert!(
            SingleInstance::acquire_named(&name).is_none(),
            "second acquisition of the same mutex must return None"
        );
        drop(first);
    }

    #[test]
    fn release_then_reacquire_succeeds() {
        let name = test_mutex_name("reacquire");
        let first = SingleInstance::acquire_named(&name).expect("first acquisition succeeds");
        drop(first);
        let second =
            SingleInstance::acquire_named(&name).expect("re-acquisition after drop succeeds");
        assert!(SingleInstance::acquire_named(&name).is_none());
        drop(second);
    }

    #[test]
    fn distinct_names_do_not_collide() {
        let name_a = test_mutex_name("distinct-a");
        let name_b = test_mutex_name("distinct-b");
        let guard_a = SingleInstance::acquire_named(&name_a).expect("acquire a");
        let guard_b = SingleInstance::acquire_named(&name_b).expect("acquire b");
        drop(guard_a);
        drop(guard_b);
    }
}

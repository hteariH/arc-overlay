//! Cross-process plumbing between the overlay and the settings window.
use anyhow::Context;
use std::path::Path;
use windows::{
    Win32::{
        Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0},
        System::Threading::{
            CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, OpenEventW, SetEvent,
            WaitForSingleObject,
        },
        UI::WindowsAndMessaging::{
            ASFW_ANY, AllowSetForegroundWindow, FindWindowW, SW_RESTORE, SetForegroundWindow,
            ShowWindow,
        },
    },
    core::HSTRING,
};

/// Signalled by the settings window to make the overlay download map data.
pub const UPDATE_EVENT: &str = "Local\\ArcOverlay.UpdateData";
/// Held by the running settings window so only one exists.
pub const SETTINGS_MUTEX: &str = "Local\\ArcOverlay.Settings";
pub const SETTINGS_TITLE: &str = "ARC Overlay Settings";

/// An auto-reset, initially unsignalled named event.
pub struct NamedEvent(HANDLE);

impl NamedEvent {
    pub fn create(name: &str) -> anyhow::Result<NamedEvent> {
        // SAFETY: plain Win32 call; the returned handle is owned by the NamedEvent.
        let h = unsafe { CreateEventW(None, false, false, &HSTRING::from(name)) }
            .with_context(|| format!("CreateEventW {name}"))?;
        Ok(NamedEvent(h))
    }

    /// True once per signal (the event resets itself).
    pub fn take(&self) -> bool {
        // SAFETY: the handle is valid until Drop.
        unsafe { WaitForSingleObject(self.0, 0) == WAIT_OBJECT_0 }
    }
}

impl Drop for NamedEvent {
    fn drop(&mut self) {
        // SAFETY: we own the handle.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Signals the named event. `Ok(false)` when it does not exist (nobody is listening).
pub fn signal(name: &str) -> anyhow::Result<bool> {
    // SAFETY: plain Win32 calls; the opened handle is closed before returning.
    unsafe {
        let h = match OpenEventW(EVENT_MODIFY_STATE, false, &HSTRING::from(name)) {
            Ok(h) => h,
            Err(e) if e.code() == windows::Win32::Foundation::ERROR_FILE_NOT_FOUND.to_hresult() => {
                return Ok(false);
            }
            Err(e) => return Err(e).with_context(|| format!("OpenEventW {name}")),
        };
        let r = SetEvent(h);
        let _ = CloseHandle(h);
        r.with_context(|| format!("SetEvent {name}"))?;
    }
    Ok(true)
}

/// A named mutex held for the lifetime of the value.
pub struct InstanceLock(HANDLE);

impl InstanceLock {
    /// `None` when another holder already owns the name.
    pub fn acquire(name: &str) -> anyhow::Result<Option<InstanceLock>> {
        // SAFETY: plain Win32 calls; GetLastError is read right after CreateMutexW.
        unsafe {
            let wname = HSTRING::from(name);
            let h = CreateMutexW(None, false, &wname)
                .with_context(|| format!("CreateMutexW {name}"))?;
            if GetLastError() == ERROR_ALREADY_EXISTS {
                let _ = CloseHandle(h);
                return Ok(None);
            }
            Ok(Some(InstanceLock(h)))
        }
    }
}

impl Drop for InstanceLock {
    fn drop(&mut self) {
        // SAFETY: we own the handle.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Brings the top-level window with this exact title to the front. False when there is none.
pub fn focus_window(title: &str) -> bool {
    // SAFETY: plain Win32 calls on a handle just returned by FindWindowW.
    unsafe {
        match FindWindowW(None, &HSTRING::from(title)) {
            Ok(hwnd) if !hwnd.is_invalid() => {
                let _ = ShowWindow(hwnd, SW_RESTORE);
                let _ = SetForegroundWindow(hwnd);
                true
            }
            _ => false,
        }
    }
}

/// Starts `arc-overlay.exe --settings` next to the data.
pub fn spawn_settings(base: &Path) -> anyhow::Result<()> {
    let exe = std::env::current_exe().context("current_exe")?;
    // The new instance may call SetForegroundWindow on an already open settings window;
    // Windows only allows that if we (the foreground-owning process) permit it. Best effort.
    // SAFETY: plain Win32 call without pointers.
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    std::process::Command::new(&exe)
        .arg("--settings")
        .current_dir(base)
        .spawn()
        .with_context(|| format!("starting {} --settings", exe.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique(tag: &str) -> String {
        format!("Local\\ArcOverlayTest.{}.{tag}", std::process::id())
    }

    #[test]
    fn signal_without_listener_is_false() {
        assert!(!signal(&unique("nobody")).unwrap());
    }

    #[test]
    fn event_is_auto_reset() {
        let name = unique("event");
        let ev = NamedEvent::create(&name).unwrap();
        assert!(!ev.take());
        assert!(signal(&name).unwrap());
        assert!(ev.take());
        assert!(!ev.take());
    }

    #[test]
    fn lock_is_exclusive_until_dropped() {
        let name = unique("lock");
        let first = InstanceLock::acquire(&name).unwrap();
        assert!(first.is_some());
        assert!(InstanceLock::acquire(&name).unwrap().is_none());
        drop(first);
        assert!(InstanceLock::acquire(&name).unwrap().is_some());
    }
}

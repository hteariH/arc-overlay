use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM},
        Graphics::Gdi::{
            AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
            CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC,
            HBITMAP, HDC, HGDIOBJ, ReleaseDC, SelectObject,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext},
            Input::{
                GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RID_INPUT,
                RIDEV_INPUTSINK, RIDEV_REMOVE, RIM_TYPEKEYBOARD, RIM_TYPEMOUSE,
                RegisterRawInputDevices,
            },
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetSystemMetrics,
                IsWindow, MSG, PM_REMOVE, PeekMessageW, PostQuitMessage, RI_MOUSE_BUTTON_4_DOWN,
                RI_MOUSE_BUTTON_5_DOWN, RegisterClassW, SM_CXSCREEN, SM_CYSCREEN,
                SW_SHOWNOACTIVATE, SetWindowDisplayAffinity, ShowWindow, TranslateMessage,
                ULW_ALPHA, UpdateLayeredWindow, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
                WINDOW_DISPLAY_AFFINITY, WM_CLOSE, WM_INPUT, WM_KEYDOWN, WM_KEYUP, WM_QUIT,
                WM_SYSKEYDOWN, WM_SYSKEYUP, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
                WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
            },
        },
    },
    core::w,
};

use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};

/// Virtual keys that raise `KEY_TRIGGER` (set by `register_raw_input`).
static MAP_VKS: Mutex<Vec<u16>> = Mutex::new(Vec::new());
static KEY_STATE: Mutex<crate::mapkeys::KeyState> = Mutex::new(crate::mapkeys::KeyState::new());
static KEY_TRIGGER: AtomicBool = AtomicBool::new(false);

/// Side buttons pressed according to a `RAWMOUSE` `usButtonFlags` value.
fn mouse_vks(flags: u32) -> impl Iterator<Item = u16> {
    [
        (RI_MOUSE_BUTTON_4_DOWN, crate::mapkeys::VK_XBUTTON1),
        (RI_MOUSE_BUTTON_5_DOWN, crate::mapkeys::VK_XBUTTON2),
    ]
    .into_iter()
    .filter(move |(flag, _)| flags & flag != 0)
    .map(|(_, vk)| vk)
}

/// Reads one `WM_INPUT` packet; sets `KEY_TRIGGER` on a key-down of a configured key.
/// Never alters or consumes input. Once the mouse is registered this runs for every mouse
/// move (1 kHz+ on gaming mice); the `GetRawInputData` call per packet is cheap and accepted,
/// as no cheaper API exists for sink devices.
unsafe fn handle_raw_input(l: LPARAM) {
    unsafe {
        let hri = HRAWINPUT(l.0 as *mut core::ffi::c_void);
        let header = std::mem::size_of::<RAWINPUTHEADER>() as u32;
        // RAWINPUT is 8-byte aligned; a u64 buffer keeps the cast below valid.
        let mut buf = [0u64; 64];
        let mut size = std::mem::size_of_val(&buf) as u32;
        let n = GetRawInputData(
            hri,
            RID_INPUT,
            Some(buf.as_mut_ptr().cast()),
            &mut size,
            header,
        );
        if n == u32::MAX || n < header {
            return;
        }
        let raw = &*(buf.as_ptr() as *const RAWINPUT);
        if raw.header.dwType == RIM_TYPEMOUSE.0 {
            let flags = u32::from(raw.data.mouse.Anonymous.Anonymous.usButtonFlags);
            // Mouse buttons do not auto-repeat, so every down is a trigger.
            for vk in mouse_vks(flags) {
                if MAP_VKS.lock().is_ok_and(|v| v.contains(&vk)) {
                    KEY_TRIGGER.store(true, Ordering::Relaxed);
                }
            }
            return;
        }
        if raw.header.dwType != RIM_TYPEKEYBOARD.0 {
            return;
        }
        let kb = raw.data.keyboard;
        let down = kb.Message == WM_KEYDOWN || kb.Message == WM_SYSKEYDOWN;
        let up = kb.Message == WM_KEYUP || kb.Message == WM_SYSKEYUP;
        if (down || up)
            && MAP_VKS.lock().is_ok_and(|v| v.contains(&kb.VKey))
            && KEY_STATE.lock().is_ok_and(|mut s| s.event(kb.VKey, down))
        {
            KEY_TRIGGER.store(true, Ordering::Relaxed);
        }
    }
}

pub fn rgba_to_bgra_in_place(buf: &mut [u8]) {
    for px in buf.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
}

unsafe extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        // Close request (e.g. Alt+F4 / taskkill): end the message loop; Overlay's Drop destroys
        // the window. WM_DESTROY itself posts nothing, so Drop and new()'s error rollback don't
        // leave a stray WM_QUIT behind.
        if m == WM_CLOSE {
            PostQuitMessage(0);
            return LRESULT(0);
        }
        if m == WM_INPUT {
            handle_raw_input(l);
            // Fall through: DefWindowProc must see WM_INPUT for Raw Input cleanup.
        }
        DefWindowProcW(h, m, w, l)
    }
}

pub struct Overlay {
    hwnd: HWND,
    mem_dc: HDC,
    bmp: HBITMAP,
    old_bmp: HGDIOBJ,
    bits: *mut u8,
    w: i32,
    h: i32,
    /// Raw Input devices currently registered as `(keyboard, mouse)`.
    raw_devs: std::cell::Cell<(bool, bool)>,
}

impl Overlay {
    pub fn new() -> anyhow::Result<Overlay> {
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let hinst = GetModuleHandleW(None)?;
            let class = w!("ArcOverlayWindow");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: hinst.into(),
                lpszClassName: class,
                ..Default::default()
            };
            RegisterClassW(&wc);
            let (w, h) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
            anyhow::ensure!(w > 0 && h > 0, "invalid primary screen dimensions: {w}x{h}");
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE,
                class,
                w!("arc-overlay"),
                WS_POPUP,
                0,
                0,
                w,
                h,
                None,
                None,
                Some(hinst.into()),
                None,
            )?;
            if let Err(e) = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) {
                let _ = DestroyWindow(hwnd);
                return Err(e.into());
            }
            let screen_dc = GetDC(None);
            let mem_dc = CreateCompatibleDC(Some(screen_dc));
            if !screen_dc.is_invalid() {
                ReleaseDC(None, screen_dc);
            }
            if mem_dc.is_invalid() {
                let _ = DestroyWindow(hwnd);
                anyhow::bail!("CreateCompatibleDC failed");
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // top-down
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let bmp = match CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
            {
                Ok(bmp) if !bits.is_null() => bmp,
                Ok(bmp) => {
                    let _ = DeleteObject(bmp.into());
                    let _ = DeleteDC(mem_dc);
                    let _ = DestroyWindow(hwnd);
                    anyhow::bail!("CreateDIBSection returned null pixel buffer");
                }
                Err(e) => {
                    let _ = DeleteDC(mem_dc);
                    let _ = DestroyWindow(hwnd);
                    return Err(e.into());
                }
            };
            let old_bmp = SelectObject(mem_dc, bmp.into());
            if old_bmp.is_invalid() {
                let _ = DeleteObject(bmp.into());
                let _ = DeleteDC(mem_dc);
                let _ = DestroyWindow(hwnd);
                anyhow::bail!("SelectObject(DIB section) failed");
            }
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            Ok(Overlay {
                hwnd,
                mem_dc,
                bmp,
                old_bmp,
                bits: bits as *mut u8,
                w,
                h,
                raw_devs: std::cell::Cell::new((false, false)),
            })
        }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.w as u32, self.h as u32)
    }

    pub fn present(&mut self, pm: &tiny_skia::Pixmap) {
        assert_eq!((pm.width() as i32, pm.height() as i32), (self.w, self.h));
        unsafe {
            let len = (self.w as usize) * (self.h as usize) * 4;
            let dst = std::slice::from_raw_parts_mut(self.bits, len);
            dst.copy_from_slice(pm.data());
            rgba_to_bgra_in_place(dst);
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let (pt_dst, pt_src) = (POINT { x: 0, y: 0 }, POINT { x: 0, y: 0 });
            let size = SIZE {
                cx: self.w,
                cy: self.h,
            };
            if let Err(e) = UpdateLayeredWindow(
                self.hwnd,
                None,
                Some(&pt_dst),
                Some(&size),
                Some(self.mem_dc),
                Some(&pt_src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            ) {
                log::error!("UpdateLayeredWindow: {e}");
            }
        }
    }

    /// Capture exclusion is on by default; turning it off is only for diagnostics
    /// (examples/overlay_capture_check.rs uses it as a positive control).
    pub fn set_capture_excluded(&self, excluded: bool) -> windows::core::Result<()> {
        let mode: WINDOW_DISPLAY_AFFINITY = if excluded {
            WDA_EXCLUDEFROMCAPTURE
        } else {
            WDA_NONE
        };
        unsafe { SetWindowDisplayAffinity(self.hwnd, mode) }
    }

    /// Passively listens (RIDEV_INPUTSINK: works unfocused, never consumes input) for key-downs
    /// of `vks`; poll with `take_key_trigger`. Callable again to replace the key set: the mouse
    /// is registered only while `vks` contains a mouse button (Mouse4/Mouse5), the keyboard only
    /// while it contains a keyboard key; a device no longer needed is removed (RIDEV_REMOVE).
    /// Returns which devices are registered afterwards as `(keyboard, mouse)`.
    pub fn register_raw_input(&self, vks: &[u16]) -> anyhow::Result<(bool, bool)> {
        if let Ok(mut v) = MAP_VKS.lock() {
            *v = vks.to_vec();
        }
        if let Ok(mut s) = KEY_STATE.lock() {
            s.retain(vks);
        }
        let want = (
            vks.iter().any(|&k| !crate::mapkeys::is_mouse_vk(k)),
            vks.iter().any(|&k| crate::mapkeys::is_mouse_vk(k)),
        );
        let have = self.raw_devs.get();
        let mut dev = Vec::new();
        for (usage, want, have) in [(6u16, want.0, have.0), (2u16, want.1, have.1)] {
            if want {
                dev.push(RAWINPUTDEVICE {
                    usUsagePage: 1,
                    usUsage: usage,
                    dwFlags: RIDEV_INPUTSINK,
                    hwndTarget: self.hwnd,
                });
            } else if have {
                dev.push(RAWINPUTDEVICE {
                    usUsagePage: 1,
                    usUsage: usage,
                    dwFlags: RIDEV_REMOVE,
                    hwndTarget: HWND::default(),
                });
            }
        }
        if dev.is_empty() {
            return Ok(have);
        }
        unsafe {
            RegisterRawInputDevices(&dev, std::mem::size_of::<RAWINPUTDEVICE>() as u32)?;
        }
        self.raw_devs.set(want);
        Ok(want)
    }

    /// True once per configured key press since the last call.
    pub fn take_key_trigger(&self) -> bool {
        KEY_TRIGGER.swap(false, Ordering::Relaxed)
    }

    pub fn pump(&self) -> bool {
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    return false;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        true
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.mem_dc, self.old_bmp);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.mem_dc);
            if IsWindow(Some(self.hwnd)).as_bool() {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn decodes_mouse_side_buttons() {
        use super::{RI_MOUSE_BUTTON_4_DOWN, RI_MOUSE_BUTTON_5_DOWN, mouse_vks};
        assert_eq!(mouse_vks(0).count(), 0);
        assert_eq!(mouse_vks(0x0001).count(), 0); // left button down
        assert_eq!(
            mouse_vks(RI_MOUSE_BUTTON_4_DOWN).collect::<Vec<_>>(),
            [0x05]
        );
        assert_eq!(
            mouse_vks(RI_MOUSE_BUTTON_5_DOWN).collect::<Vec<_>>(),
            [0x06]
        );
        assert_eq!(
            mouse_vks(RI_MOUSE_BUTTON_4_DOWN | RI_MOUSE_BUTTON_5_DOWN).collect::<Vec<_>>(),
            [0x05, 0x06]
        );
    }

    #[test]
    fn swaps_channels() {
        let mut b = [1, 2, 3, 4, 5, 6, 7, 8];
        super::rgba_to_bgra_in_place(&mut b);
        assert_eq!(b, [3, 2, 1, 4, 7, 6, 5, 8]);
    }

    #[test]
    fn swaps_channels_edge_cases() {
        let mut empty: [u8; 0] = [];
        super::rgba_to_bgra_in_place(&mut empty);
        assert!(empty.is_empty());

        // Trailing bytes beyond a full 4-byte pixel are left untouched,
        // and applying the swap twice restores the original bytes.
        let orig = [10, 20, 30, 40, 99, 100];
        let mut buf = orig;
        super::rgba_to_bgra_in_place(&mut buf);
        assert_eq!(buf, [30, 20, 10, 40, 99, 100]);
        super::rgba_to_bgra_in_place(&mut buf);
        assert_eq!(buf, orig);
    }
}

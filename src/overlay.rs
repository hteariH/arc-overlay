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
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetSystemMetrics,
                IsWindow, MSG, PM_REMOVE, PeekMessageW, PostQuitMessage, RegisterClassW,
                SM_CXSCREEN, SM_CYSCREEN, SW_SHOWNOACTIVATE, SetWindowDisplayAffinity, ShowWindow,
                TranslateMessage, ULW_ALPHA, UpdateLayeredWindow, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
                WINDOW_DISPLAY_AFFINITY, WM_CLOSE, WM_QUIT, WNDCLASSW, WS_EX_LAYERED,
                WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
            },
        },
    },
    core::w,
};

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

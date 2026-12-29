use super::preview::Bitmap;
use anyhow::{Result, ensure};
use mirror_input::{
    InputHandle,
    TouchPhase::{Down, Move, Up},
};
use std::ptr::null_mut;
use windows_sys::{
    Win32::{
        Foundation::HWND,
        Graphics::Gdi::*,
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::w,
};

pub struct Window {
    hwnd: HWND,
    pub ready: bool,
    pub retry: bool,
    held: Option<(f64, f64)>,
    pad: bool,
}

impl Window {
    pub fn new(pad: bool) -> Result<Self> {
        let title = if pad {
            w!("Touch pad · 触控板 — Look at iPhone / 请看手机")
        } else {
            w!("AgentMobile · iPhone")
        };
        // SAFETY: process-local window class, static strings, no user data.
        unsafe {
            let instance = windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(null_mut());
            let class = WNDCLASSW {
                lpfnWndProc: Some(DefWindowProcW),
                hInstance: instance,
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                hbrBackground: GetSysColorBrush(COLOR_WINDOW),
                lpszClassName: w!("AgentMobilePreview"),
                ..Default::default()
            };
            ensure!(
                RegisterClassW(&class) != 0,
                "RegisterClass: {}",
                std::io::Error::last_os_error()
            );
            let h = (GetSystemMetrics(SM_CYSCREEN) - 100).clamp(320, 1000);
            let hwnd = CreateWindowExW(
                0,
                class.lpszClassName,
                title,
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                h * 9 / 19,
                h,
                null_mut(),
                null_mut(),
                instance,
                null_mut(),
            );
            ensure!(
                !hwnd.is_null(),
                "CreateWindow: {}",
                std::io::Error::last_os_error()
            );
            Ok(Self {
                hwnd,
                ready: false,
                retry: false,
                held: None,
                pad,
            })
        }
    }

    pub fn touch_status(&mut self, ready: bool, waiting: bool) {
        if !ready && self.held.take().is_some() {
            // SAFETY: release only this preview's mouse capture.
            unsafe {
                if GetCapture() == self.hwnd {
                    ReleaseCapture();
                }
            }
        }
        self.ready = ready;
        if self.pad {
            return;
        }
        let title = if ready {
            w!("AgentMobile · Touch ready / 触控已连接")
        } else if waiting {
            w!("AgentMobile · Connecting touch / 正在连接触控")
        } else {
            w!("AgentMobile · View only / 仅预览 · F8 Retry / 重试触控")
        };
        // SAFETY: static UTF-16 string, owner thread.
        unsafe { SetWindowTextW(self.hwnd, title) };
    }

    pub fn poll(
        &mut self,
        input: Option<&InputHandle>,
        frame: Option<&Bitmap>,
        mut paint: bool,
    ) -> bool {
        let new_picture = paint;
        // SAFETY: all window operations run on its creating thread. GDI copies pixels synchronously.
        unsafe {
            let mut msg = MSG::default();
            let mut rect = Default::default();
            GetClientRect(self.hwnd, &mut rect);
            let (w, h) = (rect.right.max(1), rect.bottom.max(1));
            let (fw, fh) = frame.map_or((9, 19), |f| (f.width, f.height));
            let scale = (w as f64 / fw as f64).min(h as f64 / fh as f64);
            let (dw, dh) = if self.pad {
                (w, h)
            } else {
                ((scale * fw as f64) as i32, (scale * fh as f64) as i32)
            };
            let (left, top) = ((w - dw) / 2, (h - dh) / 2);
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                if msg.message == WM_QUIT || (msg.message == WM_KEYDOWN && msg.wParam == 27) {
                    return false;
                }
                if msg.hwnd == self.hwnd
                    && msg.message == WM_KEYDOWN
                    && msg.wParam == VK_F8 as usize
                    && msg.lParam & (1 << 30) == 0
                    && !self.ready
                    && !self.pad
                {
                    self.retry = true;
                }
                if msg.hwnd == self.hwnd
                    && self.ready
                    && (self.pad || frame.is_some())
                    && let Some(input) = input
                {
                    let x = ((msg.lParam as i16 as i32 - left) as f64) / dw.max(1) as f64;
                    let y = (((msg.lParam >> 16) as i16 as i32 - top) as f64) / dh.max(1) as f64;
                    let point = (x.clamp(0., 1.), y.clamp(0., 1.));
                    match msg.message {
                        WM_LBUTTONDOWN if point == (x, y) => {
                            input.set_frame(fw as u32, fh as u32);
                            SetCapture(self.hwnd);
                            self.held = Some(point);
                            crate::metrics::input(Down);
                            input.touch(Down, x, y);
                        }
                        WM_MOUSEMOVE if self.held.is_some() => {
                            self.held = Some(point);
                            crate::metrics::input(Move);
                            input.touch(Move, point.0, point.1);
                        }
                        WM_LBUTTONUP if self.held.take().is_some() => {
                            crate::metrics::input(Up);
                            input.touch(Up, point.0, point.1);
                            ReleaseCapture();
                        }
                        _ => {}
                    }
                }
                paint |= msg.message == WM_PAINT;
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if IsWindow(self.hwnd) == 0 {
                return false;
            }
            if GetCapture() != self.hwnd
                && let Some(input) = input
                && let Some((x, y)) = self.held.take()
            {
                crate::metrics::input(Up);
                input.touch(Up, x, y)
            }
            if paint && let Some(f) = frame {
                let bmi = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: fw,
                        biHeight: -fh,
                        biPlanes: 1,
                        biBitCount: 32,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let dc = GetDC(self.hwnd);
                // Default monochrome reduction destroys gradients and fine text.
                if (dw < fw || dh < fh) && SetStretchBltMode(dc, HALFTONE) != 0 {
                    SetBrushOrgEx(dc, 0, 0, null_mut());
                } else {
                    SetStretchBltMode(dc, COLORONCOLOR);
                }
                let start = std::time::Instant::now();
                let lines = StretchDIBits(
                    dc,
                    left,
                    top,
                    dw,
                    dh,
                    0,
                    0,
                    fw,
                    fh,
                    f.pixels.as_ptr().cast(),
                    &bmi,
                    DIB_RGB_COLORS,
                    SRCCOPY,
                );
                ReleaseDC(self.hwnd, dc);
                if new_picture {
                    crate::metrics::paint(fw, fh, dw, dh, start.elapsed(), lines > 0);
                }
            }
            true
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: only the owning thread destroys this window.
        unsafe {
            if IsWindow(self.hwnd) != 0 {
                DestroyWindow(self.hwnd);
            }
        }
    }
}

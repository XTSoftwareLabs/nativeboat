//! The image a drag within a window shows by the pointer, as Chromium's
//! drag image: a picture of what is dragged, translucent, in a window of
//! its own that input passes through.

use crate::WindowId;
#[allow(unused_imports)]
use crate::prelude::*;
use crate::wide::wide;
use crate::window::{hwnd, instance, scale};
use core::cell::RefCell;
use core::ptr::{null, null_mut};
use nativeboat_ir::NativeTree;
use windows_sys::Win32::Foundation::{HWND, POINT, SIZE};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, ClientToScreen,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, HBITMAP,
    ReleaseDC, SelectObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, IsWindow, RegisterClassW, SW_SHOWNOACTIVATE,
    SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos, ShowWindow, ULW_ALPHA,
    UpdateLayeredWindow, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

/// Chromium's drag images are three quarters opaque.
const OPACITY: u8 = 191;

/// The image showing: its window, as a number, the window it shows over,
/// and its picture.
#[derive(Debug, Clone)]
struct Shown {
    image: usize,
    window: WindowId,
    picture: Picture,
}

/// A drag's image: premultiplied BGRA pixels, row by row, its size and
/// where the pointer holds it, in device pixels from its top-left corner.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Picture {
    pub(crate) pixels: Vec<u32>,
    pub(crate) size: (i32, i32),
    pub(crate) hold: (i32, i32),
}

impl Picture {
    /// The picture as a top-down 32-bit bitmap as translucent as the image
    /// shows, which the caller deletes; `None` when GDI is out of memory.
    pub(crate) fn translucent_bitmap(&self) -> Option<HBITMAP> {
        let faded: Vec<u32> = self.pixels.iter().map(|pixel| faded(*pixel)).collect();
        bitmap(self.size, &faded)
    }
}

local! {
    static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
}

/// Shows `tree`, `size` CSS pixels, by the pointer at `at` in the client
/// area of `window`, in CSS pixels; the pointer holds it at `offset` from
/// its top-left corner. Replaces the image showing; returns whether one
/// shows, which it does not for an empty image or a window that is gone.
pub fn show_drag_image(
    window: WindowId,
    tree: &NativeTree,
    size: (f32, f32),
    offset: (f32, f32),
    at: (f32, f32),
) -> bool {
    hide_drag_image();
    let Some(owner) = hwnd(window) else {
        return false;
    };
    let scale = scale(window);
    let device = (
        (size.0 * scale).ceil() as i32,
        (size.1 * scale).ceil() as i32,
    );
    let Some(pixels) = crate::render::tree_pixels(tree, scale, device) else {
        return false;
    };
    let image = create(owner);
    if image.is_null() {
        return false;
    }
    let hold = (
        (offset.0 * scale).round() as i32,
        (offset.1 * scale).round() as i32,
    );
    let corner = corner(owner, at, scale, hold);
    picture(image, corner, device, &pixels);
    let picture = Picture {
        pixels,
        size: device,
        hold,
    };
    SHOWN.with_borrow_mut(|slot| {
        *slot = Some(Shown {
            image: image as usize,
            window,
            picture,
        });
    });
    // SAFETY: the image window was just created.
    unsafe { ShowWindow(image, SW_SHOWNOACTIVATE) };
    true
}

/// Moves the image showing to the pointer at `at` in its window's client
/// area, in CSS pixels.
pub fn move_drag_image(at: (f32, f32)) {
    let Some((image, window, hold)) = SHOWN.with_borrow(|slot| {
        slot.as_ref()
            .map(|shown| (shown.image, shown.window, shown.picture.hold))
    }) else {
        return;
    };
    let Some(owner) = hwnd(window) else {
        return;
    };
    let corner = corner(owner, at, scale(window), hold);
    // SAFETY: moving a window that is gone fails harmlessly.
    unsafe {
        SetWindowPos(
            image as HWND,
            null_mut(),
            corner.x,
            corner.y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// Hides the image showing, if one is.
pub fn hide_drag_image() {
    take_picture();
}

/// Hides the image showing and returns its picture, for a drag that
/// leaves the window to show it on; `None` when none shows.
pub(crate) fn take_picture() -> Option<Picture> {
    let shown = SHOWN.with_borrow_mut(Option::take)?;
    let image = shown.image as HWND;
    // SAFETY: the image's window goes with the window it shows over, which
    // owns it; only one still there is destroyed.
    unsafe {
        if IsWindow(image) != 0 {
            DestroyWindow(image);
        }
    }
    Some(shown.picture)
}

/// The screen position of the image's top-left corner with the pointer at
/// `at` in the client area of `owner`.
fn corner(owner: HWND, at: (f32, f32), scale: f32, hold: (i32, i32)) -> POINT {
    let mut point = POINT {
        x: (at.0 * scale).round() as i32,
        y: (at.1 * scale).round() as i32,
    };
    // SAFETY: converts a point of the window's client area.
    unsafe { ClientToScreen(owner, &mut point) };
    POINT {
        x: point.x - hold.0,
        y: point.y - hold.1,
    }
}

/// A translucent window for an image over `owner`, which input passes
/// through and which never takes the focus.
fn create(owner: HWND) -> HWND {
    let class = wide("nativeboat-drag-image");
    let description = WNDCLASSW {
        lpfnWndProc: Some(DefWindowProcW),
        hInstance: instance(),
        lpszClassName: class.as_ptr(),
        ..Default::default()
    };
    // SAFETY: the class name outlives both calls; registering the class
    // again fails harmlessly.
    unsafe {
        RegisterClassW(&description);
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            class.as_ptr(),
            null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            owner,
            null_mut(),
            instance(),
            null(),
        )
    }
}

/// A premultiplied pixel as translucent as drag images show.
fn faded(pixel: u32) -> u32 {
    [0, 8, 16, 24].iter().fold(0, |faded, shift| {
        let channel = (pixel >> shift) & 0xff;
        faded | (((channel * u32::from(OPACITY) + 127) / 255) << shift)
    })
}

/// A top-down 32-bit bitmap of premultiplied BGRA pixels, `size` device
/// pixels, which the caller deletes; `None` when GDI is out of memory.
fn bitmap((width, height): (i32, i32), pixels: &[u32]) -> Option<HBITMAP> {
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..BITMAPINFOHEADER::default()
        },
        ..BITMAPINFO::default()
    };
    let mut bits = null_mut();
    // SAFETY: the section holds `width × height` pixels, as `pixels` does.
    unsafe {
        let bitmap = CreateDIBSection(null_mut(), &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if bitmap.is_null() || bits.is_null() {
            return None;
        }
        core::ptr::copy_nonoverlapping(pixels.as_ptr(), bits.cast::<u32>(), pixels.len());
        Some(bitmap)
    }
}

/// Shows premultiplied BGRA pixels, `size` device pixels, as the picture
/// of a layered window with its top-left corner at `corner`.
fn picture(image: HWND, corner: POINT, (width, height): (i32, i32), pixels: &[u32]) {
    // SAFETY: the GDI objects are released here.
    unsafe {
        let screen = GetDC(null_mut());
        let context = CreateCompatibleDC(screen);
        if let Some(bitmap) = bitmap((width, height), pixels) {
            let previous = SelectObject(context, bitmap);
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: OPACITY,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            UpdateLayeredWindow(
                image,
                screen,
                &corner,
                &SIZE {
                    cx: width,
                    cy: height,
                },
                context,
                &POINT { x: 0, y: 0 },
                0,
                &blend,
                ULW_ALPHA,
            );
            SelectObject(context, previous);
            DeleteObject(bitmap);
        }
        DeleteDC(context);
        ReleaseDC(null_mut(), screen);
    }
}

#[cfg(test)]
mod tests;

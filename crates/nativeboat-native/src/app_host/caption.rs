//! The window controls overlay: the minimize, maximize or restore, and close
//! buttons Electron draws over the top right corner of frameless windows
//! made with `titleBarOverlay`, painted as Electron's caption buttons paint
//! (`win_caption_button.cc`, `win_icon_painter.cc`). A child window shows
//! them and lets the mouse through to its parent, whose hit test answers
//! them as caption buttons: Windows then offers snap layouts over the
//! maximize button, and the parent's non-client mouse messages press them.

use super::{
    BeginPaint, CreateWindowExW, DefWindowProcW, EndPaint, GetClientRect, GetModuleHandleW, Hwnd,
    InvalidateRect, IsZoomed, PaintStruct, PostMessageW, RegisterClassW, SetWindowPos, WinRect,
    WindowClass,
};
use alloc::vec::Vec;
use core::ffi::c_void;
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicUsize, Ordering};

/// The colors and height of a window's caption buttons; what is `None`
/// keeps its earlier value, or the default.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TitleBarOverlay {
    /// The buttons' background, red, green, blue and alpha.
    pub color: Option<[u8; 4]>,
    /// The symbols' color.
    pub symbol_color: Option<[u8; 3]>,
    /// The height of the buttons in dip.
    pub height: Option<f64>,
}

/// The default height, Windows' caption height in dip.
const DEFAULT_HEIGHT: f32 = 30.0;

/// The buttons' widths in dip, left to right: each but the first includes
/// a 1-dip gap before it that its background leaves out.
const WIDTHS: [f64; 3] = [45.0, 46.0, 46.0];

/// Which button: none, minimize, maximize or restore, close.
const NONE: u8 = 0;
const MINIMIZE: u8 = 1;
const MAXIMIZE: u8 = 2;
const CLOSE: u8 = 3;

const HTMINBUTTON: isize = 8;
const HTMAXBUTTON: isize = 9;
const HTCLOSE: isize = 20;
const HTTRANSPARENT: isize = -1;

const WM_CREATE: usize = 0x0001;
const WM_SIZE: u32 = 0x0005;
const WM_PAINT: u32 = 0x000F;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_NCHITTEST: u32 = 0x0084;
const WM_NCMOUSEMOVE: u32 = 0x00A0;
const WM_NCLBUTTONDOWN: u32 = 0x00A1;
const WM_NCLBUTTONUP: u32 = 0x00A2;
const WM_NCLBUTTONDBLCLK: u32 = 0x00A3;
const WM_SYSCOMMAND: u32 = 0x0112;
const WM_NCMOUSELEAVE: u32 = 0x02A2;
const WM_DPICHANGED: u32 = 0x02E0;
const WM_PARENTNOTIFY: u32 = 0x0210;
/// Asks the child to rise above its siblings.
const RAISE: u32 = 0x8000 + 0x51;
const SC_MINIMIZE: usize = 0xF020;
const SC_MAXIMIZE: usize = 0xF030;
const SC_CLOSE: usize = 0xF060;
const SC_RESTORE: usize = 0xF120;
const TME_LEAVE: u32 = 0x2;
const TME_NONCLIENT: u32 = 0x10;
const WS_CHILD: u32 = 0x4000_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
const WS_CLIPSIBLINGS: u32 = 0x0400_0000;
const SWP_NOSIZE: u32 = 0x0001;
const SWP_NOMOVE: u32 = 0x0002;
const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_SHOWWINDOW: u32 = 0x0040;
const SWP_HIDEWINDOW: u32 = 0x0080;
const HWND_TOP: Hwnd = core::ptr::null_mut();

/// What a window keeps about its overlay, by host window slot.
struct Caption {
    /// The child window that shows the buttons; zero for none.
    child: AtomicUsize,
    /// The background as `0xAARRGGBB`.
    color: AtomicU32,
    /// The symbols as `0x00RRGGBB`.
    symbol: AtomicU32,
    /// The height in dip, as `f32` bits.
    height: AtomicU32,
    hovered: AtomicU8,
    pressed: AtomicU8,
    /// Whether full screen hides the buttons.
    hidden: AtomicBool,
}

impl Caption {
    const fn new() -> Self {
        Caption {
            child: AtomicUsize::new(0),
            // Electron's defaults: no background of their own, and the
            // system's button text color.
            color: AtomicU32::new(0),
            symbol: AtomicU32::new(0),
            height: AtomicU32::new(0),
            hovered: AtomicU8::new(NONE),
            pressed: AtomicU8::new(NONE),
            hidden: AtomicBool::new(false),
        }
    }

    fn height(&self) -> f64 {
        f64::from(f32::from_bits(self.height.load(Ordering::Acquire)))
    }
}

static CAPTIONS: [Caption; 32] = [const { Caption::new() }; 32];

static CLASS: AtomicU32 = AtomicU32::new(0);

#[repr(C)]
struct TrackMouse {
    size: u32,
    flags: u32,
    window: Hwnd,
    hover_time: u32,
}

#[repr(C)]
struct BitmapInfo {
    size: u32,
    width: i32,
    height: i32,
    planes: u16,
    bit_count: u16,
    compression: u32,
    size_image: u32,
    x_pixels_per_meter: i32,
    y_pixels_per_meter: i32,
    colors_used: u32,
    colors_important: u32,
}

#[link(name = "user32", kind = "raw-dylib")]
unsafe extern "system" {
    fn GetParent(window: Hwnd) -> Hwnd;
    fn TrackMouseEvent(track: *mut TrackMouse) -> i32;
    fn GetDpiForWindow(window: Hwnd) -> u32;
}

#[link(name = "gdi32", kind = "raw-dylib")]
unsafe extern "system" {
    fn SetDIBitsToDevice(
        dc: *mut c_void,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        source_x: i32,
        source_y: i32,
        start: u32,
        lines: u32,
        bits: *const c_void,
        info: *const BitmapInfo,
        usage: u32,
    ) -> i32;
}

const CLASS_NAME: [u16; 25] = {
    let text = b"NativeboatCaptionButtons\0";
    let mut wide = [0u16; 25];
    let mut index = 0;
    while index < text.len() {
        wide[index] = text[index] as u16;
        index += 1;
    }
    wide
};

fn caption(window: Hwnd) -> Option<&'static Caption> {
    super::frame::slot(window).map(|index| &CAPTIONS[index])
}

/// Whether Windows 11's rounded symbols apply: builds from 22000.
fn rounded_symbols() -> bool {
    // SAFETY: KUSER_SHARED_DATA is mapped read-only into every process at
    // this address; NtBuildNumber, at 0x260, is a u32 on Windows 10 and later.
    let build = unsafe { core::ptr::read_volatile(0x7ffe_0260 as *const u32) };
    (build & 0xffff) >= 22000
}

fn scale_of(window: Hwnd) -> f64 {
    // SAFETY: GetDpiForWindow returns 0 for stale handles.
    let dpi = unsafe { GetDpiForWindow(window) };
    if dpi == 0 { 1.0 } else { f64::from(dpi) / 96.0 }
}

fn round(value: f64) -> i32 {
    crate::float::floor(value + 0.5) as i32
}

/// The buttons' left and right edges in device pixels, from the left of a
/// client area `width` pixels wide.
fn edges(width: i32, scale: f64) -> [(i32, i32); 3] {
    let close = f64::from(width) / scale - WIDTHS[2];
    let maximize = close - WIDTHS[1];
    let minimize = maximize - WIDTHS[0];
    let px = |dip: f64| round(dip * scale);
    [
        (px(minimize), px(maximize)),
        (px(maximize), px(close)),
        (px(close), width),
    ]
}

/// Gives a frameless window caption buttons, or updates them.
pub(super) fn enable(window: Hwnd, overlay: &TitleBarOverlay) {
    let Some(caption) = caption(window) else {
        return;
    };
    if let Some([red, green, blue, alpha]) = overlay.color {
        caption.color.store(
            (u32::from(alpha) << 24)
                | (u32::from(red) << 16)
                | (u32::from(green) << 8)
                | u32::from(blue),
            Ordering::Release,
        );
    }
    if let Some([red, green, blue]) = overlay.symbol_color {
        caption.symbol.store(
            (u32::from(red) << 16) | (u32::from(green) << 8) | u32::from(blue),
            Ordering::Release,
        );
    }
    let height = overlay
        .height
        .filter(|height| height.is_finite() && *height > 0.0)
        .map(|height| height as f32);
    match height {
        Some(height) => caption.height.store(height.to_bits(), Ordering::Release),
        None if caption.height() <= 0.0 => caption
            .height
            .store(DEFAULT_HEIGHT.to_bits(), Ordering::Release),
        None => {}
    }
    if caption.child.load(Ordering::Acquire) == 0 {
        let child = create_child(window);
        caption.child.store(child as usize, Ordering::Release);
    }
    place(window);
}

/// Whether a window shows caption buttons.
pub(super) fn enabled(window: Hwnd) -> bool {
    caption(window).is_some_and(|caption| caption.child.load(Ordering::Acquire) != 0)
}

/// The width and height in dip of the caption buttons a window shows, when
/// it shows them.
pub(super) fn buttons(window: Hwnd) -> Option<(f64, f64)> {
    let caption = caption(window)?;
    (caption.child.load(Ordering::Acquire) != 0 && !caption.hidden.load(Ordering::Acquire))
        .then(|| (WIDTHS.iter().sum(), caption.height()))
}

/// Hides the buttons in full screen and shows them again after.
pub(super) fn set_full_screen(window: Hwnd, full: bool) {
    if let Some(caption) = caption(window) {
        caption.hidden.store(full, Ordering::Release);
        place(window);
    }
}

/// Forgets the buttons of a destroyed window's slot.
pub(super) fn forget(index: usize) {
    if let Some(caption) = CAPTIONS.get(index) {
        caption.child.store(0, Ordering::Release);
        caption.color.store(0, Ordering::Release);
        caption.symbol.store(0, Ordering::Release);
        caption.height.store(0, Ordering::Release);
        caption.hovered.store(NONE, Ordering::Release);
        caption.pressed.store(NONE, Ordering::Release);
        caption.hidden.store(false, Ordering::Release);
    }
}

fn create_child(parent: Hwnd) -> Hwnd {
    // SAFETY: the module handle is process-wide; the class name is static
    // and null-terminated and the procedure follows the window procedure ABI.
    unsafe {
        let instance = GetModuleHandleW(core::ptr::null());
        if CLASS.load(Ordering::Acquire) == 0 {
            let class = WindowClass {
                style: 0,
                procedure: Some(child_procedure),
                class_extra: 0,
                window_extra: 0,
                instance,
                icon: core::ptr::null_mut(),
                cursor: core::ptr::null_mut(),
                background: core::ptr::null_mut(),
                menu_name: core::ptr::null(),
                class_name: CLASS_NAME.as_ptr(),
            };
            CLASS.store(u32::from(RegisterClassW(&class)), Ordering::Release);
        }
        CreateWindowExW(
            0,
            CLASS_NAME.as_ptr(),
            core::ptr::null(),
            WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS,
            0,
            0,
            0,
            0,
            parent,
            core::ptr::null_mut(),
            instance,
            core::ptr::null_mut(),
        )
    }
}

/// Puts the child over the top right corner of its parent's client area,
/// above the page's own children.
fn place(window: Hwnd) {
    let Some(caption) = caption(window) else {
        return;
    };
    let child = caption.child.load(Ordering::Acquire) as Hwnd;
    if child.is_null() {
        return;
    }
    let mut client = WinRect::default();
    // SAFETY: `client` is writable; the window is live.
    unsafe { GetClientRect(window, &mut client) };
    let scale = scale_of(window);
    let buttons = edges(client.right, scale);
    let left = buttons[0].0;
    let height = round(caption.height() * scale);
    let visibility = if caption.hidden.load(Ordering::Acquire) {
        SWP_HIDEWINDOW
    } else {
        SWP_SHOWWINDOW
    };
    // SAFETY: the child is a live window of this thread.
    unsafe {
        SetWindowPos(
            child,
            HWND_TOP,
            left,
            0,
            client.right - left,
            height,
            SWP_NOACTIVATE | visibility,
        );
        InvalidateRect(child, core::ptr::null(), 0);
    }
}

fn repaint(caption: &Caption) {
    let child = caption.child.load(Ordering::Acquire) as Hwnd;
    if !child.is_null() {
        // SAFETY: the child is a live window of this thread.
        unsafe { InvalidateRect(child, core::ptr::null(), 0) };
    }
}

/// The button under a point of the parent's client area, in device pixels.
fn button_at(window: Hwnd, x: i32, y: i32) -> u8 {
    let Some(caption) = caption(window) else {
        return NONE;
    };
    if caption.child.load(Ordering::Acquire) == 0 || caption.hidden.load(Ordering::Acquire) {
        return NONE;
    }
    let scale = scale_of(window);
    if y < 0 || y >= round(caption.height() * scale) {
        return NONE;
    }
    let mut client = WinRect::default();
    // SAFETY: `client` is writable; the window is live.
    unsafe { GetClientRect(window, &mut client) };
    edges(client.right, scale)
        .iter()
        .position(|(left, right)| x >= *left && x < *right)
        .map_or(NONE, |index| index as u8 + 1)
}

/// The hit test code of the caption button under a point of the parent's
/// client area, if one is.
pub(super) fn hit_test(window: Hwnd, x: i32, y: i32) -> Option<isize> {
    match button_at(window, x, y) {
        MINIMIZE => Some(HTMINBUTTON),
        MAXIMIZE => Some(HTMAXBUTTON),
        CLOSE => Some(HTCLOSE),
        _ => None,
    }
}

fn button_of(code: usize) -> u8 {
    match code as isize {
        HTMINBUTTON => MINIMIZE,
        HTMAXBUTTON => MAXIMIZE,
        HTCLOSE => CLOSE,
        _ => NONE,
    }
}

/// Answers the parent's messages the buttons follow: the non-client mouse
/// over them, and size and DPI changes that move them.
pub(super) fn message(window: Hwnd, message: u32, wparam: usize) -> Option<isize> {
    if !matches!(
        message,
        WM_SIZE
            | WM_DPICHANGED
            | WM_NCMOUSEMOVE
            | WM_NCMOUSELEAVE
            | WM_NCLBUTTONDOWN
            | WM_NCLBUTTONDBLCLK
            | WM_NCLBUTTONUP
            | WM_PARENTNOTIFY
    ) || !enabled(window)
    {
        return None;
    }
    let caption = caption(window)?;
    match message {
        WM_SIZE | WM_DPICHANGED => {
            place(window);
            None
        }
        // A page's child window made later goes above the buttons, which
        // rise again once it is made.
        WM_PARENTNOTIFY if wparam & 0xffff == WM_CREATE => {
            let child = caption.child.load(Ordering::Acquire) as Hwnd;
            // SAFETY: the child is a live window of this thread.
            unsafe { PostMessageW(child, RAISE, 0, 0) };
            None
        }
        WM_PARENTNOTIFY => None,
        WM_NCMOUSEMOVE => {
            let button = button_of(wparam);
            if caption.hovered.swap(button, Ordering::AcqRel) != button {
                repaint(caption);
            }
            if button == NONE {
                return None;
            }
            let mut track = TrackMouse {
                size: size_of::<TrackMouse>() as u32,
                flags: TME_LEAVE | TME_NONCLIENT,
                window,
                hover_time: 0,
            };
            // SAFETY: `track` is initialized for this live window.
            unsafe { TrackMouseEvent(&mut track) };
            Some(0)
        }
        WM_NCMOUSELEAVE => {
            let hovered = caption.hovered.swap(NONE, Ordering::AcqRel);
            let pressed = caption.pressed.swap(NONE, Ordering::AcqRel);
            if hovered != NONE || pressed != NONE {
                repaint(caption);
            }
            None
        }
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK => {
            let button = button_of(wparam);
            if button == NONE {
                return None;
            }
            caption.pressed.store(button, Ordering::Release);
            repaint(caption);
            Some(0)
        }
        _ => {
            let button = button_of(wparam);
            let pressed = caption.pressed.swap(NONE, Ordering::AcqRel);
            if pressed != NONE {
                repaint(caption);
            }
            if button == NONE {
                return None;
            }
            if pressed == button {
                // SAFETY: IsZoomed accepts any HWND.
                let maximized = unsafe { IsZoomed(window) } != 0;
                let command = match button {
                    MINIMIZE => SC_MINIMIZE,
                    MAXIMIZE if maximized => SC_RESTORE,
                    MAXIMIZE => SC_MAXIMIZE,
                    _ => SC_CLOSE,
                };
                // As the system's buttons do: the window's own handling of
                // the command (a close the page may refuse) follows.
                // SAFETY: the window is live.
                unsafe { PostMessageW(window, WM_SYSCOMMAND, command, 0) };
            }
            Some(0)
        }
    }
}

unsafe extern "system" fn child_procedure(
    child: Hwnd,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    match message {
        // The mouse belongs to the parent, which answers the buttons.
        WM_NCHITTEST => HTTRANSPARENT,
        WM_ERASEBKGND => 1,
        RAISE => {
            // SAFETY: the child is this live window; the flags keep its
            // geometry and focus.
            unsafe {
                SetWindowPos(
                    child,
                    HWND_TOP,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                )
            };
            0
        }
        WM_PAINT => {
            paint(child);
            0
        }
        // SAFETY: the default procedure handles any message of this window.
        _ => unsafe { DefWindowProcW(child, message, wparam, lparam) },
    }
}

fn paint(child: Hwnd) {
    let mut paint = PaintStruct {
        dc: core::ptr::null_mut(),
        erase: 0,
        paint: WinRect::default(),
        restore: 0,
        incremental: 0,
        reserved: [0; 32],
    };
    // SAFETY: `paint` has the PAINTSTRUCT layout and lives through EndPaint.
    let dc = unsafe { BeginPaint(child, &mut paint) };
    if dc.is_null() {
        return;
    }
    // SAFETY: the child's parent is its host window.
    let window = unsafe { GetParent(child) };
    if let Some(caption) = caption(window) {
        let mut parent = WinRect::default();
        let mut own = WinRect::default();
        // SAFETY: both rectangles are writable; the windows are live.
        unsafe {
            GetClientRect(window, &mut parent);
            GetClientRect(child, &mut own);
        }
        let scale = scale_of(window);
        let offset = parent.right - own.right;
        let mut buttons = edges(parent.right, scale);
        for button in &mut buttons {
            button.0 -= offset;
            button.1 -= offset;
        }
        let color = caption.color.load(Ordering::Acquire);
        let background = super::frame::background(window);
        let symbol = caption.symbol.load(Ordering::Acquire);
        // SAFETY: IsZoomed accepts any HWND.
        let maximized = unsafe { IsZoomed(window) } != 0;
        let look = Look {
            color: [
                (color >> 16) as u8,
                (color >> 8) as u8,
                color as u8,
                (color >> 24) as u8,
            ],
            behind: background,
            symbol: [(symbol >> 16) as u8, (symbol >> 8) as u8, symbol as u8],
            hovered: caption.hovered.load(Ordering::Acquire),
            pressed: caption.pressed.load(Ordering::Acquire),
            maximized,
            rounded: rounded_symbols(),
        };
        let (width, height) = (own.right, own.bottom);
        let pixels = render(width, height, scale, &buttons, &look);
        let info = BitmapInfo {
            size: size_of::<BitmapInfo>() as u32,
            width,
            height: -height,
            planes: 1,
            bit_count: 32,
            compression: 0,
            size_image: 0,
            x_pixels_per_meter: 0,
            y_pixels_per_meter: 0,
            colors_used: 0,
            colors_important: 0,
        };
        // SAFETY: `pixels` holds `width * height` top-down BGRA pixels that
        // `info` describes; the DC is the child's paint DC.
        unsafe {
            SetDIBitsToDevice(
                dc,
                0,
                0,
                width as u32,
                height as u32,
                0,
                0,
                0,
                height as u32,
                pixels.as_ptr().cast(),
                &info,
                0,
            );
        }
    }
    // SAFETY: balances BeginPaint for the same window.
    unsafe { EndPaint(child, &paint) };
}

/// How the buttons look at the moment.
struct Look {
    /// The background, red, green, blue and alpha.
    color: [u8; 4],
    /// The window's color behind a translucent background.
    behind: [u8; 3],
    symbol: [u8; 3],
    hovered: u8,
    pressed: u8,
    maximized: bool,
    /// Windows 11's rounded maximize and restore symbols.
    rounded: bool,
}

fn mix(under: [u8; 3], over: [u8; 3], alpha: f64) -> [u8; 3] {
    let channel = |index: usize| {
        let value = f64::from(under[index]) * (1.0 - alpha) + f64::from(over[index]) * alpha;
        round(value).clamp(0, 255) as u8
    };
    [channel(0), channel(1), channel(2)]
}

/// Chromium's `GetColorWithMaxContrast`: white over dark colors, Google
/// Grey 900 over light ones.
fn readable(color: [u8; 3]) -> [u8; 3] {
    let linear = |channel: u8| {
        let value = f64::from(channel) / 255.0;
        if value <= 0.039_28 {
            value / 12.92
        } else {
            crate::float::pow((value + 0.055) / 1.055, 2.4)
        }
    };
    let luminance =
        0.2126 * linear(color[0]) + 0.7152 * linear(color[1]) + 0.0722 * linear(color[2]);
    // The luminance between white's and Google Grey 900's contrast.
    if luminance < 0.211_692_013_7 {
        [0xff, 0xff, 0xff]
    } else {
        [0x20, 0x21, 0x24]
    }
}

/// The buttons, `width` by `height` device pixels of top-down BGRA, with
/// each button's left and right edges.
fn render(width: i32, height: i32, scale: f64, buttons: &[(i32, i32); 3], look: &Look) -> Vec<u32> {
    let (width, height) = (width.max(0) as usize, height.max(0) as usize);
    let alpha = look.color[3];
    let base = [look.color[0], look.color[1], look.color[2]];
    let background = if alpha == 255 {
        base
    } else {
        mix(look.behind, base, f64::from(alpha) / 255.0)
    };
    let mut pixels: Vec<[u8; 3]> = alloc::vec![background; width * height];
    let gap = round(scale).max(1);
    for (index, (left, right)) in buttons.iter().enumerate() {
        let button = index as u8 + 1;
        let close = button == CLOSE;
        let (over, hovered_alpha, pressed_alpha) = if close {
            ([0xe8, 0x11, 0x23], 0xff, 0x98)
        } else if alpha > 0 {
            // Buttons over a theme color stand out a little more.
            (readable(background), 34, 66)
        } else {
            (readable(background), 0x1a, 0x33)
        };
        let state = if look.pressed == button {
            pressed_alpha
        } else if look.hovered == button {
            hovered_alpha
        } else {
            0
        };
        let start = if index == 0 { *left } else { left + gap };
        if state > 0 {
            let tint = mix(background, over, f64::from(state) / 255.0);
            for y in 0..height {
                for x in start.max(0)..(*right).min(width as i32) {
                    pixels[y * width + x as usize] = tint;
                }
            }
        }
        let active = state > 0;
        let symbol_color = if close && active {
            [0xff, 0xff, 0xff]
        } else {
            look.symbol
        };
        let size = round(10.0 * scale);
        let symbol = Square {
            x: left + (right - left - size) / 2,
            y: (height as i32 - size) / 2,
            size,
        };
        let stroke = round(scale).max(1);
        let coverage = |x: i32, y: i32| -> f64 {
            match button {
                MINIMIZE => minimize(&symbol, stroke, x, y),
                MAXIMIZE if look.maximized => restore(&symbol, stroke, scale, look.rounded, x, y),
                MAXIMIZE => maximize(&symbol, stroke, scale, look.rounded, x, y),
                _ => {
                    let halo = if symbol_color == [0xff, 0xff, 0xff] {
                        0.1
                    } else {
                        0.05
                    };
                    close_mark(&symbol, f64::from(stroke) * (1.0 + halo), x, y)
                }
            }
        };
        for y in symbol.y.max(0)..(symbol.y + symbol.size).min(height as i32) {
            for x in symbol.x.max(0)..(symbol.x + symbol.size).min(width as i32) {
                let amount = coverage(x, y);
                if amount > 0.0 {
                    let pixel = &mut pixels[y as usize * width + x as usize];
                    *pixel = mix(*pixel, symbol_color, amount.min(1.0));
                }
            }
        }
    }
    pixels
        .into_iter()
        .map(|[red, green, blue]| {
            (u32::from(red) << 16) | (u32::from(green) << 8) | u32::from(blue)
        })
        .collect()
}

/// A symbol's square, in device pixels.
struct Square {
    x: i32,
    y: i32,
    size: i32,
}

/// Skia's rounding of an edge without antialiasing: half up.
fn edge(value: f64) -> i32 {
    crate::float::floor(value + 0.5) as i32
}

/// A horizontal line through the square's middle, without antialiasing.
fn minimize(square: &Square, stroke: i32, x: i32, y: i32) -> f64 {
    let middle = f64::from(square.y + square.size / 2);
    let half = f64::from(stroke) / 2.0;
    let covered = y >= edge(middle - half)
        && y < edge(middle + half)
        && x >= square.x
        && x < square.x + square.size;
    if covered { 1.0 } else { 0.0 }
}

/// The two diagonals of the square, without antialiasing (Electron's close
/// symbol keeps its flags'), `width` thick.
fn close_mark(square: &Square, width: f64, x: i32, y: i32) -> f64 {
    let (left, top) = (f64::from(square.x), f64::from(square.y));
    let size = f64::from(square.size);
    let (cx, cy) = (f64::from(x) + 0.5 - left, f64::from(y) + 0.5 - top);
    let reach = width / 2.0 * core::f64::consts::SQRT_2;
    let along = |value: f64| (0.0..=size).contains(&value);
    let first = (cx - cy).abs() <= reach && along((cx + cy) / 2.0);
    let second = (cx + cy - size).abs() <= reach && along((cx - cy + size) / 2.0);
    if first || second { 1.0 } else { 0.0 }
}

/// The signed distance from a point to a rounded rectangle's outline,
/// negative inside, with one radius per corner (top left, top right,
/// bottom right, bottom left).
fn rounded_distance(point: (f64, f64), rect: (f64, f64, f64, f64), radii: [f64; 4]) -> f64 {
    let (left, top, right, bottom) = rect;
    let (cx, cy) = ((left + right) / 2.0, (top + bottom) / 2.0);
    let (dx, dy) = (point.0 - cx, point.1 - cy);
    let radius = match (dx >= 0.0, dy >= 0.0) {
        (false, false) => radii[0],
        (true, false) => radii[1],
        (true, true) => radii[2],
        (false, true) => radii[3],
    };
    let (half_x, half_y) = ((right - left) / 2.0 - radius, (bottom - top) / 2.0 - radius);
    let (qx, qy) = (dx.abs() - half_x, dy.abs() - half_y);
    let outside = crate::float::sqrt(qx.max(0.0) * qx.max(0.0) + qy.max(0.0) * qy.max(0.0));
    outside + qx.max(qy).min(0.0) - radius
}

/// How much of a pixel `inside` covers, sampled 8 by 8.
fn sampled(x: i32, y: i32, inside: impl Fn(f64, f64) -> bool) -> f64 {
    const SAMPLES: i32 = 8;
    let mut count = 0;
    for row in 0..SAMPLES {
        for column in 0..SAMPLES {
            let px = f64::from(x) + (f64::from(column) + 0.5) / f64::from(SAMPLES);
            let py = f64::from(y) + (f64::from(row) + 0.5) / f64::from(SAMPLES);
            if inside(px, py) {
                count += 1;
            }
        }
    }
    f64::from(count) / f64::from(SAMPLES * SAMPLES)
}

/// The square's outline kept within it; on Windows 11 with rounded,
/// antialiased corners.
fn maximize(square: &Square, stroke: i32, scale: f64, rounded: bool, x: i32, y: i32) -> f64 {
    let half = f64::from(stroke) / 2.0;
    let (left, top) = (f64::from(square.x), f64::from(square.y));
    let size = f64::from(square.size);
    let rect = (
        left + half,
        top + half,
        left + size - half,
        top + size - half,
    );
    if !rounded {
        let inside = x >= square.x
            && x < square.x + square.size
            && y >= square.y
            && y < square.y + square.size;
        let border = x < square.x + stroke
            || x >= square.x + square.size - stroke
            || y < square.y + stroke
            || y >= square.y + square.size - stroke;
        return if inside && border { 1.0 } else { 0.0 };
    }
    let radius = crate::float::floor(1.5 * scale);
    sampled(x, y, |px, py| {
        rounded_distance((px, py), rect, [radius; 4]).abs() <= half
    })
}

/// Two overlapping squares: one in front at the bottom left, and of the one
/// behind only its top and right edges.
fn restore(square: &Square, stroke: i32, scale: f64, rounded: bool, x: i32, y: i32) -> f64 {
    let half = f64::from(stroke) / 2.0;
    let (left, top) = (f64::from(square.x), f64::from(square.y));
    let size = f64::from(square.size);
    if !rounded {
        let separation = crate::float::floor(2.0 * scale) as i32;
        let front = Square {
            x: square.x,
            y: square.y + separation,
            size: square.size - separation,
        };
        let in_front =
            x >= front.x && x < front.x + front.size && y >= front.y && y < front.y + front.size;
        let outline = |square: &Square| maximize(square, stroke, scale, false, x, y) > 0.0;
        let behind = Square {
            x: front.x + separation,
            y: front.y - separation,
            size: front.size,
        };
        let covered = outline(&front) || (!in_front && outline(&behind));
        return if covered { 1.0 } else { 0.0 };
    }
    let separation = 2.0 * scale;
    let radius = crate::float::floor(1.5 * scale);
    let front = (
        left + half,
        top + half + separation,
        left + size - half - separation,
        top + size - half,
    );
    let grow = separation - half;
    let clip = (
        front.0 - grow,
        front.1 - grow,
        front.2 + grow,
        front.3 + grow,
    );
    let behind = (
        front.0 + separation,
        front.1 - separation,
        front.2 + separation,
        front.3 - separation,
    );
    sampled(x, y, |px, py| {
        rounded_distance((px, py), front, [radius; 4]).abs() <= half
            || (rounded_distance((px, py), clip, [radius + grow; 4]) > 0.0
                && rounded_distance((px, py), behind, [radius, 2.0 * radius, radius, radius]).abs()
                    <= half)
    })
}

#[cfg(test)]
mod tests;

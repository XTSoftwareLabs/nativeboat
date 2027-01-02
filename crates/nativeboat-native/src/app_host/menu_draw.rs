//! Popup menus drawn as Chromium draws Electron's menus on Windows: white,
//! with 28-pixel rows, 12 pixels above the first row and below the last,
//! labels 20 pixels in, shortcuts and submenu arrows 20 pixels from the
//! right, check and radio marks in a column of their own, and light blue
//! separators. Lengths are device-independent pixels of the owner window.
//!
//! A framed window's menu bar is drawn as Electron draws its own on
//! Windows (`menu_bar.cc`, `submenu_button.cc`): white, 26 pixels tall,
//! with buttons padded 6 pixels on each side of their labels, and its
//! menus drawn as the popups are.

use super::{GdiObject, Hdc, Hwnd, NativeMenuItem, WinRect};
use alloc::vec::Vec;
use core::ffi::c_void;
use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

#[repr(C)]
struct LogFont {
    height: i32,
    width: i32,
    escapement: i32,
    orientation: i32,
    weight: i32,
    italic: u8,
    underline: u8,
    strike_out: u8,
    char_set: u8,
    output_precision: u8,
    clip_precision: u8,
    quality: u8,
    pitch_and_family: u8,
    face: [u16; 32],
}

#[repr(C)]
struct NonClientMetrics {
    size: u32,
    border_width: i32,
    scroll_width: i32,
    scroll_height: i32,
    caption_width: i32,
    caption_height: i32,
    caption_font: LogFont,
    small_caption_width: i32,
    small_caption_height: i32,
    small_caption_font: LogFont,
    menu_width: i32,
    menu_height: i32,
    menu_font: LogFont,
    status_font: LogFont,
    message_font: LogFont,
    padded_border_width: i32,
}

#[repr(C)]
struct MenuInfo {
    size: u32,
    mask: u32,
    style: u32,
    max_height: u32,
    background: GdiObject,
    help: u32,
    data: usize,
}

#[repr(C)]
pub(super) struct MeasureItem {
    kind: u32,
    control: u32,
    item: u32,
    width: u32,
    height: u32,
    data: usize,
}

#[repr(C)]
pub(super) struct DrawItem {
    kind: u32,
    control: u32,
    item: u32,
    action: u32,
    state: u32,
    window: Hwnd,
    dc: Hdc,
    rect: WinRect,
    data: usize,
}

#[link(name = "user32", kind = "raw-dylib")]
unsafe extern "system" {
    fn GetDpiForWindow(window: Hwnd) -> u32;
    fn GetMenu(window: Hwnd) -> *mut c_void;
    fn GetMenuItemRect(window: Hwnd, menu: *mut c_void, item: u32, rect: *mut WinRect) -> i32;
    fn GetWindowDC(window: Hwnd) -> Hdc;
    fn GetSystemMetricsForDpi(index: i32, dpi: u32) -> i32;
    fn SystemParametersInfoForDpi(
        action: u32,
        parameter: u32,
        value: *mut c_void,
        update: u32,
        dpi: u32,
    ) -> i32;
    fn SetMenuInfo(menu: *mut c_void, info: *const MenuInfo) -> i32;
    fn DrawTextW(dc: Hdc, text: *const u16, length: i32, rect: *mut WinRect, format: u32) -> i32;
    fn GetMenuItemCount(menu: *mut c_void) -> i32;
}

#[repr(C)]
struct Message {
    window: Hwnd,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    point: (i32, i32),
}

type HookProc = unsafe extern "system" fn(i32, usize, isize) -> isize;

#[link(name = "user32", kind = "raw-dylib")]
unsafe extern "system" {
    fn SetWindowsHookExW(id: i32, procedure: HookProc, module: *mut c_void, thread: u32) -> isize;
    fn UnhookWindowsHookEx(hook: isize) -> i32;
    fn CallNextHookEx(hook: isize, code: i32, wparam: usize, lparam: isize) -> isize;
}

#[link(name = "kernel32", kind = "raw-dylib")]
unsafe extern "system" {
    fn GetCurrentThreadId() -> u32;
}

const WH_MSGFILTER: i32 = -1;
const MSGF_MENU: i32 = 2;
const WM_KEYDOWN: u32 = 0x0100;
const VK_UP: u32 = 0x26;
const VK_DOWN: u32 = 0x28;
const MF_DISABLED: usize = 0x0002;
const MF_MOUSESELECT: usize = 0x8000;

/// The menu loop's message hook, the arrow key that moved the selection
/// last (0 after other input) and the disabled rows passed over since.
static HOOK: AtomicUsize = AtomicUsize::new(0);
static ARROW: AtomicU32 = AtomicU32::new(0);
static PASSED: AtomicU32 = AtomicU32::new(0);

/// Notes which arrow key, if any, the menu loop handles next.
unsafe extern "system" fn menu_input(code: i32, wparam: usize, lparam: isize) -> isize {
    if code == MSGF_MENU && lparam != 0 {
        // SAFETY: a message filter hook receives the message being handled.
        let message = unsafe { &*(lparam as *const Message) };
        match message.message {
            WM_KEYDOWN => {
                let key = message.wparam as u32;
                ARROW.store(
                    if matches!(key, VK_UP | VK_DOWN) {
                        key
                    } else {
                        0
                    },
                    Ordering::Relaxed,
                );
            }
            // Mouse input selects where the pointer is.
            0x0200..=0x020E => ARROW.store(0, Ordering::Relaxed),
            _ => {}
        }
    }
    // SAFETY: passes the message on to the thread's other hooks.
    unsafe { CallNextHookEx(HOOK.load(Ordering::Relaxed) as isize, code, wparam, lparam) }
}

/// Answers `WM_MENUSELECT`: an arrow key that selected a disabled row moves
/// on past it, as Chromium's menus pass over disabled items.
pub(super) fn menu_select(owner: Hwnd, wparam: usize, lparam: isize) {
    if (active().is_none() && BAR_OPEN.load(Ordering::Acquire) == 0) || lparam == 0 {
        return;
    }
    let flags = wparam >> 16 & 0xffff;
    let arrow = ARROW.load(Ordering::Relaxed);
    if arrow == 0
        || flags & MF_MOUSESELECT != 0
        || flags & (super::MF_GRAYED as usize | MF_DISABLED) == 0
    {
        PASSED.store(0, Ordering::Relaxed);
        return;
    }
    // SAFETY: the menu handle is live while it is shown.
    let rows = unsafe { GetMenuItemCount(lparam as *mut c_void) }.max(0) as u32;
    // A menu of only disabled rows stops somewhere.
    if PASSED.fetch_add(1, Ordering::Relaxed) >= rows {
        return;
    }
    // SAFETY: posts a key to the owner, whose menu loop takes it.
    unsafe { super::PostMessageW(owner, WM_KEYDOWN, arrow as usize, 0) };
}

#[link(name = "gdi32", kind = "raw-dylib")]
unsafe extern "system" {
    fn CreateFontIndirectW(font: *const LogFont) -> GdiObject;
    fn ExcludeClipRect(dc: Hdc, left: i32, top: i32, right: i32, bottom: i32) -> i32;
}

#[repr(C)]
struct StartupInput {
    version: u32,
    callback: usize,
    suppress_thread: i32,
    suppress_codecs: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct PointF {
    x: f32,
    y: f32,
}

#[link(name = "gdiplus", kind = "raw-dylib")]
unsafe extern "system" {
    fn GdiplusStartup(token: *mut usize, input: *const StartupInput, output: *mut c_void) -> i32;
    fn GdiplusShutdown(token: usize);
    fn GdipCreateFromHDC(dc: Hdc, graphics: *mut *mut c_void) -> i32;
    fn GdipDeleteGraphics(graphics: *mut c_void) -> i32;
    fn GdipSetSmoothingMode(graphics: *mut c_void, mode: i32) -> i32;
    fn GdipSetPixelOffsetMode(graphics: *mut c_void, mode: i32) -> i32;
    fn GdipCreatePen1(color: u32, width: f32, unit: i32, pen: *mut *mut c_void) -> i32;
    fn GdipDeletePen(pen: *mut c_void) -> i32;
    fn GdipDrawLines(
        graphics: *mut c_void,
        pen: *mut c_void,
        points: *const PointF,
        count: i32,
    ) -> i32;
    fn GdipDrawEllipse(
        graphics: *mut c_void,
        pen: *mut c_void,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    ) -> i32;
    fn GdipCreateSolidFill(color: u32, brush: *mut *mut c_void) -> i32;
    fn GdipFillEllipse(
        graphics: *mut c_void,
        brush: *mut c_void,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    ) -> i32;
    fn GdipDeleteBrush(brush: *mut c_void) -> i32;
}

const SMOOTHING_ANTI_ALIAS: i32 = 4;
const PIXEL_OFFSET_HALF: i32 = 4;
const UNIT_PIXEL: i32 = 2;

/// Chromium's menu icons: Material Design's 24-unit check, radio buttons
/// and chevron, drawn in a 16-pixel box.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Icon {
    Check,
    RadioOn,
    RadioOff,
    Arrow,
}

impl Icon {
    /// The icon as text, when GDI+ is missing.
    fn text(self) -> u16 {
        match self {
            Icon::Check => 0x2713,
            Icon::RadioOn => 0x25C9,
            Icon::RadioOff => 0x25CB,
            Icon::Arrow => 0x203A,
        }
    }

    /// The center line of a stroked icon, in the icon's 24 units; the
    /// strokes are 2 units wide.
    fn line(self) -> &'static [(f32, f32)] {
        match self {
            Icon::Check => &[(4.12, 12.71), (9.0, 17.59), (20.3, 6.3)],
            Icon::Arrow => &[(9.3, 6.71), (14.59, 12.0), (9.3, 17.29)],
            Icon::RadioOn | Icon::RadioOff => &[],
        }
    }
}

/// Draws an icon with GDI+ in a square box of a device context.
fn draw_icon(dc: Hdc, icon: Icon, left: i32, top: i32, size: i32, color: u32) {
    let argb = 0xff00_0000 | (color & 0xff) << 16 | (color & 0xff00) | (color >> 16 & 0xff);
    let unit = size as f32 / 24.0;
    let at = |x: f32, y: f32| PointF {
        x: left as f32 + x * unit,
        y: top as f32 + y * unit,
    };
    // SAFETY: the graphics, pen and brush are created and deleted here,
    // drawing on the live menu DC.
    unsafe {
        let mut graphics = core::ptr::null_mut();
        if GdipCreateFromHDC(dc, &mut graphics) != 0 {
            return;
        }
        GdipSetSmoothingMode(graphics, SMOOTHING_ANTI_ALIAS);
        GdipSetPixelOffsetMode(graphics, PIXEL_OFFSET_HALF);
        let mut pen = core::ptr::null_mut();
        if GdipCreatePen1(argb, 2.0 * unit, UNIT_PIXEL, &mut pen) == 0 {
            let line: Vec<PointF> = icon.line().iter().map(|(x, y)| at(*x, *y)).collect();
            if line.is_empty() {
                // The ring's center line has a radius of 9 units.
                let corner = at(3.0, 3.0);
                GdipDrawEllipse(graphics, pen, corner.x, corner.y, 18.0 * unit, 18.0 * unit);
            } else {
                GdipDrawLines(graphics, pen, line.as_ptr(), line.len() as i32);
            }
            GdipDeletePen(pen);
        }
        let mut brush = core::ptr::null_mut();
        if icon == Icon::RadioOn && GdipCreateSolidFill(argb, &mut brush) == 0 {
            let corner = at(7.0, 7.0);
            GdipFillEllipse(
                graphics,
                brush,
                corner.x,
                corner.y,
                10.0 * unit,
                10.0 * unit,
            );
            GdipDeleteBrush(brush);
        }
        GdipDeleteGraphics(graphics);
    }
}

const ODT_MENU: u32 = 1;
const ODS_SELECTED: u32 = 0x0001;
const ODS_GRAYED: u32 = 0x0002;
const ODS_DISABLED: u32 = 0x0004;
const ODS_NOACCEL: u32 = 0x0100;
const MF_OWNERDRAW: u32 = 0x0100;
const MIM_STYLE: u32 = 0x0010;
const MIM_BACKGROUND: u32 = 0x0002;
const MNS_NOCHECK: u32 = 0x8000_0000;
const SPI_GETNONCLIENTMETRICS: u32 = 0x0029;
const DT_RIGHT: u32 = 0x0002;
const DT_CENTER: u32 = 0x0001;
const DT_VCENTER: u32 = 0x0004;
const DT_SINGLELINE: u32 = 0x0020;
const DT_NOCLIP: u32 = 0x0100;
const DT_CALCRECT: u32 = 0x0400;
const DT_NOPREFIX: u32 = 0x0800;
const DT_HIDEPREFIX: u32 = 0x0010_0000;
const TRANSPARENT: i32 = 1;
const MNC_EXECUTE: isize = 2;
const MNC_SELECT: isize = 3;

/// Chromium's menu colors, as GDI `COLORREF`s.
const BACKGROUND: u32 = rgb(0xff, 0xff, 0xff);
/// The menu's background as red, green and blue, for its frame.
pub(super) const BACKGROUND_RGB: [u8; 3] = [0xff, 0xff, 0xff];
const LABEL: u32 = rgb(0x1f, 0x1f, 0x1f);
const SECONDARY: u32 = rgb(0x47, 0x47, 0x47);
const DISABLED: u32 = rgb(0x5f, 0x63, 0x68);
const HOVER: u32 = rgb(0xf2, 0xf2, 0xf2);
/// A menu bar button whose menu is open: its ink drop, #7e7e7e at 17.5%.
const OPEN: u32 = rgb(0xe8, 0xe8, 0xe8);
const SEPARATOR: u32 = rgb(0xd3, 0xe3, 0xfd);
const RADIO: u32 = rgb(0x0b, 0x57, 0xd0);

const fn rgb(red: u8, green: u8, blue: u8) -> u32 {
    red as u32 | (green as u32) << 8 | (blue as u32) << 16
}

/// Chromium's menu metrics in device-independent pixels.
const ROW: f64 = 28.0;
const END_PADDING: f64 = 12.0;
const SEPARATOR_HEIGHT: f64 = 17.0;
const SEPARATOR_GAP: f64 = 8.0;
const SIDE_PADDING: f64 = 20.0;
const ICON: f64 = 16.0;
const ICON_GAP: f64 = 12.0;
const SHORTCUT_GAP: f64 = 10.0;
const ARROW_GAP: f64 = 16.0;
const MINIMUM_WIDTH: f64 = 122.0;
/// A menu bar button: 5 pixels above and below a 16-pixel label, 6 to its
/// sides.
const BAR_HEIGHT: f64 = 26.0;
const BAR_PADDING: f64 = 6.0;
/// Where a bar label's line starts as GDI draws it, so that its letters
/// begin 8 pixels down, where Chromium draws them.
const BAR_TEXT_TOP: f64 = 4.0;

/// The widest label and shortcut of a menu and which columns it has, in
/// device pixels, from which every row takes the menu's width.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Columns {
    pub label: i32,
    pub shortcut: i32,
    pub marks: bool,
    pub arrows: bool,
}

/// Device pixels for device-independent ones.
fn px(scale: f64, dip: f64) -> i32 {
    // Lengths are positive: adding a half rounds them.
    (dip * scale + 0.5) as i32
}

impl Columns {
    /// The width of the menu's rows. Shortcuts and submenu arrows end at
    /// the same right edge, so the wider of their columns is kept, as in
    /// Chromium.
    pub(super) fn width(&self, scale: f64) -> i32 {
        let mut width = px(scale, SIDE_PADDING) * 2 + self.label;
        if self.marks {
            width += px(scale, ICON + ICON_GAP);
        }
        let shortcuts = if self.shortcut > 0 {
            px(scale, SHORTCUT_GAP) + self.shortcut
        } else {
            0
        };
        let arrows = if self.arrows {
            px(scale, ARROW_GAP + ICON)
        } else {
            0
        };
        width += shortcuts.max(arrows);
        width.max(px(scale, MINIMUM_WIDTH))
    }
}

/// The size of a menu bar button with a label of a width, in device
/// pixels.
/// A font's average letter width as Windows measures it for menus: the
/// width of the 52 Latin letters over 52, rounded.
fn letter_width(owner: Hwnd, font: &LogFont) -> i32 {
    let letters: Vec<u16> = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ"
        .encode_utf16()
        .collect();
    let mut size = super::WinSize {
        width: 0,
        height: 0,
    };
    // SAFETY: the font and DC are released below, and GDI fails calls on
    // null handles; the text and size are live for the call.
    unsafe {
        let made = CreateFontIndirectW(font);
        let dc = super::GetDC(owner);
        let previous = super::SelectObject(dc, made);
        super::GetTextExtentPoint32W(dc, letters.as_ptr(), letters.len() as i32, &mut size);
        super::SelectObject(dc, previous);
        super::ReleaseDC(owner, dc);
        super::DeleteObject(made);
    }
    (size.width / 26 + 1) / 2
}

/// The height of a drawn menu bar, in device pixels.
pub(super) fn bar_height(scale: f64) -> i32 {
    px(scale, BAR_HEIGHT)
}

pub(super) fn bar_button(scale: f64, label: i32) -> (i32, i32) {
    (label + 2 * px(scale, BAR_PADDING), px(scale, BAR_HEIGHT))
}

/// The height of a row: separators are thinner, and the first and last rows
/// hold the menu's end padding.
pub(super) fn row_height(scale: f64, separator: bool, first: bool, last: bool) -> i32 {
    let mut height = px(scale, if separator { SEPARATOR_HEIGHT } else { ROW });
    if first {
        height += px(scale, END_PADDING);
    }
    if last {
        height += px(scale, END_PADDING);
    }
    height
}

/// The character after a label's single `&`, lowercased, as Windows menus
/// mark access keys.
pub(super) fn access_key(label: &[u16]) -> Option<u16> {
    let mut units = label.iter().copied().take_while(|unit| *unit != 0);
    while let Some(unit) = units.next() {
        if unit == u16::from(b'&') {
            match units.next() {
                Some(next) if next == u16::from(b'&') => {}
                Some(next) => return Some(lower(next)),
                None => return None,
            }
        }
    }
    None
}

fn lower(unit: u16) -> u16 {
    if (u16::from(b'A')..=u16::from(b'Z')).contains(&unit) {
        unit + 32
    } else {
        unit
    }
}

/// The rows a typed character picks, as Chromium's menus pick them: the
/// rows whose access key it is, else the rows whose label starts with it.
pub(super) fn rows_for_key(labels: &[(&[u16], bool)], key: u16) -> Vec<usize> {
    let key = lower(key);
    let enabled = |(index, (_, enabled)): (usize, &(&[u16], bool))| enabled.then_some(index);
    let keyed: Vec<usize> = labels
        .iter()
        .enumerate()
        .filter(|(_, (label, _))| access_key(label) == Some(key))
        .filter_map(enabled)
        .collect();
    if !keyed.is_empty() {
        return keyed;
    }
    labels
        .iter()
        .enumerate()
        .filter(|(_, (label, _))| {
            label
                .iter()
                .copied()
                .find(|unit| *unit != u16::from(b'&'))
                .is_some_and(|unit| unit != 0 && lower(unit) == key)
        })
        .filter_map(enabled)
        .collect()
}

/// A drawn row's data.
struct Row {
    label: Vec<u16>,
    shortcut: Vec<u16>,
    /// The label's width in device pixels.
    width: i32,
    /// Whether the row is a button of a menu bar.
    bar: bool,
    separator: bool,
    submenu: bool,
    enabled: bool,
    checked: bool,
    radio: bool,
    first: bool,
    last: bool,
    menu: usize,
}

/// A drawn menu of the popup: its handle, columns and rows.
struct Menu {
    handle: *mut c_void,
    columns: Columns,
    rows: Vec<usize>,
}

/// The popup being tracked: fonts, scale and the rows its menus draw.
pub(super) struct Popup {
    /// The number before its rows' numbers: a menu bar's carries its
    /// window's slot, so that its rows are told from an open popup's.
    base: usize,
    scale: f64,
    /// The width Windows adds to drawn rows for a check mark.
    check: i32,
    /// The width Windows adds to drawn menu bar buttons: twice the average
    /// width of its menu font's letters.
    bar_extra: i32,
    font: GdiObject,
    /// The GDI+ session that draws marks and arrows as Chromium's vector
    /// icons; without one they are text.
    gdiplus: usize,
    background: GdiObject,
    rows: Vec<Row>,
    menus: Vec<Menu>,
    /// The window the popup or bar belongs to.
    owner: Hwnd,
    /// A bar's open button, by its left and right edges in window
    /// coordinates, whose gray reaches down the rows below Windows' bar.
    open: core::cell::Cell<Option<(i32, i32)>>,
}

static ACTIVE: AtomicUsize = AtomicUsize::new(0);

impl Popup {
    /// Prepares drawing for a popup owned by a window.
    pub(super) fn new(owner: Hwnd) -> Self {
        // SAFETY: the owner is a live window of this thread.
        let dpi = unsafe { GetDpiForWindow(owner) }.max(96);
        let scale = f64::from(dpi) / 96.0;
        const SM_CXMENUCHECK: i32 = 71;
        // SAFETY: reads a system metric for the owner's DPI.
        let check = unsafe { GetSystemMetricsForDpi(SM_CXMENUCHECK, dpi) };
        // SAFETY: an all-zero NONCLIENTMETRICSW is a valid buffer.
        let mut metrics: NonClientMetrics = unsafe { core::mem::zeroed() };
        metrics.size = core::mem::size_of::<NonClientMetrics>() as u32;
        // SAFETY: the buffer is sized as SPI_GETNONCLIENTMETRICS writes it.
        let found = unsafe {
            SystemParametersInfoForDpi(
                SPI_GETNONCLIENTMETRICS,
                metrics.size,
                (&raw mut metrics).cast(),
                0,
                dpi,
            )
        };
        // Chromium's menus use the default UI font, Windows' message font.
        let font = if found != 0 {
            // SAFETY: the font description was filled in above.
            unsafe { CreateFontIndirectW(&metrics.message_font) }
        } else {
            core::ptr::null_mut()
        };
        let mut gdiplus = 0;
        let input = StartupInput {
            version: 1,
            callback: 0,
            suppress_thread: 0,
            suppress_codecs: 1,
        };
        // SAFETY: the startup description is complete; the session ends
        // when the popup is dropped.
        if unsafe { GdiplusStartup(&mut gdiplus, &input, core::ptr::null_mut()) } != 0 {
            gdiplus = 0;
        }
        let bar_extra = if found != 0 {
            2 * letter_width(owner, &metrics.menu_font)
        } else {
            0
        };
        // SAFETY: CreateSolidBrush has no pointer preconditions.
        let background = unsafe { super::CreateSolidBrush(BACKGROUND) };
        Self {
            base: 0,
            scale,
            check,
            bar_extra,
            font,
            gdiplus,
            background,
            rows: Vec::new(),
            menus: Vec::new(),
            owner,
            open: core::cell::Cell::new(None),
        }
    }

    /// Appends drawn rows for menu items to a menu.
    pub(super) fn append(
        &mut self,
        owner: Hwnd,
        menu: *mut c_void,
        items: &[NativeMenuItem],
    ) -> Result<(), u32> {
        self.append_rows(owner, menu, items, false)
    }

    /// Prepares drawing for the menu bar of a window in a host slot.
    pub(super) fn for_bar(owner: Hwnd, slot: usize) -> Self {
        let mut popup = Self::new(owner);
        popup.base = (slot + 1) << BAR_SHIFT;
        popup
    }

    /// Appends a menu bar's buttons, and the rows of their menus, to a bar.
    pub(super) fn append_bar(
        &mut self,
        owner: Hwnd,
        menu: *mut c_void,
        items: &[NativeMenuItem],
    ) -> Result<(), u32> {
        self.append_rows(owner, menu, items, true)
    }

    fn append_rows(
        &mut self,
        owner: Hwnd,
        menu: *mut c_void,
        items: &[NativeMenuItem],
        bar: bool,
    ) -> Result<(), u32> {
        let index = self.menus.len();
        self.menus.push(Menu {
            handle: menu,
            columns: Columns::default(),
            rows: Vec::new(),
        });
        let mut columns = Columns::default();
        let count = items.len();
        for (position, item) in items.iter().enumerate() {
            let label: Vec<u16> = item
                .label
                .iter()
                .copied()
                .take_while(|unit| *unit != 0)
                .collect();
            let shortcut = item.shortcut.clone().unwrap_or_default();
            let width = if item.separator {
                0
            } else {
                self.text_width(owner, &label)
            };
            if !item.separator {
                columns.label = columns.label.max(width);
                if !item.submenu {
                    columns.shortcut = columns.shortcut.max(self.text_width(owner, &shortcut));
                }
                columns.marks |= item.checked || item.radio;
                columns.arrows |= item.submenu;
            }
            // A row's item data is its number, counted from 1.
            self.rows.push(Row {
                label,
                shortcut,
                width,
                bar,
                separator: item.separator,
                submenu: item.submenu,
                enabled: item.enabled,
                checked: item.checked,
                radio: item.radio,
                first: position == 0,
                last: position + 1 == count,
                menu: index,
            });
            let data = self.base + self.rows.len();
            self.menus[index].rows.push(data);
            let mut flags = MF_OWNERDRAW | if item.enabled { 0 } else { super::MF_GRAYED };
            let handle = if item.submenu {
                // SAFETY: CreatePopupMenu has no pointer preconditions.
                let child = unsafe { super::CreatePopupMenu() };
                if child.is_null() {
                    // SAFETY: GetLastError has no preconditions.
                    return Err(unsafe { super::GetLastError() });
                }
                if let Err(error) = self.append(owner, child, &item.children) {
                    // SAFETY: the child menu was created above and is not attached.
                    unsafe { super::DestroyMenu(child) };
                    return Err(error);
                }
                flags |= super::MF_POPUP;
                child as usize
            } else if item.separator {
                // A drawn separator is still one, so keys pass over it.
                flags |= super::MF_SEPARATOR;
                0
            } else {
                usize::from(item.id)
            };
            // SAFETY: the menu is live, and an owner-drawn item's "text" is
            // its item data, the row's number.
            let appended = unsafe { super::AppendMenuW(menu, flags, handle, data as *const u16) };
            if appended == 0 {
                if item.submenu {
                    // SAFETY: AppendMenuW did not attach the child on failure.
                    unsafe { super::DestroyMenu(handle as *mut c_void) };
                }
                // SAFETY: GetLastError has no preconditions.
                return Err(unsafe { super::GetLastError() });
            }
        }
        self.menus[index].columns = columns;
        let info = MenuInfo {
            size: core::mem::size_of::<MenuInfo>() as u32,
            mask: MIM_STYLE | MIM_BACKGROUND,
            style: MNS_NOCHECK,
            max_height: 0,
            background: self.background,
            help: 0,
            data: 0,
        };
        // SAFETY: the menu is live and the description is complete; the
        // brush outlives the popup.
        unsafe { SetMenuInfo(menu, &info) };
        Ok(())
    }

    fn text_width(&self, owner: Hwnd, text: &[u16]) -> i32 {
        if text.is_empty() {
            return 0;
        }
        let mut rect = WinRect::default();
        // SAFETY: the window's DC is released below; the font is live.
        unsafe {
            let dc = super::GetDC(owner);
            if dc.is_null() {
                return 0;
            }
            let previous = super::SelectObject(dc, self.font);
            DrawTextW(
                dc,
                text.as_ptr(),
                text.len() as i32,
                &mut rect,
                DT_CALCRECT | DT_SINGLELINE | DT_HIDEPREFIX,
            );
            super::SelectObject(dc, previous);
            super::ReleaseDC(owner, dc);
        }
        rect.right - rect.left
    }

    /// Makes this popup the one the owner window's messages draw.
    pub(super) fn activate(&self) {
        ACTIVE.store(core::ptr::from_ref(self) as usize, Ordering::Release);
        ARROW.store(0, Ordering::Relaxed);
        PASSED.store(0, Ordering::Relaxed);
        // SAFETY: hooks only this thread's menu loop, until the popup drops.
        let hook = unsafe {
            SetWindowsHookExW(
                WH_MSGFILTER,
                menu_input,
                core::ptr::null_mut(),
                GetCurrentThreadId(),
            )
        };
        HOOK.store(hook as usize, Ordering::Relaxed);
        super::menu_frame::begin();
    }

    fn row(&self, data: usize) -> Option<&Row> {
        self.rows.get(data.checked_sub(self.base + 1)?)
    }
}

impl Drop for Popup {
    fn drop(&mut self) {
        if ACTIVE.load(Ordering::Acquire) == core::ptr::from_ref(self) as usize {
            ACTIVE.store(0, Ordering::Release);
            let hook = HOOK.swap(0, Ordering::Relaxed);
            if hook != 0 {
                // SAFETY: the hook was installed by this popup's activation.
                unsafe { UnhookWindowsHookEx(hook as isize) };
            }
            super::menu_frame::end();
        }
        if self.gdiplus != 0 {
            // SAFETY: the session was started for this popup, whose drawing
            // has ended.
            unsafe { GdiplusShutdown(self.gdiplus) };
        }
        for object in [self.font, self.background] {
            if !object.is_null() {
                // SAFETY: these GDI objects were created for this popup and
                // its menus are no longer shown.
                unsafe { super::DeleteObject(object) };
            }
        }
    }
}

fn active() -> Option<&'static Popup> {
    let popup = ACTIVE.load(Ordering::Acquire);
    // SAFETY: the active popup lives on the stack of the call tracking it,
    // which clears it before returning, and messages arrive on its thread.
    (popup != 0).then(|| unsafe { &*(popup as *const Popup) })
}

/// The bits of a row's number below a menu bar's slot.
const BAR_SHIFT: u32 = 24;

/// Each host window's drawn menu bar, by slot.
static BARS: [AtomicUsize; 32] = [const { AtomicUsize::new(0) }; 32];

/// The slot, counted from 1, of the window whose menu bar's menus are open.
static BAR_OPEN: AtomicUsize = AtomicUsize::new(0);

/// Gives a host slot the drawing of its window's menu bar, or none, and
/// returns the one it had, to drop once its menu is destroyed.
pub(super) fn replace_bar(slot: usize, bar: Option<Popup>) -> Option<Popup> {
    let cell = BARS.get(slot)?;
    let raw = bar.map_or(0, |bar| {
        alloc::boxed::Box::into_raw(alloc::boxed::Box::new(bar)) as usize
    });
    let old = cell.swap(raw, Ordering::AcqRel);
    // SAFETY: each pointer in the table came from `Box::into_raw` and is
    // taken out of it once.
    (old != 0).then(|| *unsafe { alloc::boxed::Box::from_raw(old as *mut Popup) })
}

pub(super) fn bar(slot: usize) -> Option<&'static Popup> {
    let raw = BARS.get(slot)?.load(Ordering::Acquire);
    // SAFETY: a bar stays in the table until replaced, on this thread,
    // never while Windows draws it.
    (raw != 0).then(|| unsafe { &*(raw as *const Popup) })
}

/// The popup or menu bar a row's number belongs to.
fn owner_of(data: usize) -> Option<&'static Popup> {
    match data >> BAR_SHIFT {
        0 => active(),
        slot => bar(slot - 1),
    }
}

/// The popup or menu bar showing a menu.
fn showing(menu: isize) -> Option<(&'static Popup, &'static Menu)> {
    active()
        .into_iter()
        .chain((0..BARS.len()).filter_map(bar))
        .find_map(|popup| {
            let found = popup
                .menus
                .iter()
                .find(|shown| shown.handle as isize == menu)?;
            Some((popup, found))
        })
}

/// The rows between the bottom of Windows' menu bar and the client area, in
/// window coordinates: Windows' border under the bar and the rows that make
/// the bar as tall as Electron's. `None` without a menu bar.
pub(super) fn strip_area(owner: Hwnd) -> Option<WinRect> {
    let mut item = WinRect::default();
    let mut window = WinRect::default();
    let mut client = WinRect::default();
    let mut origin = super::frame::Point { x: 0, y: 0 };
    // SAFETY: the rectangles and point are writable; stale handles fail.
    unsafe {
        let menu = GetMenu(owner);
        if menu.is_null()
            || GetMenuItemRect(owner, menu, 0, &mut item) == 0
            || super::GetWindowRect(owner, &mut window) == 0
        {
            return None;
        }
        super::GetClientRect(owner, &mut client);
        super::ClientToScreen(owner, &mut origin);
    }
    let left = origin.x - window.left;
    let area = WinRect {
        left,
        top: item.bottom - window.top,
        right: left + client.right,
        bottom: origin.y - window.top,
    };
    (area.bottom > area.top && area.right > area.left).then_some(area)
}

/// Fills the rows below a window's menu bar, or a button's part of them.
fn fill_strip(owner: Hwnd, span: Option<(i32, i32)>, color: u32) {
    let Some(mut area) = strip_area(owner) else {
        return;
    };
    if let Some((left, right)) = span {
        area.left = area.left.max(left);
        area.right = area.right.min(right);
    }
    if area.right <= area.left {
        return;
    }
    // SAFETY: the window's DC is released and the brush deleted after the
    // fill.
    unsafe {
        let dc = GetWindowDC(owner);
        if dc.is_null() {
            return;
        }
        let brush = super::CreateSolidBrush(color);
        super::FillRect(dc, &area, brush);
        super::DeleteObject(brush);
        super::ReleaseDC(owner, dc);
    }
}

/// Paints the rows below a drawn menu bar, after Windows painted the
/// window's frame: white, and gray under an open button.
pub(super) fn paint_strip(owner: Hwnd) {
    let Some(slot) = super::window_slot(super::Window(owner as usize)) else {
        return;
    };
    let Some(drawn) = bar(slot) else {
        return;
    };
    fill_strip(owner, None, BACKGROUND);
    if let Some(span) = drawn.open.get() {
        fill_strip(owner, Some(span), OPEN);
    }
}

/// How far a bar's menu moves down so that it opens below the drawn bar, as
/// Electron's do, not below Windows' shorter one: the rows between them
/// when the menu would open at the bottom of Windows' bar, at screen row
/// `y`.
pub(super) fn drop_offset(y: i32) -> i32 {
    let open = BAR_OPEN.load(Ordering::Acquire);
    let Some(drawn) = open.checked_sub(1).and_then(bar) else {
        return 0;
    };
    let owner = drawn.owner;
    let Some(area) = strip_area(owner) else {
        return 0;
    };
    let mut window = WinRect::default();
    // SAFETY: the rectangle is writable.
    unsafe { super::GetWindowRect(owner, &mut window) };
    if y == window.top + area.top {
        area.bottom - area.top
    } else {
        0
    }
}

/// Notes that a window's menu bar opened its menus: they pass over
/// disabled rows and are framed as Chromium's.
pub(super) fn bar_opened(slot: usize) {
    if bar(slot).is_none() || BAR_OPEN.swap(slot + 1, Ordering::AcqRel) != 0 {
        return;
    }
    ARROW.store(0, Ordering::Relaxed);
    PASSED.store(0, Ordering::Relaxed);
    // SAFETY: hooks only this thread's menu loop, until the bar closes.
    let hook = unsafe {
        SetWindowsHookExW(
            WH_MSGFILTER,
            menu_input,
            core::ptr::null_mut(),
            GetCurrentThreadId(),
        )
    };
    HOOK.store(hook as usize, Ordering::Relaxed);
    super::menu_frame::begin();
}

/// Notes that a window's menu bar closed its menus.
pub(super) fn bar_closed(slot: usize) {
    if BAR_OPEN
        .compare_exchange(slot + 1, 0, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let hook = HOOK.swap(0, Ordering::Relaxed);
    if hook != 0 {
        // SAFETY: the hook was installed when the bar opened.
        unsafe { UnhookWindowsHookEx(hook as isize) };
    }
    super::menu_frame::end();
}

/// Answers `WM_MEASUREITEM` for the rows of the active popup and menu bars.
pub(super) fn measure(lparam: isize) -> bool {
    // SAFETY: WM_MEASUREITEM passes a MEASUREITEMSTRUCT.
    let item = unsafe { &mut *(lparam as *mut MeasureItem) };
    if item.kind != ODT_MENU {
        return false;
    }
    let Some(popup) = owner_of(item.data) else {
        return false;
    };
    let Some(row) = popup.row(item.data) else {
        return false;
    };
    if row.bar {
        let (width, height) = bar_button(popup.scale, row.width);
        item.width = (width - popup.bar_extra).max(0) as u32;
        item.height = height as u32;
        return true;
    }
    let columns = popup.menus[row.menu].columns;
    // Windows widens drawn rows by a check mark's width, less a pixel.
    item.width = (columns.width(popup.scale) - (popup.check - 1)).max(0) as u32;
    item.height = row_height(popup.scale, row.separator, row.first, row.last) as u32;
    true
}

/// Answers `WM_DRAWITEM` for the rows of the active popup and menu bars.
pub(super) fn draw(lparam: isize) -> bool {
    // SAFETY: WM_DRAWITEM passes a DRAWITEMSTRUCT.
    let item = unsafe { &*(lparam as *const DrawItem) };
    if item.kind != ODT_MENU {
        return false;
    }
    let Some(popup) = owner_of(item.data) else {
        return false;
    };
    let Some(row) = popup.row(item.data) else {
        return false;
    };
    let scale = popup.scale;
    let columns = popup.menus[row.menu].columns;
    let dc = item.dc;
    let rect = &item.rect;
    let fill = |left: i32, top: i32, right: i32, bottom: i32, color: u32| {
        let area = WinRect {
            left,
            top,
            right,
            bottom,
        };
        // SAFETY: the brush is deleted right after filling the menu's DC.
        unsafe {
            let brush = super::CreateSolidBrush(color);
            super::FillRect(dc, &area, brush);
            super::DeleteObject(brush);
        }
    };
    if row.bar {
        let enabled = row.enabled && item.state & (ODS_GRAYED | ODS_DISABLED) == 0;
        let open = enabled && item.state & ODS_SELECTED != 0;
        fill(
            rect.left,
            rect.top,
            rect.right,
            rect.bottom,
            if open { OPEN } else { BACKGROUND },
        );
        let mut area = WinRect {
            left: rect.left + px(scale, BAR_PADDING),
            top: rect.top + px(scale, BAR_TEXT_TOP),
            right: rect.right,
            bottom: rect.bottom,
        };
        // Access keys are underlined only while the keyboard uses the bar.
        let prefix = if item.state & ODS_NOACCEL != 0 {
            DT_HIDEPREFIX
        } else {
            0
        };
        // Windows reads text it is given even when told it has none, and an
        // empty label has no text to point to: a separator's button shows
        // none.
        if !row.label.is_empty() {
            // SAFETY: the font is live and the label is a valid UTF-16 slice.
            unsafe {
                let previous = super::SelectObject(dc, popup.font);
                super::SetTextColor(dc, if enabled { LABEL } else { DISABLED });
                super::SetBkMode(dc, TRANSPARENT);
                DrawTextW(
                    dc,
                    row.label.as_ptr(),
                    row.label.len() as i32,
                    &mut area,
                    prefix | DT_SINGLELINE | DT_NOCLIP,
                );
                super::SelectObject(dc, previous);
            }
        }
        // The button reaches down the rows below Windows' bar.
        let (left, right) = (rect.left, rect.right);
        if open {
            popup.open.set(Some((left, right)));
        } else if popup.open.get().is_some_and(|(shown, _)| shown == left) {
            popup.open.set(None);
        }
        fill_strip(
            popup.owner,
            Some((left, right)),
            if open { OPEN } else { BACKGROUND },
        );
        return true;
    }
    fill(rect.left, rect.top, rect.right, rect.bottom, BACKGROUND);
    let top = rect.top + if row.first { px(scale, END_PADDING) } else { 0 };
    let bottom = rect.bottom - if row.last { px(scale, END_PADDING) } else { 0 };
    if row.separator {
        // A line across the whole menu, 8 pixels below the row above.
        let y = top + px(scale, SEPARATOR_GAP);
        fill(
            rect.left,
            y,
            rect.right,
            y + px(scale, 1.0).max(1),
            SEPARATOR,
        );
        return true;
    }
    let enabled = row.enabled && item.state & (ODS_GRAYED | ODS_DISABLED) == 0;
    if enabled && item.state & ODS_SELECTED != 0 {
        fill(rect.left, top, rect.right, bottom, HOVER);
    }
    let text = |font: GdiObject, color: u32, units: &[u16], left: i32, right: i32, format: u32| {
        // Empty text has nothing to point to, which Windows would read.
        if units.is_empty() {
            return;
        }
        let mut area = WinRect {
            left,
            top,
            right,
            bottom,
        };
        // SAFETY: the font is live and the text is a valid UTF-16 slice.
        unsafe {
            let previous = super::SelectObject(dc, font);
            super::SetTextColor(dc, color);
            super::SetBkMode(dc, TRANSPARENT);
            DrawTextW(
                dc,
                units.as_ptr(),
                units.len() as i32,
                &mut area,
                format | DT_SINGLELINE | DT_VCENTER | DT_NOCLIP,
            );
            super::SelectObject(dc, previous);
        }
    };
    let mut left = rect.left + px(scale, SIDE_PADDING);
    let right = rect.right - px(scale, SIDE_PADDING);
    let icon = px(scale, ICON);
    let mark = |kind: Icon, color: u32, left: i32| {
        if popup.gdiplus != 0 {
            let middle = (top + bottom) / 2;
            draw_icon(dc, kind, left, middle - icon / 2, icon, color);
            return;
        }
        let (font, unit) = (popup.font, kind.text());
        text(
            font,
            color,
            &[unit],
            left,
            left + icon,
            DT_CENTER | DT_NOPREFIX,
        );
    };
    if columns.marks {
        let color = if enabled { SECONDARY } else { DISABLED };
        match (row.radio, row.checked) {
            // The radio button: a ring, with a dot when chosen.
            (true, checked) => {
                let color = if enabled { RADIO } else { DISABLED };
                if checked {
                    mark(Icon::RadioOn, color, left);
                } else {
                    mark(Icon::RadioOff, color, left);
                }
            }
            (false, true) => mark(Icon::Check, color, left),
            (false, false) => {}
        }
        left += px(scale, ICON + ICON_GAP);
    }
    let label = if enabled { LABEL } else { DISABLED };
    text(popup.font, label, &row.label, left, right, DT_HIDEPREFIX);
    if row.submenu {
        let color = if enabled { SECONDARY } else { DISABLED };
        mark(Icon::Arrow, color, right - icon);
    } else if !row.shortcut.is_empty() {
        let color = if enabled { SECONDARY } else { DISABLED };
        text(
            popup.font,
            color,
            &row.shortcut,
            left,
            right,
            DT_RIGHT | DT_NOPREFIX,
        );
    }
    // Keeps Windows from drawing its own submenu arrow over the row.
    // SAFETY: clips only the menu's DC for the rest of this paint.
    unsafe { ExcludeClipRect(dc, rect.left, rect.top, rect.right, rect.bottom) };
    true
}

/// Answers `WM_MENUCHAR` for the active popup or a menu bar: a typed
/// character runs the only row it picks, or selects the first of several.
pub(super) fn menu_char(wparam: usize, lparam: isize) -> Option<isize> {
    let (popup, menu) = showing(lparam)?;
    let rows: Vec<&Row> = menu
        .rows
        .iter()
        .filter_map(|data| popup.row(*data))
        .collect();
    let labels: Vec<(&[u16], bool)> = rows
        .iter()
        .map(|row| (row.label.as_slice(), row.enabled && !row.separator))
        .collect();
    // SAFETY: the menu handle is live while it is shown.
    let count = unsafe { GetMenuItemCount(menu.handle) };
    let picked = rows_for_key(&labels, (wparam & 0xffff) as u16);
    let index = *picked.first()? as isize;
    if index >= count as isize {
        return None;
    }
    let action = if picked.len() == 1 {
        MNC_EXECUTE
    } else {
        MNC_SELECT
    };
    Some(index | action << 16)
}

#[cfg(test)]
#[path = "menu_draw/tests.rs"]
mod tests;

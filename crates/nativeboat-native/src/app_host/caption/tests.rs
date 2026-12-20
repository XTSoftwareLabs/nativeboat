use super::*;
use crate::app_host::{
    Message, PeekMessageW, WindowOptions, create, destroy_window, lock_host_tests,
};

/// VS Code's dark title bar and symbols, as its windows pass them.
fn dark(hovered: u8, pressed: u8, maximized: bool, rounded: bool) -> Look {
    Look {
        color: [0x19, 0x1a, 0x1b, 255],
        behind: [0, 0, 0],
        symbol: [0x8c, 0x8c, 0x8c],
        hovered,
        pressed,
        maximized,
        rounded,
    }
}

const BACKGROUND: u32 = 0x0019_1a1b;
const SYMBOL: u32 = 0x008c_8c8c;

/// The buttons of a 1024-pixel-wide window at 100%, 34 pixels high.
fn shot(look: &Look) -> (Vec<u32>, impl Fn(&[u32], i32, i32) -> u32 + use<>) {
    let mut buttons = edges(1024, 1.0);
    let left = buttons[0].0;
    for button in &mut buttons {
        button.0 -= left;
        button.1 -= left;
    }
    let width = 1024 - left;
    let pixels = render(width, 34, 1.0, &buttons, look);
    let at = move |pixels: &[u32], x: i32, y: i32| pixels[(y * width + x - left) as usize];
    (pixels, at)
}

#[test]
fn buttons_sit_where_electrons_do() {
    assert_eq!(edges(1024, 1.0), [(887, 932), (932, 978), (978, 1024)]);
    assert_eq!(edges(2048, 2.0), [(1774, 1864), (1864, 1956), (1956, 2048)]);
}

#[test]
fn symbols_match_electrons_pixels() {
    let (pixels, at) = shot(&dark(NONE, NONE, false, false));
    // The minimize line: one row through the middle, ten pixels long.
    assert_eq!(at(&pixels, 904, 17), SYMBOL);
    assert_eq!(at(&pixels, 913, 17), SYMBOL);
    assert_eq!(at(&pixels, 903, 17), BACKGROUND);
    assert_eq!(at(&pixels, 914, 17), BACKGROUND);
    assert_eq!(at(&pixels, 908, 16), BACKGROUND);
    assert_eq!(at(&pixels, 908, 18), BACKGROUND);
    // The maximize square's outline, ten pixels on a side.
    for (x, y) in [
        (950, 12),
        (959, 12),
        (950, 21),
        (959, 21),
        (955, 12),
        (950, 16),
    ] {
        assert_eq!(at(&pixels, x, y), SYMBOL, "{x},{y}");
    }
    assert_eq!(at(&pixels, 955, 16), BACKGROUND);
    assert_eq!(at(&pixels, 949, 12), BACKGROUND);
    // The close mark: one pixel a row on each diagonal, side by side in
    // the middle two rows.
    for row in 0..10 {
        assert_eq!(at(&pixels, 996 + row, 12 + row), SYMBOL);
        assert_eq!(at(&pixels, 1005 - row, 12 + row), SYMBOL);
    }
    assert_eq!(at(&pixels, 997, 12), BACKGROUND);
    assert_eq!(at(&pixels, 1000, 14), BACKGROUND);
    // Nothing above or below the symbols.
    assert_eq!(at(&pixels, 1000, 11), BACKGROUND);
    assert_eq!(at(&pixels, 1000, 22), BACKGROUND);
}

#[test]
fn rounded_symbols_soften_their_corners() {
    let (pixels, at) = shot(&dark(NONE, NONE, false, true));
    let corner = at(&pixels, 950, 12);
    assert!(corner != SYMBOL && corner != BACKGROUND, "{corner:#x}");
    assert_eq!(at(&pixels, 955, 12), SYMBOL);
    assert_eq!(at(&pixels, 955, 16), BACKGROUND);
    let (pixels, at) = shot(&dark(NONE, NONE, true, true));
    // The square in front, two pixels down and in from the right.
    assert_eq!(at(&pixels, 950, 18), SYMBOL);
    assert_eq!(at(&pixels, 953, 21), SYMBOL);
    // The one behind shows only its top and right edges.
    assert_eq!(at(&pixels, 955, 12), SYMBOL);
    assert_eq!(at(&pixels, 959, 16), SYMBOL);
    assert_eq!(at(&pixels, 952, 17), BACKGROUND);
}

#[test]
fn restore_shows_two_squares() {
    let (pixels, at) = shot(&dark(NONE, NONE, true, false));
    // In front: x 950-957, y 14-21.
    assert_eq!(at(&pixels, 950, 14), SYMBOL);
    assert_eq!(at(&pixels, 957, 21), SYMBOL);
    assert_eq!(at(&pixels, 953, 17), BACKGROUND);
    // Behind: its top and right edges, x 952-959, y 12-19.
    assert_eq!(at(&pixels, 952, 12), SYMBOL);
    assert_eq!(at(&pixels, 959, 19), SYMBOL);
    // Its left edge hides behind the square in front.
    assert_eq!(at(&pixels, 952, 16), BACKGROUND);
}

#[test]
fn hovered_and_pressed_buttons_tint_their_backgrounds() {
    let (pixels, at) = shot(&dark(CLOSE, NONE, false, false));
    // Close turns red with a white mark.
    assert_eq!(at(&pixels, 980, 2), 0x00e8_1123);
    assert_eq!(at(&pixels, 996, 12), 0x00ff_ffff);
    // The 1-pixel gap before it keeps the title bar's color.
    assert_eq!(at(&pixels, 978, 2), BACKGROUND);
    assert_eq!(at(&pixels, 890, 2), BACKGROUND);
    let (pixels, at) = shot(&dark(MINIMIZE, NONE, false, false));
    let hovered = at(&pixels, 890, 2);
    let (pixels, at) = shot(&dark(MINIMIZE, MINIMIZE, false, false));
    let pressed = at(&pixels, 890, 2);
    // White over the dark bar: 34 then 66 of 255.
    assert_eq!(hovered, 0x0038_3939);
    assert_eq!(pressed, 0x0055_5556);
    assert_eq!(at(&pixels, 904, 17), SYMBOL);
    let (pixels, at) = shot(&dark(NONE, CLOSE, false, false));
    assert_eq!(at(&pixels, 1000, 2), 0x0094_1520);
}

#[test]
fn light_bars_tint_dark_and_translucent_ones_show_the_window() {
    assert_eq!(readable([0xff, 0xff, 0xff]), [0x20, 0x21, 0x24]);
    assert_eq!(readable([0x19, 0x1a, 0x1b]), [0xff, 0xff, 0xff]);
    let look = Look {
        color: [0xff, 0xff, 0xff, 0],
        behind: [0x10, 0x20, 0x30],
        ..dark(NONE, NONE, false, false)
    };
    let (pixels, at) = shot(&look);
    assert_eq!(at(&pixels, 890, 2), 0x0010_2030);
    let look = Look {
        color: [0xff, 0xff, 0xff, 128],
        ..look
    };
    let (pixels, at) = shot(&look);
    assert_eq!(at(&pixels, 890, 2), 0x0088_9098);
    let look = Look {
        hovered: MAXIMIZE,
        ..dark(NONE, NONE, false, false)
    };
    let look = Look {
        color: [0x19, 0x1a, 0x1b, 0],
        behind: [0x19, 0x1a, 0x1b],
        ..look
    };
    let (pixels, at) = shot(&look);
    // Without a color of their own the buttons tint as the system's: 26.
    assert_eq!(at(&pixels, 940, 2), 0x0030_3132);
}

#[test]
fn frameless_windows_answer_their_buttons() {
    let _lock = lock_host_tests();
    let window = create(&WindowOptions {
        position: Some((-3000.0, -3000.0)),
        size: (600.0, 400.0),
        frame: false,
        show: false,
        title_bar_overlay: Some(TitleBarOverlay {
            color: Some([0x19, 0x1a, 0x1b, 255]),
            symbol_color: Some([0x8c, 0x8c, 0x8c]),
            height: Some(34.0),
        }),
        ..WindowOptions::new(&[])
    })
    .unwrap();
    let hwnd = window.0 as Hwnd;
    assert!(enabled(hwnd));
    // The page has the title bar but for the buttons, as Electron's window
    // controls overlay tells it.
    let (width, _) = crate::app_host::client_size(window).unwrap();
    assert_eq!(
        crate::app_host::titlebar_area(window),
        Some([0.0, 0.0, width - 137.0, 34.0])
    );
    let mut client = WinRect::default();
    // SAFETY: `client` is writable; the window is live.
    unsafe { GetClientRect(hwnd, &mut client) };
    let scale = scale_of(hwnd);
    let right = client.right;
    let inside = |dip: f64| right - round(dip * scale);
    assert_eq!(hit_test(hwnd, inside(10.0), 5), Some(HTCLOSE));
    assert_eq!(hit_test(hwnd, inside(60.0), 5), Some(HTMAXBUTTON));
    assert_eq!(hit_test(hwnd, inside(120.0), 5), Some(HTMINBUTTON));
    assert_eq!(hit_test(hwnd, inside(150.0), 5), None);
    assert_eq!(hit_test(hwnd, inside(10.0), round(40.0 * scale)), None);
    assert_eq!(hit_test(hwnd, inside(10.0), -1), None);
    // The child covers exactly the buttons.
    let child = CAPTIONS[super::super::frame::slot(hwnd).unwrap()]
        .child
        .load(Ordering::Acquire) as Hwnd;
    let mut own = WinRect::default();
    // SAFETY: `own` is writable; the child is live.
    unsafe { GetClientRect(child, &mut own) };
    assert_eq!(own.bottom, round(34.0 * scale));
    assert_eq!(own.right, right - edges(right, scale)[0].0);
    for (message, answer) in [
        (WM_NCHITTEST, HTTRANSPARENT),
        (WM_ERASEBKGND, 1),
        (RAISE, 0),
        (WM_PAINT, 0),
    ] {
        // SAFETY: the child is a live window of this thread; painting draws
        // into its own DC.
        let result = unsafe { child_procedure(child, message, 0, 0) };
        assert_eq!(result, answer);
    }

    // Hovering, pressing and releasing a button asks the window to act.
    let posted = |command: usize| {
        // SAFETY: Message is plain data.
        let mut message: Message = unsafe { core::mem::zeroed() };
        // SAFETY: `message` is writable; the window is this thread's.
        let found = unsafe { PeekMessageW(&mut message, hwnd, WM_SYSCOMMAND, WM_SYSCOMMAND, 1) };
        found != 0 && message.wparam == command
    };
    let state = caption(hwnd).unwrap();
    assert_eq!(message(hwnd, WM_NCMOUSEMOVE, HTCLOSE as usize), Some(0));
    assert_eq!(state.hovered.load(Ordering::Acquire), CLOSE);
    assert_eq!(message(hwnd, WM_NCMOUSEMOVE, 2), None);
    assert_eq!(state.hovered.load(Ordering::Acquire), NONE);
    assert_eq!(message(hwnd, WM_NCLBUTTONDOWN, 2), None);
    assert_eq!(message(hwnd, WM_NCLBUTTONUP, 2), None);
    assert_eq!(message(hwnd, WM_NCLBUTTONDOWN, HTCLOSE as usize), Some(0));
    assert_eq!(state.pressed.load(Ordering::Acquire), CLOSE);
    assert_eq!(message(hwnd, WM_NCLBUTTONUP, HTCLOSE as usize), Some(0));
    assert!(posted(SC_CLOSE));
    // Released over another button, the press does nothing.
    message(hwnd, WM_NCLBUTTONDOWN, HTMINBUTTON as usize);
    message(hwnd, WM_NCLBUTTONUP, HTMAXBUTTON as usize);
    assert!(!posted(SC_MAXIMIZE));
    message(hwnd, WM_NCLBUTTONDBLCLK, HTMINBUTTON as usize);
    message(hwnd, WM_NCLBUTTONUP, HTMINBUTTON as usize);
    assert!(posted(SC_MINIMIZE));
    message(hwnd, WM_NCLBUTTONDOWN, HTMAXBUTTON as usize);
    message(hwnd, WM_NCLBUTTONUP, HTMAXBUTTON as usize);
    assert!(posted(SC_MAXIMIZE));
    message(hwnd, WM_NCMOUSEMOVE, HTMAXBUTTON as usize);
    message(hwnd, WM_NCLBUTTONDOWN, HTMAXBUTTON as usize);
    assert_eq!(message(hwnd, WM_NCMOUSELEAVE, 0), None);
    assert_eq!(state.hovered.load(Ordering::Acquire), NONE);
    assert_eq!(state.pressed.load(Ordering::Acquire), NONE);
    assert_eq!(message(hwnd, WM_NCMOUSELEAVE, 0), None);
    assert_eq!(message(hwnd, WM_PARENTNOTIFY, 1), None);
    assert_eq!(message(hwnd, WM_PARENTNOTIFY, 2), None);
    assert_eq!(message(hwnd, WM_SIZE, 0), None);
    assert_eq!(message(hwnd, 0x0400, 0), None);

    // Updates keep what they leave out; full screen hides the buttons.
    enable(
        hwnd,
        &TitleBarOverlay {
            height: Some(29.0),
            ..TitleBarOverlay::default()
        },
    );
    assert_eq!(state.height(), 29.0);
    assert_eq!(state.color.load(Ordering::Acquire), 0xff19_1a1b);
    enable(hwnd, &TitleBarOverlay::default());
    assert_eq!(state.height(), 29.0);
    set_full_screen(hwnd, true);
    assert_eq!(hit_test(hwnd, inside(10.0), 5), None);
    assert_eq!(buttons(hwnd), None);
    set_full_screen(hwnd, false);
    assert_eq!(hit_test(hwnd, inside(10.0), 5), Some(HTCLOSE));
    destroy_window(window).unwrap();

    // Windows without the overlay have no buttons.
    let plain = create(&WindowOptions {
        frame: false,
        show: false,
        ..WindowOptions::new(&[])
    })
    .unwrap();
    let hwnd = plain.0 as Hwnd;
    assert!(!enabled(hwnd));
    assert_eq!(crate::app_host::titlebar_area(plain), None);
    assert_eq!(hit_test(hwnd, 1, 1), None);
    assert_eq!(message(hwnd, WM_NCMOUSEMOVE, HTCLOSE as usize), None);
    assert!(!crate::app_host::set_title_bar_overlay(
        plain,
        &TitleBarOverlay::default()
    ));
    enable(hwnd, &TitleBarOverlay::default());
    assert_eq!(caption(hwnd).unwrap().height(), f64::from(DEFAULT_HEIGHT));
    assert!(crate::app_host::set_title_bar_overlay(
        plain,
        &TitleBarOverlay::default()
    ));
    destroy_window(plain).unwrap();
    assert!(!crate::app_host::set_title_bar_overlay(
        plain,
        &TitleBarOverlay::default()
    ));
}

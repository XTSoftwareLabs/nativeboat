use super::*;
use crate::tests::support::window;
use nativeboat_css::Color;
use nativeboat_ir::{Corner, DisplayItem, Rect, Surface};
use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::UI::WindowsAndMessaging::{GWL_EXSTYLE, GetWindowLongW, GetWindowRect};

fn image() -> Option<HWND> {
    SHOWN.with_borrow(|slot| slot.as_ref().map(|shown| shown.image as HWND))
}

fn bounds(image: HWND) -> RECT {
    let mut rect = RECT::default();
    // SAFETY: reads the bounds of a live window.
    unsafe { GetWindowRect(image, &mut rect) };
    rect
}

#[test]
fn pictures_of_drag_images_go_with_drags_that_leave_the_window() {
    let window = window();
    let scale = scale(window);
    let tree = NativeTree {
        root: Surface {
            rect: Rect::new(0.0, 0.0, 20.0, 10.0),
            items: vec![DisplayItem::Fill {
                rect: Rect::new(0.0, 0.0, 20.0, 10.0),
                color: Color::rgb(255, 0, 0),
                radii: [Corner::SQUARE; 4],
            }],
            ..Surface::default()
        },
    };
    assert!(take_picture().is_none());
    assert!(show_drag_image(
        window,
        &tree,
        (20.0, 10.0),
        (5.0, 2.0),
        (50.0, 40.0)
    ));
    let shown = image().unwrap();
    // Taking the picture hides the image.
    let picture = take_picture().unwrap();
    // SAFETY: asks whether a window handle is still a window.
    assert_eq!(unsafe { IsWindow(shown) }, 0);
    assert!(take_picture().is_none());
    let size = ((20.0 * scale).ceil() as i32, (10.0 * scale).ceil() as i32);
    assert_eq!(picture.size, size);
    assert_eq!(
        picture.hold,
        ((5.0 * scale).round() as i32, (2.0 * scale).round() as i32)
    );
    assert_eq!(picture.pixels.len(), (size.0 * size.1) as usize);
    assert_eq!(picture.pixels[0], 0xffff_0000);
    // Elsewhere it shows as translucent as in the window.
    let bitmap = picture.translucent_bitmap().unwrap();
    // SAFETY: the bitmap is the caller's to delete.
    unsafe { DeleteObject(bitmap) };
    assert_eq!(faded(0xffff_0000), 0xbfbf_0000);
    assert_eq!(faded(0x8000_0080), 0x6000_0060);
    assert_eq!(faded(0), 0);
    crate::destroy(window);
}

#[test]
fn drag_images_follow_the_pointer_over_their_window_and_let_input_through() {
    let window = window();
    let owner = hwnd(window).unwrap();
    let scale = scale(window);
    let tree = NativeTree {
        root: Surface {
            rect: Rect::new(0.0, 0.0, 20.0, 10.0),
            items: vec![DisplayItem::Fill {
                rect: Rect::new(0.0, 0.0, 20.0, 10.0),
                color: Color::rgb(255, 0, 0),
                radii: [Corner::SQUARE; 4],
            }],
            ..Surface::default()
        },
    };
    let device = |value: f32| (value * scale).round() as i32;
    let mut origin = POINT { x: 0, y: 0 };
    // SAFETY: converts a point of a live window's client area.
    unsafe { ClientToScreen(owner, &mut origin) };

    // The pointer at (50, 40) holds the image 5 to the right and 2 down
    // from its corner.
    assert!(show_drag_image(
        window,
        &tree,
        (20.0, 10.0),
        (5.0, 2.0),
        (50.0, 40.0)
    ));
    let first = image().unwrap();
    let rect = bounds(first);
    assert_eq!(
        (rect.left, rect.top),
        (
            origin.x + device(50.0) - device(5.0),
            origin.y + device(40.0) - device(2.0)
        )
    );
    assert_eq!(
        (rect.right - rect.left, rect.bottom - rect.top),
        ((20.0 * scale).ceil() as i32, (10.0 * scale).ceil() as i32)
    );
    // SAFETY: reads the style of a live window.
    let style = unsafe { GetWindowLongW(first, GWL_EXSTYLE) } as u32;
    assert_eq!(
        style & (WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE),
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE
    );

    // It follows the pointer.
    move_drag_image((60.0, 45.0));
    let rect = bounds(first);
    assert_eq!(
        (rect.left, rect.top),
        (
            origin.x + device(60.0) - device(5.0),
            origin.y + device(45.0) - device(2.0)
        )
    );

    // A new image replaces it.
    assert!(show_drag_image(
        window,
        &tree,
        (20.0, 10.0),
        (0.0, 0.0),
        (10.0, 10.0)
    ));
    let second = image().unwrap();
    // SAFETY: asks whether a window handle is still a window.
    assert_eq!(unsafe { IsWindow(first) }, 0);
    hide_drag_image();
    // SAFETY: as above.
    assert_eq!(unsafe { IsWindow(second) }, 0);
    assert!(image().is_none());
    // With none showing, moving and hiding do nothing.
    move_drag_image((1.0, 1.0));
    hide_drag_image();

    // An empty image shows nothing, nor one over a window that is gone.
    assert!(!show_drag_image(
        window,
        &tree,
        (0.0, 10.0),
        (0.0, 0.0),
        (1.0, 1.0)
    ));
    assert!(image().is_none());
    assert!(!show_drag_image(
        u64::MAX,
        &tree,
        (20.0, 10.0),
        (0.0, 0.0),
        (1.0, 1.0)
    ));

    // The image goes with the window it shows over; moving it then does
    // nothing, and hiding it forgets it.
    assert!(show_drag_image(
        window,
        &tree,
        (20.0, 10.0),
        (0.0, 0.0),
        (1.0, 1.0)
    ));
    let third = image().unwrap();
    crate::destroy(window);
    // SAFETY: as above.
    assert_eq!(unsafe { IsWindow(third) }, 0);
    move_drag_image((2.0, 2.0));
    hide_drag_image();
    assert!(image().is_none());
}

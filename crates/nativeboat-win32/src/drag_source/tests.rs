use super::*;

fn object(items: &[(String, String)]) -> *mut c_void {
    Box::into_raw(Box::new(Object {
        vtable: &DATA_VTABLE,
        references: AtomicU32::new(1),
        iid: IID_DATA_OBJECT,
        contents: formats(items),
    }))
    .cast()
}

fn format(kind: u16) -> FORMATETC {
    FORMATETC {
        cfFormat: kind,
        ptd: null_mut(),
        dwAspect: DVASPECT_CONTENT,
        lindex: -1,
        tymed: TYMED_HGLOBAL as u32,
    }
}

#[test]
fn dragged_text_links_and_html_are_offered_in_global_memory() {
    let items = [
        ("text/plain".to_owned(), "hi".to_owned()),
        (
            "text/uri-list".to_owned(),
            "# comment\nhttps://example.com/\nhttps://b/".to_owned(),
        ),
        ("text/html".to_owned(), "<b>hi</b>".to_owned()),
        ("text/x-other".to_owned(), "ignored".to_owned()),
    ];
    let data = object(&items);
    // SAFETY: the test owns the object and the media it gets.
    unsafe {
        let text = format(CF_UNICODETEXT);
        assert_eq!(query_get_data(data, &text), S_OK);
        let mut medium = STGMEDIUM::default();
        assert_eq!(get_data(data, &text, &mut medium), S_OK);
        let handle = medium.u.hGlobal;
        let pointer = GlobalLock(handle).cast::<u8>();
        let bytes = core::slice::from_raw_parts(pointer, GlobalSize(handle)).to_vec();
        GlobalUnlock(handle);
        assert_eq!(bytes, utf16("hi"));
        ReleaseStgMedium(&mut medium);
        let link = formats(&items[1..2]);
        assert_eq!(link[0].1, utf16("https://example.com/"));
        assert_eq!(
            crate::clipboard::decode_html(&formats(&items[2..3])[0].1),
            "<b>hi</b>"
        );
        // Formats it does not hold, or not in global memory, are refused.
        assert_eq!(query_get_data(data, &format(1)), DV_E_FORMATETC);
        let mut stream = format(CF_UNICODETEXT);
        stream.tymed = 4;
        assert_eq!(query_get_data(data, &stream), DV_E_FORMATETC);
        let mut enumerator = null_mut();
        assert_eq!(enumerate(data, 1, &mut enumerator), S_OK);
        assert!(!enumerator.is_null());
        assert_eq!(enumerate(data, 2, &mut enumerator), E_NOTIMPL);
        assert_eq!(release::<DataObjectVtbl, Formats>(data), 0);
    }
}

/// Global memory holding `bytes`, as a medium.
fn global(bytes: &[u8]) -> STGMEDIUM {
    // SAFETY: the new block is filled while locked.
    unsafe {
        let handle = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
        let pointer = GlobalLock(handle).cast::<u8>();
        core::ptr::copy_nonoverlapping(bytes.as_ptr(), pointer, bytes.len());
        GlobalUnlock(handle);
        STGMEDIUM {
            tymed: TYMED_HGLOBAL as u32,
            u: windows_sys::Win32::System::Com::STGMEDIUM_0 { hGlobal: handle },
            pUnkForRelease: null_mut(),
        }
    }
}

/// The bytes a data object gives for a format.
fn got(data: *mut c_void, kind: u16) -> Vec<u8> {
    let mut medium = STGMEDIUM::default();
    // SAFETY: the test owns the object and the medium it gets.
    unsafe {
        assert_eq!(get_data(data, &format(kind), &mut medium), S_OK);
        let handle = medium.u.hGlobal;
        let pointer = GlobalLock(handle).cast::<u8>();
        let bytes = core::slice::from_raw_parts(pointer, GlobalSize(handle)).to_vec();
        GlobalUnlock(handle);
        ReleaseStgMedium(&mut medium);
        bytes
    }
}

#[test]
fn drags_keep_what_the_shell_stores_in_them_and_give_it_their_image() {
    crate::init().unwrap();
    let data = object(&[("text/plain".to_owned(), "hi".to_owned())]);
    let custom = format(0xc123);
    // SAFETY: the test owns the object and the media it makes.
    unsafe {
        // A medium given to the drag is the drag's to release.
        assert_eq!(set_data(data, &custom, &global(&[1, 2, 3]), 1), S_OK);
        assert_eq!(got(data, 0xc123), [1, 2, 3]);
        // Storing a format again replaces it; a medium the caller keeps
        // stays the caller's.
        let mut kept = global(&[4]);
        assert_eq!(set_data(data, &custom, &kept, 0), S_OK);
        ReleaseStgMedium(&mut kept);
        assert_eq!(got(data, 0xc123), [4]);
        assert_eq!(got(data, CF_UNICODETEXT), utf16("hi"));
        // Only global memory is kept.
        let stream = STGMEDIUM {
            tymed: 4,
            ..STGMEDIUM::default()
        };
        assert_eq!(set_data(data, &custom, &stream, 0), DV_E_TYMED);
        let gone = STGMEDIUM {
            tymed: TYMED_HGLOBAL as u32,
            ..STGMEDIUM::default()
        };
        assert_eq!(set_data(data, &custom, &gone, 0), E_INVALIDARG);
        assert_eq!(set_data(data, core::ptr::null(), &gone, 0), E_POINTER);
        assert_eq!(set_data(data, &custom, core::ptr::null(), 0), E_POINTER);
        // The shell gets the image, or the drag goes on without it; an
        // empty one is not offered.
        show_outside(
            data,
            &crate::drag_image::Picture {
                pixels: vec![0xffff_0000; 4],
                size: (2, 2),
                hold: (1, 1),
            },
        );
        show_outside(
            data,
            &crate::drag_image::Picture {
                pixels: Vec::new(),
                size: (0, 0),
                hold: (0, 0),
            },
        );
        release::<DataObjectVtbl, Formats>(data);
    }
}

#[test]
fn download_urls_of_local_files_drop_the_files_themselves_as_copies() {
    // VS Code's Explorer drags a file as `type:name:url`, its URL encoding
    // the drive's colon.
    let item = |url: &str| {
        [(
            "downloadurl".to_owned(),
            format!("application/octet-stream:a b.ts:{url}"),
        )]
    };
    let offered = formats(&item("file:///c%3A/work/a%20b.ts"));
    assert_eq!(offered.len(), 1);
    assert_eq!(offered[0].0, CF_HDROP);
    let bytes = &offered[0].1;
    assert_eq!(
        &bytes[..20],
        &[20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0]
    );
    let mut names = utf16("c:\\work\\a b.ts");
    names.extend([0, 0]);
    assert_eq!(&bytes[20..], names.as_slice());
    // Moving is copying: the drop leaves the file where it is.
    assert_eq!(effects_for(&offered, "copyMove"), DROPEFFECT_COPY);
    assert_eq!(
        effects_for(&offered, "all"),
        DROPEFFECT_COPY | DROPEFFECT_LINK
    );
    assert_eq!(effects_for(&offered, "link"), DROPEFFECT_LINK);
    let text = formats(&[("text/plain".to_owned(), "x".to_owned())]);
    assert_eq!(effects_for(&text, "move"), DROPEFFECT_MOVE);

    assert_eq!(
        file_path("FILE://server/share/a.txt").as_deref(),
        Some("\\\\server\\share\\a.txt")
    );
    assert_eq!(file_path("file://localhost/D:/x").as_deref(), Some("D:\\x"));
    // Downloads from the web, paths without a drive, malformed escapes,
    // bytes that are not UTF-8 and values without a URL offer nothing.
    for url in [
        "https://example.com/a.ts",
        "file:///home/a.ts",
        "file:///c:/a%2",
        "file:///c:/a%zz",
        "file:///c:/a%ff",
        "file:",
    ] {
        assert!(formats(&item(url)).is_empty(), "{url}");
    }
    assert_eq!(downloaded_file("application/octet-stream:a.ts"), None);
}

#[test]
fn drags_continue_while_the_button_is_held_and_stop_on_escape() {
    assert_eq!(decide(false, MK_LBUTTON), S_OK);
    assert_eq!(decide(false, 0), DRAGDROP_S_DROP);
    assert_eq!(decide(true, MK_LBUTTON), DRAGDROP_S_CANCEL);
    assert_eq!(
        allowed_effects("copyMove"),
        DROPEFFECT_COPY | DROPEFFECT_MOVE
    );
    assert_eq!(
        allowed_effects("uninitialized"),
        DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK
    );
    // Nothing to offer, or nothing allowed, drags nothing.
    assert_eq!(drag_out(&[], "copy"), "none");
    assert_eq!(
        drag_out(&[("text/plain".to_owned(), "x".to_owned())], "none"),
        "none"
    );
}

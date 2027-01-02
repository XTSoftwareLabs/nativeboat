//! Display-media request tests.
use super::*;
use crate::Key;
use alloc::rc::Rc;
use core::cell::RefCell;

fn callable(
    realm: &Realm,
    code: impl Fn(&mut Realm, &[Value]) -> crate::Completion + 'static,
) -> Value {
    Value::Object(realm.function("", 2, false, move |realm, _, args| code(realm, args)))
}

#[cfg(feature = "dom")]
fn streams(realm: &Realm, video: Option<(Value, Value)>) -> Value {
    let streams = realm.object();
    if let Some((id, name)) = video {
        let video = realm.object();
        video.define(Key::name("id"), crate::Property::data(id));
        video.define(Key::name("name"), crate::Property::data(name));
        streams.define(
            Key::name("video"),
            crate::Property::data(Value::Object(video)),
        );
    }
    Value::Object(streams)
}

#[test]
fn display_media_handlers_are_stored_and_removed() {
    let mut realm = Realm::new();
    let handler = callable(&realm, |_, _| Ok(Value::Undefined));
    set_handler(&mut realm, &[handler]).unwrap();
    assert!(realm.electron_display_media.is_some());
    set_handler(&mut realm, &[Value::Null]).unwrap();
    assert!(realm.electron_display_media.is_none());
    let handler = handler_of(&realm);
    set_handler(&mut realm, &[handler]).unwrap();
    set_handler(&mut realm, &[]).unwrap();
    assert!(realm.electron_display_media.is_none());
    assert!(set_handler(&mut realm, &[Value::Number(1.0)]).is_err());
}

fn handler_of(realm: &Realm) -> Value {
    callable(realm, |_, _| Ok(Value::Undefined))
}

#[cfg(feature = "dom")]
#[test]
fn handlers_pick_screens_by_their_desktop_capturer_ids() {
    let mut main = Realm::new();
    // Without a handler there is nothing to ask.
    request(&mut main, 9, 1, "file://", false).unwrap();
    assert_eq!(take_picks(&mut main, 9), [(1, None)]);
    // The request is Electron's, for the window's main frame.
    let (instance, contents) = (main.object(), main.object());
    let frame = main.object();
    contents.define(
        Key::name("mainFrame"),
        crate::Property::data(Value::Object(frame.clone())),
    );
    main.register_electron_window(9, instance, contents);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let record = seen.clone();
    let answer = Rc::new(RefCell::new(Value::Undefined));
    let given = answer.clone();
    let handler = callable(&main, move |realm, args| {
        let request = &args[0];
        let mut fields = Vec::new();
        for name in [
            "securityOrigin",
            "videoRequested",
            "audioRequested",
            "userGesture",
        ] {
            let value = ops::get(realm, request, &Key::name(name))?;
            fields.push(ops::to_string(realm, &value)?.to_rust_lossy());
        }
        let frame = ops::get(realm, request, &Key::name("frame"))?;
        fields.push(alloc::format!("{}", matches!(frame, Value::Object(_))));
        record.borrow_mut().push(fields.join(" "));
        let streams = given.borrow().clone();
        ops::call(realm, &args[1], Value::Undefined, &[streams])
    });
    main.electron_display_media = Some(handler);
    let pick = |main: &mut Realm, window: usize, streams: Value| {
        *answer.borrow_mut() = streams;
        let result = request(main, window, 2, "file://", true);
        (result.is_ok(), take_picks(main, window))
    };
    let screen = streams(
        &main,
        Some((Value::str("screen:0:0"), Value::str("Screen 1"))),
    );
    let (handled, picks) = pick(&mut main, 9, screen);
    assert!(handled);
    let [(2, Some(Some((id, name, width, height))))] = picks.as_slice() else {
        panic!("{picks:?}");
    };
    assert_eq!((id.as_str(), name.as_str()), ("screen:0:0", "Screen 1"));
    assert!(*width > 0 && *height > 0);
    assert_eq!(seen.borrow()[0], "file:// true true true true");
    // Windows the main realm does not know ask without a frame.
    let unnamed = streams(&main, Some((Value::str("screen:0:0"), Value::Undefined)));
    let (_, picks) = pick(&mut main, 4, unnamed);
    assert!(matches!(&picks[..], [(2, Some(Some((_, name, _, _))))] if name == "Entire Screen"));
    assert_eq!(seen.borrow()[1], "file:// true true true false");
    // Other sources are not captured.
    for video in [
        (Value::str("window:12:0"), Value::Undefined),
        (Value::str("screen:64:0"), Value::Undefined),
        (Value::Number(1.0), Value::Undefined),
    ] {
        let other = streams(&main, Some(video));
        assert_eq!(pick(&mut main, 9, other), (true, vec![(2, Some(None))]));
    }
    // Without video the callback throws, as Electron's does.
    let none = streams(&main, None);
    assert_eq!(pick(&mut main, 9, none), (false, vec![(2, Some(None))]));
    assert_eq!(
        pick(&mut main, 9, Value::Undefined),
        (false, vec![(2, Some(None))])
    );
    // A handler that throws before answering picks nothing; one that
    // answers twice is told it may not.
    let throws = callable(&main, |realm, _| Err(realm.throw(ErrorKind::Error, "no")));
    main.electron_display_media = Some(throws);
    assert!(request(&mut main, 9, 3, "", false).is_err());
    assert_eq!(take_picks(&mut main, 9), [(3, Some(None))]);
    let twice = callable(&main, |realm, args| {
        let screen = streams(realm, Some((Value::str("screen:0:0"), Value::Undefined)));
        let answer = [screen];
        ops::call(realm, &args[1], Value::Undefined, &answer)?;
        ops::call(realm, &args[1], Value::Undefined, &answer)
    });
    main.electron_display_media = Some(twice);
    assert!(request(&mut main, 9, 4, "", false).is_err());
    assert_eq!(take_picks(&mut main, 9).len(), 1);
}

#[cfg(feature = "dom")]
#[test]
fn screen_ids_name_display_indexes() {
    assert_eq!(screen_index("screen:0:0"), Some(0));
    assert_eq!(screen_index("screen:12:0"), Some(12));
    assert_eq!(screen_index("window:1:0"), None);
    assert_eq!(screen_index("screen:1"), None);
    assert_eq!(screen_index("screen:x:0"), None);
}

#[test]
fn answers_reach_the_requests_of_their_windows_pages() {
    let mut main = Realm::new();
    main.display_media_picks = vec![
        (9, 1, None),
        (4, 2, Some(None)),
        (
            9,
            3,
            Some(Some(("screen:0:0".into(), "Entire Screen".into(), 8, 6))),
        ),
    ];
    let picks = take_picks(&mut main, 9);
    assert_eq!(main.display_media_picks.len(), 1);
    let mut page = Realm::new();
    let seen = Rc::new(RefCell::new(Vec::new()));
    for id in [1, 3] {
        let record = seen.clone();
        let callback = callable(&page, move |realm, args| {
            let value = args.first().cloned().unwrap_or_default();
            let text = match value {
                Value::Object(_) => {
                    let name = ops::get(realm, &value, &Key::Index(1))?;
                    let height = ops::get(realm, &value, &Key::Index(3))?;
                    let height = ops::to_number(realm, &height)?;
                    alloc::format!("{} {height}", ops::to_string(realm, &name)?.to_rust_lossy())
                }
                other => ops::to_string(realm, &other)?.to_rust_lossy(),
            };
            record.borrow_mut().push(text);
            Ok(Value::Undefined)
        });
        page.page_display_media.push((id, callback));
    }
    for (id, pick) in picks {
        answer(&mut page, id, pick).unwrap();
    }
    // Answers to requests the page no longer waits for are dropped.
    answer(&mut page, 3, Some(None)).unwrap();
    let callback = callable(&page, |_, _| Ok(Value::Undefined));
    page.page_display_media.push((5, callback));
    answer(&mut page, 5, Some(None)).unwrap();
    assert_eq!(*seen.borrow(), ["undefined", "Entire Screen 6"]);
    assert!(page.page_display_media.is_empty());
}

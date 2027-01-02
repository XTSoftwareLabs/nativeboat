//! Display capture as Electron's sessions grant it: a page's
//! `getDisplayMedia` asks the handler `setDisplayMediaRequestHandler`
//! stored, in the main realm, and the handler's callback picks the screen
//! the page captures. Its pick reaches the page's realm with the window's
//! other messages.

use alloc::string::String;
use alloc::vec::Vec;

use crate::{ErrorKind, Realm, Thrown, Value, ops};

/// A screen a page captures: its `desktopCapturer` id, its name, and its
/// width and height in device pixels.
pub(crate) type Source = (String, String, u32, u32);

/// What a request's handler answered: `None` when there is no handler,
/// `Some(None)` when it picked nothing.
pub(crate) type Pick = Option<Option<Source>>;

/// `session.setDisplayMediaRequestHandler(handler)`: a function handles the
/// requests of every window, whose contents share the session; `null`
/// removes it.
pub(crate) fn set_handler(realm: &mut Realm, args: &[Value]) -> Result<Value, Thrown> {
    let handler = args.first().cloned().unwrap_or_default();
    realm.electron_display_media = if crate::array_builtin::is_callable(&handler) {
        Some(handler)
    } else if matches!(handler, Value::Null | Value::Undefined) {
        None
    } else {
        return Err(realm.throw(ErrorKind::Type, "Error processing argument at index 0"));
    };
    Ok(Value::Undefined)
}

/// Asks the handler for the screen a window's page captures. The request
/// `id` is the page's; `origin` is its document's.
#[cfg(feature = "dom")]
pub(crate) fn request(
    main: &mut Realm,
    window: usize,
    id: u32,
    origin: &str,
    audio: bool,
) -> Result<(), Thrown> {
    let Some(handler) = main.electron_display_media.clone() else {
        main.display_media_picks.push((window, id, None));
        return Ok(());
    };
    let request = main.object();
    let frame = match main.electron_web_contents(window) {
        Some(contents) => ops::get(
            main,
            &Value::Object(contents),
            &crate::Key::name("mainFrame"),
        )?,
        None => Value::Null,
    };
    for (name, value) in [
        ("frame", frame),
        ("securityOrigin", Value::str(origin)),
        ("videoRequested", Value::Boolean(true)),
        ("audioRequested", Value::Boolean(audio)),
        ("userGesture", Value::Boolean(true)),
    ] {
        request.define(crate::Key::name(name), crate::Property::data(value));
    }
    let answered = alloc::rc::Rc::new(core::cell::Cell::new(false));
    let once = answered.clone();
    let callback = main.function("", 1, false, move |main, _, args| {
        if once.replace(true) {
            return Err(main.throw(ErrorKind::Error, "callback() may only be called once"));
        }
        let streams = args.first().cloned().unwrap_or_default();
        let video = match streams {
            Value::Object(_) => ops::get(main, &streams, &crate::Key::name("video"))?,
            _ => Value::Undefined,
        };
        let source = match video {
            Value::Object(_) => source(main, &video)?,
            _ => None,
        };
        let missing = source.is_none() && !matches!(video, Value::Object(_));
        main.display_media_picks.push((window, id, Some(source)));
        if missing {
            return Err(main.throw(
                ErrorKind::Type,
                "Video was requested, but no video stream was provided",
            ));
        }
        Ok(Value::Undefined)
    });
    let handled = ops::call(
        main,
        &handler,
        Value::Undefined,
        &[Value::Object(request), Value::Object(callback)],
    );
    if handled.is_err() && !answered.replace(true) {
        main.display_media_picks.push((window, id, Some(None)));
    }
    handled.map(drop)
}

/// The screen a `desktopCapturer` source names, as `screen:<index>:0`;
/// `None` for other sources, which are not captured.
#[cfg(feature = "dom")]
fn source(main: &mut Realm, video: &Value) -> Result<Option<Source>, Thrown> {
    let id = ops::get(main, video, &crate::Key::name("id"))?;
    let name = ops::get(main, video, &crate::Key::name("name"))?;
    let Value::String(id) = id else {
        return Ok(None);
    };
    let id = id.to_rust_lossy();
    let Some(area) = screen_index(&id).and_then(crate::electron_screen::screen_area) else {
        return Ok(None);
    };
    let name = match name {
        Value::String(name) => name.to_rust_lossy(),
        _ => String::from("Entire Screen"),
    };
    Ok(Some((id, name, area.2.max(0) as u32, area.3.max(0) as u32)))
}

/// The display index of a screen source's id.
#[cfg(feature = "dom")]
pub(crate) fn screen_index(id: &str) -> Option<usize> {
    let rest = id.strip_prefix("screen:")?;
    let (index, _) = rest.split_once(':')?;
    index.parse().ok()
}

/// The answers for a window's page, in the order they were given.
pub(crate) fn take_picks(main: &mut Realm, window: usize) -> Vec<(u32, Pick)> {
    let (mine, kept): (Vec<_>, Vec<_>) = core::mem::take(&mut main.display_media_picks)
        .into_iter()
        .partition(|(target, _, _)| *target == window);
    main.display_media_picks = kept;
    mine.into_iter().map(|(_, id, pick)| (id, pick)).collect()
}

/// Calls the page's callback for a request with its answer: `undefined`
/// with no handler, `null` when nothing was picked, or the source as
/// `[id, name, width, height]`.
pub(crate) fn answer(page: &mut Realm, id: u32, pick: Pick) -> Result<(), Thrown> {
    let Some(index) = page
        .page_display_media
        .iter()
        .position(|(known, _)| *known == id)
    else {
        return Ok(());
    };
    let (_, callback) = page.page_display_media.remove(index);
    let value = match pick {
        None => Value::Undefined,
        Some(None) => Value::Null,
        Some(Some((id, name, width, height))) => Value::Object(page.array(alloc::vec![
            Value::str(&id),
            Value::str(&name),
            Value::Number(f64::from(width)),
            Value::Number(f64::from(height)),
        ])),
    };
    ops::call(page, &callback, Value::Undefined, &[value]).map(drop)
}

#[cfg(test)]
#[path = "electron_display_media/tests.rs"]
mod tests;

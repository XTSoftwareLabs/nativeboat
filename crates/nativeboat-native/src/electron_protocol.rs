//! Electron's `protocol` (also `session.defaultSession.protocol`): custom
//! schemes the main process serves to its pages, such as VS Code's
//! `vscode-file:`. Handlers registered with `registerFileProtocol`,
//! `registerBufferProtocol`, `registerStringProtocol` or `handle` run in the
//! main realm when a page loads one of the scheme's URLs: a style sheet,
//! image, font or media file, or a renderer `fetch`. `handle('file', …)`
//! intercepts `file:` subresources too, as in Electron.
//!
//! Pages load synchronously, so a handler's answer is taken once the main
//! realm's queued jobs have run: callbacks given at once or from a promise
//! job are seen; answers that wait for I/O or a timer are not, and the
//! resource then does not load.

#[allow(unused_imports)]
use crate::prelude::*;

use crate::{ErrorKind, Key, Kind, Object, Property, Realm, Thrown, Value, ops};
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::{Cell, RefCell};
use core::sync::atomic::{AtomicUsize, Ordering};

/// How a scheme's handler answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HandlerKind {
    /// `registerFileProtocol`: a file path.
    File,
    /// `registerBufferProtocol`: bytes.
    Buffer,
    /// `registerStringProtocol`: text.
    String,
    /// `handle`: a `Response`.
    Handle,
}

/// What a served URL gives a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Served {
    /// The file at this path.
    File(String),
    /// These bytes.
    Bytes(Vec<u8>),
}

/// The schemes the main process serves, with the main realm that runs their
/// handlers.
struct Registry {
    main: *mut Realm,
    /// Lowercase scheme, how it is handled, and the handler.
    schemes: RefCell<Vec<(String, HandlerKind, Value)>>,
    /// Whether a handler is running, so a load it causes is not served
    /// again from inside it.
    serving: Cell<bool>,
    /// `session.webRequest.onBeforeRequest`'s listener with the URL patterns
    /// it asks for, none for every URL: Electron keeps one an event.
    before_request: RefCell<Option<(Vec<String>, Value)>>,
}

/// The process's registry, created when the main process first registers a
/// scheme and kept for the program's life. Only the UI thread uses it.
static REGISTRY: AtomicUsize = AtomicUsize::new(0);

fn registry() -> Option<&'static Registry> {
    let pointer = REGISTRY.load(Ordering::Acquire);
    // SAFETY: a non-zero pointer is the registry leaked by `registry_for`,
    // which is never freed.
    (pointer != 0).then(|| unsafe { &*(pointer as *const Registry) })
}

fn registry_for(realm: &mut Realm) -> &'static Registry {
    if let Some(registry) = registry() {
        return registry;
    }
    let registry = alloc::boxed::Box::leak(alloc::boxed::Box::new(Registry {
        main: realm as *mut Realm,
        schemes: RefCell::new(Vec::new()),
        serving: Cell::new(false),
        before_request: RefCell::new(None),
    }));
    REGISTRY.store(registry as *const Registry as usize, Ordering::Release);
    registry
}

/// The schemes `registerSchemesAsPrivileged` made standard, lowercase: a
/// leaked list, replaced whole when one is added, so any thread reads it.
static STANDARD: AtomicUsize = AtomicUsize::new(0);
/// The realm that registered them: the main process's, whose URLs keep
/// Node's origins.
static STANDARD_OWNER: AtomicUsize = AtomicUsize::new(0);

fn standard_schemes() -> &'static [String] {
    let pointer = STANDARD.load(Ordering::Acquire);
    if pointer == 0 {
        return &[];
    }
    // SAFETY: a non-zero pointer is a list leaked by `add_standard`, which
    // is never freed or changed.
    unsafe { &*(pointer as *const Vec<String>) }
}

fn add_standard(scheme: String) {
    let mut list = standard_schemes().to_vec();
    if list.contains(&scheme) {
        return;
    }
    list.push(scheme);
    let list = alloc::boxed::Box::leak(alloc::boxed::Box::new(list));
    STANDARD.store(list as *const Vec<String> as usize, Ordering::Release);
}

/// Whether the main process registered `scheme` as standard, so that pages
/// parse its URLs with a host and give them the origin `scheme://host`, as
/// Chromium does.
pub fn is_standard(scheme: &str) -> bool {
    standard_schemes()
        .iter()
        .any(|known| known.eq_ignore_ascii_case(scheme))
}

/// The lowercase scheme of an absolute URL, without its colon.
fn scheme_of(url: &str) -> Option<String> {
    let colon = url.find(':')?;
    let scheme = &url[..colon];
    let valid = scheme.len() > 1
        && scheme.as_bytes()[0].is_ascii_alphabetic()
        && scheme
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"+-.".contains(&byte));
    valid.then(|| scheme.to_ascii_lowercase())
}

/// Whether the main process serves this URL's scheme.
pub fn serves(url: &str) -> bool {
    let (Some(registry), Some(scheme)) = (registry(), scheme_of(url.trim())) else {
        return false;
    };
    registry
        .schemes
        .borrow()
        .iter()
        .any(|(known, _, _)| *known == scheme)
}

/// Sets `session.webRequest.onBeforeRequest`'s listener, which sees the
/// requests whose URLs `patterns` match, or all; `None` removes it.
pub(crate) fn set_before_request(
    realm: &mut Realm,
    patterns: Vec<String>,
    listener: Option<Value>,
) {
    let registry = registry_for(realm);
    *registry.before_request.borrow_mut() = listener.map(|listener| (patterns, listener));
}

/// Whether a match pattern of a request filter matches a URL: `<all_urls>`
/// does, and a `*` matches any run of characters.
fn matches_pattern(pattern: &str, url: &str) -> bool {
    if pattern == "<all_urls>" {
        return true;
    }
    let (pattern, url) = (pattern.as_bytes(), url.as_bytes());
    let (mut at, mut on) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while on < url.len() {
        if pattern.get(at) == Some(&b'*') {
            star = Some((at, on));
            at += 1;
        } else if pattern.get(at) == Some(&url[on]) {
            at += 1;
            on += 1;
        } else if let Some((star_at, star_on)) = star {
            at = star_at + 1;
            on = star_on + 1;
            star = Some((star_at, star_on + 1));
        } else {
            return false;
        }
    }
    pattern[at..].iter().all(|byte| *byte == b'*')
}

/// Whether the main process's `session.webRequest.onBeforeRequest`
/// listener cancels a page's request for `url`: of a resource type such as
/// `image`, from the frame whose URL is first in `frames`, inside those
/// after it. A request the listener does not answer in time goes ahead.
pub fn cancels(url: &str, resource_type: &str, frames: &[String]) -> bool {
    let Some(registry) = registry() else {
        return false;
    };
    let Some((patterns, listener)) = registry.before_request.borrow().clone() else {
        return false;
    };
    if !patterns.is_empty() && !patterns.iter().any(|pattern| matches_pattern(pattern, url)) {
        return false;
    }
    if registry.serving.replace(true) {
        return false;
    }
    // SAFETY: as in `reply`.
    let main = unsafe { &mut *registry.main };
    let cancelled = ask_before_request(main, &listener, url, resource_type, frames);
    registry.serving.set(false);
    cancelled.unwrap_or(false)
}

/// The request's frames as the main process sees them: each with its URL
/// and the frame it is inside as `parent`, the innermost returned. They
/// are live while their request runs: VS Code asks `isDestroyed()` before
/// it reads a frame's URL.
fn request_frame(realm: &mut Realm, frames: &[String]) -> Value {
    let process = Value::Number(f64::from(crate::platform::process_id()));
    let mut frame = Value::Null;
    for url in frames.iter().rev() {
        let object = realm.object();
        for (name, value) in [
            ("url", Value::str(url)),
            ("processId", process.clone()),
            ("osProcessId", process.clone()),
            ("routingId", Value::Number(1.0)),
            ("name", Value::str("")),
            ("parent", frame.clone()),
        ] {
            object.define(Key::name(name), Property::data(value));
        }
        crate::electron_window::define(realm, &object, "isDestroyed", 0, |_, _, _| {
            Ok(Value::Boolean(false))
        });
        frame = Value::Object(object);
    }
    frame
}

fn ask_before_request(
    realm: &mut Realm,
    listener: &Value,
    url: &str,
    resource_type: &str,
    frames: &[String],
) -> Result<bool, Thrown> {
    static NEXT_ID: AtomicUsize = AtomicUsize::new(1);
    let details = realm.object();
    let frame = request_frame(realm, frames);
    for (name, value) in [
        (
            "id",
            Value::Number(NEXT_ID.fetch_add(1, Ordering::Relaxed) as f64),
        ),
        ("url", Value::str(url)),
        ("method", Value::str("GET")),
        ("resourceType", Value::str(resource_type)),
        (
            "referrer",
            Value::str(frames.first().map_or("", String::as_str)),
        ),
        ("timestamp", Value::Number(crate::date_builtin::now())),
        ("frame", frame),
    ] {
        details.define(Key::name(name), Property::data(value));
    }
    let answer: Rc<RefCell<Option<Value>>> = Rc::default();
    let slot = answer.clone();
    let callback = realm.function("callback", 1, false, move |_, _, args| {
        slot.borrow_mut()
            .get_or_insert(args.first().cloned().unwrap_or(Value::Undefined));
        Ok(Value::Undefined)
    });
    ops::call(
        realm,
        listener,
        Value::Undefined,
        &[Value::Object(details), Value::Object(callback)],
    )?;
    if answer.borrow().is_none() {
        realm.run_jobs()?;
    }
    let Some(answer) = answer.borrow_mut().take() else {
        return Ok(false);
    };
    if !matches!(answer, Value::Object(_)) {
        return Ok(false);
    }
    let cancel = ops::get_named(realm, &answer, "cancel")?;
    Ok(ops::to_boolean(&cancel))
}

/// The strings of an array, or none when the value is not one.
pub(crate) fn strings_of(realm: &mut Realm, value: &Value) -> Result<Vec<String>, Thrown> {
    let Value::Object(_) = value else {
        return Ok(Vec::new());
    };
    let length = ops::get_named(realm, value, "length")?;
    let length = ops::to_number(realm, &length)?.clamp(0.0, 4096.0) as usize;
    let mut strings = Vec::with_capacity(length);
    for index in 0..length {
        let item = ops::get(realm, value, &Key::Index(index as u32))?;
        if let Value::String(text) = item {
            strings.push(text.to_rust_lossy());
        }
    }
    Ok(strings)
}

/// A handler's answer: its status, body and content type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    /// The HTTP status: 200 unless a `Response` or callback says otherwise.
    pub status: u16,
    /// The file or bytes.
    pub body: Served,
    /// The content type the handler gave, if any.
    pub mime: Option<String>,
}

/// What the main process serves for a URL that a page loads: `None` when
/// its scheme is not served, the handler refuses it, answers with a status
/// other than success, or does not answer in time.
pub fn serve(url: &str) -> Option<Served> {
    reply(url)
        .filter(|reply| (200..300).contains(&reply.status))
        .map(|reply| reply.body)
}

/// The main process's answer for a URL, whatever its status: `None` when
/// its scheme is not served, the handler refuses it or does not answer in
/// time.
pub fn reply(url: &str) -> Option<Reply> {
    let registry = registry()?;
    let url = url.trim();
    let scheme = scheme_of(url)?;
    let (kind, handler) = registry
        .schemes
        .borrow()
        .iter()
        .find(|(known, _, _)| *known == scheme)
        .map(|(_, kind, handler)| (*kind, handler.clone()))?;
    if registry.serving.replace(true) {
        return None;
    }
    // SAFETY: the main realm lives for the program, and pages load on the
    // UI thread after the main realm's code has yielded (as for `sendSync`).
    let main = unsafe { &mut *registry.main };
    let replied = run_handler(main, kind, &handler, url);
    registry.serving.set(false);
    replied.ok().flatten()
}

fn status_of(realm: &mut Realm, value: &Value, key: &'static str) -> Result<Option<u16>, Thrown> {
    Ok(match ops::get_named(realm, value, key)? {
        Value::Number(status) if (100.0..1000.0).contains(&status) => Some(status as u16),
        _ => None,
    })
}

fn text_of(realm: &mut Realm, value: &Value, key: &'static str) -> Result<Option<String>, Thrown> {
    Ok(match ops::get_named(realm, value, key)? {
        Value::String(text) => Some(text.to_rust_lossy()),
        _ => None,
    })
}

/// Runs a handler for `url` in the main realm and reads its answer.
fn run_handler(
    realm: &mut Realm,
    kind: HandlerKind,
    handler: &Value,
    url: &str,
) -> Result<Option<Reply>, Thrown> {
    if kind == HandlerKind::Handle {
        return handle_request(realm, handler, url);
    }
    let request = realm.object();
    request.define(Key::name("url"), Property::data(Value::str(url)));
    request.define(Key::name("method"), Property::data(Value::str("GET")));
    request.define(Key::name("referrer"), Property::data(Value::str("")));
    request.define(
        Key::name("headers"),
        Property::data(Value::Object(realm.object())),
    );
    let answer: Rc<RefCell<Option<Value>>> = Rc::default();
    let slot = answer.clone();
    let callback = realm.function("callback", 1, false, move |_, _, args| {
        slot.borrow_mut()
            .get_or_insert(args.first().cloned().unwrap_or(Value::Undefined));
        Ok(Value::Undefined)
    });
    ops::call(
        realm,
        handler,
        Value::Undefined,
        &[Value::Object(request), Value::Object(callback)],
    )?;
    if answer.borrow().is_none() {
        realm.run_jobs()?;
    }
    let Some(answer) = answer.borrow_mut().take() else {
        return Ok(None);
    };
    // An object answer carries its result in `path` or `data`, with
    // `statusCode` and `mimeType`, or fails with `error`.
    let (value, status, mime) = match &answer {
        Value::Object(object) if !is_bytes(object) => {
            if !matches!(ops::get_named(realm, &answer, "error")?, Value::Undefined) {
                return Ok(None);
            }
            let key = if kind == HandlerKind::File {
                "path"
            } else {
                "data"
            };
            (
                ops::get_named(realm, &answer, key)?,
                status_of(realm, &answer, "statusCode")?,
                text_of(realm, &answer, "mimeType")?,
            )
        }
        _ => (answer.clone(), None, None),
    };
    let body = match (kind, value) {
        (HandlerKind::File, Value::String(path)) => Served::File(path.to_rust_lossy()),
        (HandlerKind::String, Value::String(text)) => {
            Served::Bytes(text.to_rust_lossy().into_bytes())
        }
        (HandlerKind::Buffer, value) => match bytes_of(&value) {
            Some(bytes) => Served::Bytes(bytes),
            None => return Ok(None),
        },
        _ => return Ok(None),
    };
    Ok(Some(Reply {
        status: status.unwrap_or(200),
        body,
        mime,
    }))
}

fn is_bytes(object: &Object) -> bool {
    matches!(
        object.data().kind,
        Kind::TypedArray(_) | Kind::ArrayBuffer(_) | Kind::DataView(_)
    )
}

/// The bytes of a `Buffer`, typed array, `DataView` or `ArrayBuffer`.
fn bytes_of(value: &Value) -> Option<Vec<u8>> {
    if let Value::Object(object) = value
        && let Kind::ArrayBuffer(bytes) = &object.data().kind
    {
        return Some(bytes.borrow().clone());
    }
    crate::typed_array_builtin::view_bytes(value)
}

/// The value a promise settled with, once the main realm's jobs have run.
fn settled(realm: &mut Realm, value: Value) -> Result<Option<Value>, Thrown> {
    let Value::Object(object) = &value else {
        return Ok(Some(value));
    };
    if !matches!(object.data().kind, Kind::Promise(_)) {
        return Ok(Some(value));
    }
    realm.run_jobs()?;
    let state = match &object.data().kind {
        Kind::Promise(state) => state.borrow().state.clone(),
        _ => unreachable!("checked above"),
    };
    Ok(match state {
        crate::promise_builtin::State::Fulfilled(value) => Some(value),
        _ => None,
    })
}

/// `protocol.handle`: the handler gets a `Request` and answers with a
/// `Response`, or a promise of one; its body is the resource. A response
/// of type `error` (`Response.error()`) refuses the request.
fn handle_request(realm: &mut Realm, handler: &Value, url: &str) -> Result<Option<Reply>, Thrown> {
    let global = Value::Object(realm.global_object());
    let request = match ops::get_named(realm, &global, "Request")? {
        constructor @ Value::Object(_) => ops::construct(realm, &constructor, &[Value::str(url)])?,
        _ => {
            let request = realm.object();
            request.define(Key::name("url"), Property::data(Value::str(url)));
            request.define(Key::name("method"), Property::data(Value::str("GET")));
            Value::Object(request)
        }
    };
    let answer = ops::call(realm, handler, Value::Undefined, &[request])?;
    let Some(response) = settled(realm, answer)? else {
        return Ok(None);
    };
    if !matches!(response, Value::Object(_))
        || text_of(realm, &response, "type")?.as_deref() == Some("error")
    {
        return Ok(None);
    }
    let status = status_of(realm, &response, "status")?.unwrap_or(200);
    let headers = ops::get_named(realm, &response, "headers")?;
    let get = match &headers {
        Value::Object(_) => ops::get_named(realm, &headers, "get")?,
        _ => Value::Undefined,
    };
    let mime = match get {
        Value::Object(_) => match ops::call(realm, &get, headers, &[Value::str("content-type")])? {
            Value::String(text) => Some(text.to_rust_lossy()),
            _ => None,
        },
        _ => None,
    };
    let read = ops::get_named(realm, &response, "arrayBuffer")?;
    if !matches!(read, Value::Object(_)) {
        return Ok(None);
    }
    let body = ops::call(realm, &read, response, &[])?;
    Ok(settled(realm, body)?
        .and_then(|body| bytes_of(&body))
        .map(|bytes| Reply {
            status,
            body: Served::Bytes(bytes),
            mime,
        }))
}

fn arg(args: &[Value], index: usize) -> Value {
    args.get(index).cloned().unwrap_or(Value::Undefined)
}

fn scheme_arg(realm: &mut Realm, args: &[Value]) -> Result<String, Thrown> {
    match args.first() {
        Some(Value::String(scheme)) => Ok(scheme.to_rust_lossy().to_ascii_lowercase()),
        _ => Err(realm.throw(ErrorKind::Type, "a protocol scheme must be a string")),
    }
}

fn method(
    realm: &mut Realm,
    target: &Object,
    name: &'static str,
    length: u32,
    body: impl Fn(&mut Realm, &[Value]) -> Result<Value, Thrown> + 'static,
) {
    let function = realm.function(name, length, false, move |realm, _, args| body(realm, args));
    target.define(Key::name(name), Property::data(Value::Object(function)));
}

/// Registers `scheme` with `kind`. A scheme registers once per kind family:
/// `register*Protocol` schemes and `handle` schemes each refuse a second
/// registration of the same scheme.
fn register(realm: &mut Realm, args: &[Value], kind: HandlerKind) -> Result<bool, Thrown> {
    let scheme = scheme_arg(realm, args)?;
    let handler = arg(args, 1);
    if !matches!(&handler, Value::Object(object) if object.code().is_some()) {
        return Err(realm.throw(ErrorKind::Type, "a protocol handler must be a function"));
    }
    let registry = registry_for(realm);
    let mut schemes = registry.schemes.borrow_mut();
    let handles = kind == HandlerKind::Handle;
    if schemes.iter().any(|(known, known_kind, _)| {
        *known == scheme && (*known_kind == HandlerKind::Handle) == handles
    }) {
        return Ok(false);
    }
    // `handle` comes first for a scheme also registered the older way, as
    // Electron consults handled schemes before registered ones.
    if handles {
        schemes.insert(0, (scheme, kind, handler));
    } else {
        schemes.push((scheme, kind, handler));
    }
    Ok(true)
}

/// Removes the scheme's registration of `handle` or of `register*Protocol`.
fn unregister(realm: &mut Realm, args: &[Value], handles: bool) -> Result<bool, Thrown> {
    let scheme = scheme_arg(realm, args)?;
    let Some(registry) = registry() else {
        return Ok(false);
    };
    let mut schemes = registry.schemes.borrow_mut();
    let before = schemes.len();
    schemes.retain(|(known, kind, _)| {
        !(*known == scheme && (*kind == HandlerKind::Handle) == handles)
    });
    Ok(schemes.len() != before)
}

fn registered(realm: &mut Realm, args: &[Value], handles: bool) -> Result<bool, Thrown> {
    let scheme = scheme_arg(realm, args)?;
    Ok(registry().is_some_and(|registry| {
        registry
            .schemes
            .borrow()
            .iter()
            .any(|(known, kind, _)| *known == scheme && (*kind == HandlerKind::Handle) == handles)
    }))
}

/// `protocol`: privileged schemes are recorded, and custom schemes are
/// served by the handlers the main process registers.
pub(crate) fn protocol(realm: &mut Realm) -> Object {
    let protocol = realm.object();
    let schemes: Rc<RefCell<Vec<Value>>> = Rc::default();
    method(
        realm,
        &protocol,
        "registerSchemesAsPrivileged",
        1,
        move |realm, args| {
            let custom = arg(args, 0);
            if !crate::array_builtin::is_array(realm, &custom)? {
                return Err(realm.throw(
                    ErrorKind::Type,
                    "registerSchemesAsPrivileged expects an array of schemes",
                ));
            }
            // Schemes with the `standard` privilege get origins in pages.
            for entry in crate::function::list_from_array_like(realm, &custom)? {
                if !matches!(entry, Value::Object(_)) {
                    continue;
                }
                let privileges = ops::get_named(realm, &entry, "privileges")?;
                let standard = matches!(privileges, Value::Object(_))
                    && ops::to_boolean(&ops::get_named(realm, &privileges, "standard")?);
                if let (true, Value::String(scheme)) =
                    (standard, ops::get_named(realm, &entry, "scheme")?)
                {
                    add_standard(scheme.to_rust_lossy().to_ascii_lowercase());
                    STANDARD_OWNER.store(realm as *mut Realm as usize, Ordering::Release);
                }
            }
            schemes.borrow_mut().push(custom);
            Ok(Value::Undefined)
        },
    );
    for (name, kind) in [
        ("registerFileProtocol", HandlerKind::File),
        ("registerBufferProtocol", HandlerKind::Buffer),
        ("registerStringProtocol", HandlerKind::String),
    ] {
        method(realm, &protocol, name, 2, move |realm, args| {
            register(realm, args, kind).map(Value::Boolean)
        });
    }
    method(realm, &protocol, "handle", 2, |realm, args| {
        let scheme = scheme_arg(realm, args)?;
        if !register(realm, args, HandlerKind::Handle)? {
            return Err(realm.throw(
                ErrorKind::Error,
                &alloc::format!("Failed to register protocol: {scheme}"),
            ));
        }
        Ok(Value::Undefined)
    });
    method(realm, &protocol, "unhandle", 1, |realm, args| {
        unregister(realm, args, true).map(|_| Value::Undefined)
    });
    method(realm, &protocol, "isProtocolHandled", 1, |realm, args| {
        registered(realm, args, true).map(Value::Boolean)
    });
    method(realm, &protocol, "unregisterProtocol", 1, |realm, args| {
        unregister(realm, args, false).map(Value::Boolean)
    });
    method(
        realm,
        &protocol,
        "isProtocolRegistered",
        1,
        |realm, args| registered(realm, args, false).map(Value::Boolean),
    );
    protocol
}

/// `internalBinding('protocol')` for a renderer's `fetch`: `serves(url)`,
/// and `serve(url)` giving the main process's answer as `{ status, body,
/// mimeType }` (`body` a `Uint8Array`), or `undefined` when its scheme is
/// not served or the handler refuses it.
pub(crate) fn binding(realm: &mut Realm) -> Object {
    let binding = realm.object();
    // The main realm's handlers answer on the main thread, also for a
    // worker's realm on a thread of its own.
    method(realm, &binding, "serves", 1, |realm, args| {
        let url = ops::to_string(realm, &arg(args, 0))?.to_rust_lossy();
        let served = crate::realm_ports::on_main_thread(realm, move || serves(&url));
        Ok(Value::Boolean(served.unwrap_or(false)))
    });
    method(realm, &binding, "serve", 1, |realm, args| {
        let url = ops::to_string(realm, &arg(args, 0))?.to_rust_lossy();
        let replied = crate::realm_ports::on_main_thread(realm, move || reply(&url));
        let Some(reply) = replied.flatten() else {
            return Ok(Value::Undefined);
        };
        let bytes = match reply.body {
            Served::File(path) => match crate::platform::read_file(&path) {
                Some(bytes) => bytes,
                None => return Ok(Value::Undefined),
            },
            Served::Bytes(bytes) => bytes,
        };
        let answer = realm.object();
        answer.define(
            Key::name("status"),
            Property::data(Value::Number(f64::from(reply.status))),
        );
        let body = crate::typed_array_builtin::new_bytes(realm, bytes, None);
        answer.define(Key::name("body"), Property::data(Value::Object(body)));
        if let Some(mime) = reply.mime {
            answer.define(Key::name("mimeType"), Property::data(Value::str(&mime)));
        }
        Ok(Value::Object(answer))
    });
    // Whether URLs of a scheme have the origin of their scheme and host:
    // in pages, for the schemes the main process registered as standard.
    method(realm, &binding, "isStandard", 1, |realm, args| {
        let scheme = ops::to_string(realm, &arg(args, 0))?.to_rust_lossy();
        let main = STANDARD_OWNER.load(Ordering::Acquire) == realm as *mut Realm as usize;
        Ok(Value::Boolean(!main && is_standard(&scheme)))
    });
    binding
}

#[cfg(test)]
mod tests;

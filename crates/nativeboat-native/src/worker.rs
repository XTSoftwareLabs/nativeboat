//! Dedicated workers of renderer pages. A worker runs in a realm of its own
//! on a thread of its own, as in Chromium, so its work runs beside the
//! page's: the realm and its hub of message ports are made there, and
//! messages cross as [`Sent`](crate::structured_clone_builtin::Sent) clones
//! through the remote ends of [`crate::realm_ports`]. A worker made from a
//! script that runs the page's own compiled functions by their text, and a
//! service worker, run on the page's thread instead: the page steps them
//! each time the host steps it, so their tasks interleave with the page's.
//! A worker's thread collects its own garbage cycles.
//! A worker's global scope is the Web API prelude's, which the
//! renderer graph runs first, in its worker form. The worker's script is a
//! compiled module of the renderer graph that its URL names, or, for a
//! script the program made while it ran, as a blob, what the prelude
//! evaluates of it.
//!
//! The page's `Worker` and the worker's global scope talk over two channels
//! of the process's message ports: one for messages, one for the errors the
//! worker reports to its page.

#[allow(unused_imports)]
use crate::prelude::*;

use crate::realm_ports::{Outbox, Remote};
use crate::{ErrorKind, HostWait, JsStr, Key, Property, Realm, Thrown, Value, ops};
use alloc::boxed::Box;
use alloc::sync::Arc;
use core::ffi::c_void;
use core::sync::atomic::{AtomicBool, Ordering};

#[link(name = "kernel32", kind = "raw-dylib")]
unsafe extern "system" {
    fn CreateThread(
        security: *mut c_void,
        stack: usize,
        start: unsafe extern "system" fn(*mut c_void) -> u32,
        parameter: *mut c_void,
        flags: u32,
        id: *mut u32,
    ) -> *mut c_void;
    fn CloseHandle(handle: *mut c_void) -> i32;
    fn WaitForSingleObject(handle: *mut c_void, milliseconds: u32) -> u32;
    fn GetLastError() -> u32;
}

/// `CreateThread`'s stack size is what the stack may grow to, as the main
/// thread's: compiled calls nest on it.
const STACK_SIZE_PARAM_IS_A_RESERVATION: u32 = 0x0001_0000;
const WORKER_STACK: usize = 256 << 20;

/// The global through which the prelude receives a worker's arguments:
/// its host, its message and error ports, its URL, its name and the text
/// of a script made at run time.
pub const PRELUDE_ARGUMENTS: &str = "__nativeboat_worker";

/// A worker a page started.
pub(crate) struct Worker {
    id: u32,
    body: Body,
}

/// Where a worker runs.
enum Body {
    /// In a realm the page steps, on its thread.
    Here(Box<Realm>),
    /// On a thread of its own, reached through `bridge` and the remote ends
    /// `ends` in the page's hub.
    Thread { bridge: Arc<Bridge>, ends: [u64; 2] },
}

impl Worker {
    /// A worker, or a frame, with its realm.
    pub(crate) fn new(id: u32, realm: Box<Realm>) -> Worker {
        Worker {
            id,
            body: Body::Here(realm),
        }
    }
}

/// What a page and its worker's thread share: an outbox each way, and
/// whether the page ended the worker or its thread finished.
struct Bridge {
    to_worker: Arc<Outbox>,
    to_page: Arc<Outbox>,
    terminated: AtomicBool,
    finished: AtomicBool,
}

/// What a worker's thread starts from: only data that may cross threads.
struct Start {
    bridge: Arc<Bridge>,
    scope: WorkerScope,
    node_library: Option<fn(&mut Realm, &str) -> crate::Completion>,
    scripts: &'static [(&'static str, usize)],
    url: Vec<u16>,
    name: Vec<u16>,
    script: Option<Vec<u16>>,
}

impl core::fmt::Debug for Worker {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter
            .debug_struct("Worker")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// Evaluates the worker scope of a renderer graph in a realm: the graph's
/// Web API prelude, which starts the worker's script.
pub type WorkerScope = fn(&mut Realm) -> Result<(), Thrown>;

impl Realm {
    /// Lets this page start workers, whose realms evaluate `scope` first.
    pub fn set_worker_scope(&mut self, scope: WorkerScope) {
        self.worker_scope = Some(scope);
    }
}

/// Starts a worker for the page `page`: a realm whose prelude adopts the
/// ends `port` and `errors` of two channels, and runs the script `url`
/// names, or `script` when the program made it. Returns the worker's id.
pub(crate) fn start(
    page: &mut Realm,
    port: &Value,
    errors: &Value,
    url: &Value,
    name: &Value,
    script: &Value,
) -> Result<u32, Thrown> {
    let Some(scope) = page.worker_scope else {
        return Err(page.throw(
            ErrorKind::Type,
            "workers need the renderer libraries this build was made without",
        ));
    };
    let ends = [port, errors].map(|end| crate::realm_ports::end_of(page, end));
    let [Some(port), Some(errors)] = ends else {
        return Err(page.throw(
            ErrorKind::Type,
            "a worker's ports must be live channel ends",
        ));
    };
    let url = ops::to_string(page, url)?;
    let name = ops::to_string(page, name)?;
    let script = match script {
        Value::Undefined | Value::Null => None,
        script => Some(ops::to_string(page, script)?),
    };
    // A script that runs the page's compiled functions by their text needs
    // the page's realm.
    let runs_page_functions = script.as_ref().is_some_and(|script| {
        let units = script.units();
        page.source_functions.borrow().iter().any(|(text, _)| {
            let text = text.units();
            !text.is_empty() && units.windows(text.len()).any(|window| window == text)
        })
    });
    if !runs_page_functions {
        return start_thread(page, scope, [port, errors], &url, &name, script.as_ref());
    }
    crate::realm_ports::move_out(page, &[port, errors]);
    let mut realm = Box::new(Realm::new());
    realm.message_ports = page.message_ports.clone();
    realm.node_library = page.node_library;
    realm.worker_scope = page.worker_scope;
    realm.register_scripts(page.registered_scripts());
    realm.source_functions = page.source_functions.clone();
    let host = crate::web::worker_host(&mut realm);
    realm.web_host = Some(host.clone());
    let port = crate::realm_ports::adopt_handle(&mut realm, port);
    let errors = crate::realm_ports::adopt_handle(&mut realm, errors);
    let script = script.map_or(Value::Null, Value::String);
    let arguments = realm.array(vec![
        Value::Object(host),
        Value::Object(port),
        Value::Object(errors),
        Value::String(url),
        Value::String(name),
        script,
        Value::Null,
    ]);
    realm.global_object().define(
        Key::name(PRELUDE_ARGUMENTS),
        Property::hidden(Value::Object(arguments)),
    );
    page.next_worker += 1;
    let id = page.next_worker;
    // Exceptions reach the worker's `error` handlers and its page, as the
    // prelude's `host.onerror` reports them; the worker keeps running.
    let _ = realm.start_host(scope);
    page.workers.push(Worker::new(id, realm));
    Ok(id)
}

/// Starts a worker on a thread of its own for `page`, whose ends `ends`
/// (messages, errors) become remote ends sending there.
fn start_thread(
    page: &mut Realm,
    scope: WorkerScope,
    ends: [u64; 2],
    url: &JsStr,
    name: &JsStr,
    script: Option<&JsStr>,
) -> Result<u32, Thrown> {
    let failed = |page: &Realm, error: u32| {
        page.throw(
            ErrorKind::Error,
            &format!("a worker's thread could not start: Windows error {error}"),
        )
    };
    let page_signal = page.io_signal().map_err(|error| failed(page, error))?;
    let worker_signal = crate::work_queue::Signal::new().map_err(|error| failed(page, error))?;
    let bridge = Arc::new(Bridge {
        to_worker: Outbox::new(worker_signal),
        to_page: Outbox::new(page_signal),
        terminated: AtomicBool::new(false),
        finished: AtomicBool::new(false),
    });
    let remotes = [0, 1].map(|channel| {
        (
            ends[channel as usize],
            Remote {
                outbox: bridge.to_worker.clone(),
                channel,
            },
        )
    });
    crate::realm_ports::bridge_out(page, &remotes)?;
    let start = Box::new(Start {
        bridge: bridge.clone(),
        scope,
        node_library: page.node_library,
        scripts: page.registered_scripts(),
        url: url.units().to_vec(),
        name: name.units().to_vec(),
        script: script.map(|script| script.units().to_vec()),
    });
    let start = Box::into_raw(start);
    // SAFETY: the thread takes ownership of `start`, which owns only data
    // that may cross threads.
    let thread = unsafe {
        CreateThread(
            core::ptr::null_mut(),
            WORKER_STACK,
            run,
            start.cast(),
            STACK_SIZE_PARAM_IS_A_RESERVATION,
            core::ptr::null_mut(),
        )
    };
    if thread.is_null() {
        // SAFETY: no thread took `start`.
        drop(unsafe { Box::from_raw(start) });
        // SAFETY: GetLastError has no preconditions.
        let error = unsafe { GetLastError() };
        return Err(failed(page, error));
    }
    // SAFETY: the thread keeps running without its handle.
    unsafe { CloseHandle(thread) };
    watch(page, bridge.clone(), ends);
    page.next_worker += 1;
    let id = page.next_worker;
    page.workers.push(Worker {
        id,
        body: Body::Thread { bridge, ends },
    });
    Ok(id)
}

/// Delivers what a worker's thread sends to the page's ends, the peers of
/// its remote ends `ends`, each time the thread wakes the page.
fn watch(page: &mut Realm, bridge: Arc<Bridge>, ends: [u64; 2]) {
    page.watch_io(Box::new(move || {
        // Once the thread finished, the watch ends with what it sent last.
        if bridge.to_page.is_empty() && !bridge.finished.load(Ordering::Acquire) {
            return None;
        }
        let bridge = bridge.clone();
        let job: crate::event_loop::Job = Box::new(move |page: &mut Realm| {
            for (channel, envelope) in bridge.to_page.take() {
                let local = ends[usize::from(channel & 1)] ^ 1;
                crate::realm_ports::arrive(page, local, envelope);
            }
            if !bridge.finished.load(Ordering::Acquire) || !bridge.to_page.is_empty() {
                watch(page, bridge, ends);
            }
            Ok(())
        });
        Some(job)
    }));
}

/// A worker's thread: its realm, made here, runs its script and then its
/// tasks as they come, until it closes itself or its page ends it.
unsafe extern "system" fn run(parameter: *mut c_void) -> u32 {
    // SAFETY: `start_thread` passed this thread its own `Start`.
    let start = unsafe { Box::from_raw(parameter.cast::<Start>()) };
    let Start {
        bridge,
        scope,
        node_library,
        scripts,
        url,
        name,
        script,
    } = *start;
    // The worker's garbage cycles are collected on its thread.
    crate::gc::adopt_thread();
    let mut realm = Box::new(Realm::new());
    realm.node_library = node_library;
    realm.worker_scope = Some(scope);
    realm.register_scripts(scripts);
    realm.use_io_signal(bridge.to_worker.signal().clone());
    realm.main_thread = Some(bridge.to_page.clone());
    let host = crate::web::worker_host(&mut realm);
    realm.web_host = Some(host.clone());
    let ends = [0u8, 1].map(|channel| {
        crate::realm_ports::bridged_end(
            &mut realm,
            Remote {
                outbox: bridge.to_page.clone(),
                channel,
            },
        )
    });
    let arguments = realm.array(vec![
        Value::Object(host),
        Value::Object(ends[0].1.clone()),
        Value::Object(ends[1].1.clone()),
        Value::String(JsStr::from_units(&url)),
        Value::String(JsStr::from_units(&name)),
        script.map_or(Value::Null, |script| {
            Value::String(JsStr::from_units(&script))
        }),
        Value::Null,
    ]);
    realm.global_object().define(
        Key::name(PRELUDE_ARGUMENTS),
        Property::hidden(Value::Object(arguments)),
    );
    let local = [ends[0].0, ends[1].0];
    listen(&mut realm, bridge.clone(), local);
    let _ = realm.start_host(scope);
    let signal = bridge.to_worker.signal().clone();
    while let Ok(wait) = realm.step_host() {
        if realm.worker_closing || bridge.terminated.load(Ordering::Acquire) {
            break;
        }
        if wait.delay == Some(0) {
            continue;
        }
        // SAFETY: the bridge keeps the event open while this thread waits.
        unsafe { WaitForSingleObject(signal.raw() as *mut c_void, wait.delay.unwrap_or(u32::MAX)) };
    }
    // Its ends close, as its page hears unless it ended the worker.
    end(&mut realm);
    drop(realm);
    crate::gc::end_thread();
    bridge.finished.store(true, Ordering::Release);
    bridge.to_page.signal().set();
    0
}

/// Delivers what the page sends to the ends `local` of a worker's realm on
/// its own thread, and ends the worker once the page does.
fn listen(realm: &mut Realm, bridge: Arc<Bridge>, local: [u64; 2]) {
    realm.watch_io(Box::new(move || {
        let ended = bridge.terminated.load(Ordering::Acquire);
        if !ended && bridge.to_worker.is_empty() {
            return None;
        }
        let bridge = bridge.clone();
        let job: crate::event_loop::Job = Box::new(move |realm: &mut Realm| {
            if bridge.terminated.load(Ordering::Acquire) {
                realm.worker_closing = true;
                return Ok(());
            }
            for (channel, envelope) in bridge.to_worker.take() {
                crate::realm_ports::arrive(realm, local[usize::from(channel & 1)], envelope);
            }
            listen(realm, bridge, local);
            Ok(())
        });
        Some(job)
    }));
}

/// Starts the service worker `script` for `scope` in a realm of its own,
/// which `page` steps as it steps its workers. `registered` gets the
/// realm's address before the worker's script runs. Its prelude takes no
/// ports: pages connect to it (see [`crate::service_worker`]).
pub(crate) fn start_service(
    page: &mut Realm,
    script: &str,
    scope: &str,
    registered: impl FnOnce(usize),
) -> Result<(), Thrown> {
    let Some(scope_prelude) = page.worker_scope else {
        return Err(page.throw(
            ErrorKind::Type,
            "service workers need the renderer libraries this build was made without",
        ));
    };
    let mut realm = Box::new(Realm::new());
    realm.message_ports = page.message_ports.clone();
    realm.node_library = page.node_library;
    realm.worker_scope = page.worker_scope;
    realm.register_scripts(page.registered_scripts());
    realm.source_functions = page.source_functions.clone();
    let host = crate::web::worker_host(&mut realm);
    realm.web_host = Some(host.clone());
    let arguments = realm.array(vec![
        Value::Object(host),
        Value::Null,
        Value::Null,
        Value::str(script),
        Value::str(""),
        Value::Null,
        Value::str(scope),
    ]);
    realm.global_object().define(
        Key::name(PRELUDE_ARGUMENTS),
        Property::hidden(Value::Object(arguments)),
    );
    page.next_worker += 1;
    let id = page.next_worker;
    registered(&*realm as *const Realm as usize);
    let _ = realm.start_host(scope_prelude);
    page.workers.push(Worker::new(id, realm));
    Ok(())
}

/// Ends the worker `id` of `page`, as `worker.terminate()` does: its realm
/// and its ports go away, and its queued work never runs.
pub(crate) fn terminate(page: &mut Realm, id: u32) {
    if let Some(index) = page.workers.iter().position(|worker| worker.id == id) {
        match page.workers.remove(index).body {
            Body::Here(mut realm) => {
                // A frame's page lets its realm go first.
                if let Some(frame_end) = page.frame_end {
                    frame_end(&mut *realm);
                }
                end(&mut realm);
            }
            Body::Thread { bridge, ends } => {
                // The thread ends at its next turn; its ends close here.
                bridge.terminated.store(true, Ordering::Release);
                bridge.to_worker.signal().set();
                for end in ends {
                    crate::realm_ports::close(page, end);
                }
            }
        }
    }
}

/// Closes the ports of a worker's realm, and of the workers it started,
/// before the realm goes away.
fn end(realm: &mut Realm) {
    for worker in core::mem::take(&mut realm.workers) {
        match worker.body {
            Body::Here(mut worker) => end(&mut worker),
            Body::Thread { bridge, .. } => {
                bridge.terminated.store(true, Ordering::Release);
                bridge.to_worker.signal().set();
            }
        }
    }
    crate::realm_ports::release(realm);
}

/// Runs the work due in `page`'s workers after the page's own step, and
/// returns the earlier of `wait` and theirs. Workers that closed themselves
/// go away.
pub(crate) fn step(page: &mut Realm, wait: HostWait) -> HostWait {
    if page.workers.is_empty() {
        return wait;
    }
    let mut workers = core::mem::take(&mut page.workers);
    let mut signals = Vec::new();
    let mut wait = wait;
    for worker in &mut workers {
        // A worker's exceptions never end the program: its prelude reports
        // them, so stepping it yields a wait.
        if let Body::Here(realm) = &mut worker.body
            && let Ok(next) = realm.step_host()
        {
            wait = wait.merge(next, &mut signals);
        }
    }
    workers.retain_mut(|worker| match &mut worker.body {
        Body::Here(realm) if realm.worker_closing => {
            end(realm);
            false
        }
        Body::Here(_) => true,
        // A worker that closed itself goes once the page has what it sent.
        Body::Thread { bridge, .. } => {
            !bridge.finished.load(Ordering::Acquire) || !bridge.to_page.is_empty()
        }
    });
    // Workers a page started while its workers ran come after them.
    workers.append(&mut page.workers);
    page.workers = workers;
    HostWait {
        delay: wait.delay,
        signal: signals.first().copied().or(wait.signal),
    }
}

/// Milliseconds until a worker of `realm` has work to run.
pub(crate) fn next_wake(realm: &Realm) -> Option<u32> {
    realm
        .workers
        .iter()
        .filter_map(|worker| match &worker.body {
            Body::Here(realm) => realm.next_wake(),
            Body::Thread { .. } => None,
        })
        .min()
}

/// Whether a worker of `realm` has jobs queued.
pub(crate) fn has_queued_jobs(realm: &Realm) -> bool {
    realm.workers.iter().any(|worker| match &worker.body {
        Body::Here(realm) => realm.has_queued_jobs(),
        Body::Thread { .. } => false,
    })
}

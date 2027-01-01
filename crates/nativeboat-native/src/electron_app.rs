//! `app` methods beyond readiness, paths and switches, as Electron gives
//! them on Windows:
//!
//! - `enableSandbox()` and `setAppLogsPath([path])`, which programs call
//!   before the app is ready: native pages run in the application's realms,
//!   so there is no renderer sandbox to enable; the logs path is
//!   `<userData>\logs` unless one is given.
//! - `focus()`, which brings the application's first window forward.
//! - `getAppMetrics()`: the application's one process, which runs its pages
//!   too, with its memory and creation time.
//! - `getGPUFeatureStatus()` and `getGPUInfo()`: pages are painted without
//!   Chromium's GPU process, so features are reported as Chromium reports
//!   them when software rendering is used.
//! - `getJumpListSettings()`: Windows' default of ten slots, with no item
//!   the user removed.
//! - `isAccessibilitySupportEnabled()` and `accessibilitySupportEnabled`:
//!   whether a screen reader runs, as Chromium enables its accessibility
//!   support then, or as the program set it. `accessibility-support-changed`
//!   tells of the program's choices, and of a running screen reader asking
//!   for a window while the program knows support to be off.
//! - `setProxy` and `resolveProxy`, which use the default session's.
//! - `getFileIcon(path)`: a file's icon is not read; the promise resolves
//!   with an empty image.

use alloc::vec::Vec;
use core::ffi::c_void;

#[allow(unused_imports)]
use crate::prelude::*;
use crate::{Key, Object, Property, Realm, Thrown, Value, ops};

#[link(name = "user32", kind = "raw-dylib")]
unsafe extern "system" {
    fn SystemParametersInfoW(action: u32, parameter: u32, value: *mut c_void, flags: u32) -> i32;
}

const SPI_GETSCREENREADER: u32 = 0x0046;

/// Whether a screen reader is running.
pub(crate) fn screen_reader() -> bool {
    let mut running = 0u32;
    // SAFETY: SPI_GETSCREENREADER writes a BOOL to the given address.
    let ok = unsafe {
        SystemParametersInfoW(SPI_GETSCREENREADER, 0, (&mut running as *mut u32).cast(), 0)
    };
    ok != 0 && running != 0
}

/// Whether accessibility support is on, which the program then knows.
fn accessibility(realm: &mut Realm) -> bool {
    let enabled = realm.electron_accessibility.unwrap_or_else(screen_reader);
    realm.electron_accessibility_seen = enabled;
    enabled
}

/// `setAccessibilitySupportEnabled(enabled)`, which Electron reports to
/// the app's listeners whether or not it changes anything.
fn choose(realm: &mut Realm, _: Value, args: &[Value]) -> crate::Completion {
    let enabled = ops::to_boolean(args.first().unwrap_or(&Value::Undefined));
    realm.electron_accessibility = Some(enabled);
    accessibility_changed(realm)?;
    Ok(Value::Undefined)
}

/// `accessibility-support-changed` on the app, with an event and whether
/// support is on now.
fn accessibility_changed(realm: &mut Realm) -> Result<(), Thrown> {
    let enabled = accessibility(realm);
    let Some(app) = realm.electron_app.clone() else {
        return Ok(());
    };
    let event = Value::Object(realm.object());
    let arguments = [event, Value::Boolean(enabled)];
    crate::electron_window::emit(realm, &app, "accessibility-support-changed", &arguments).map(drop)
}

/// A screen reader asked a window for its accessibility object, as when
/// it starts: Chromium turns its accessibility support on then, unless the
/// program knows it to be on already.
pub(crate) fn screen_reader_found(realm: &mut Realm) {
    if realm.electron_accessibility_seen {
        return;
    }
    realm.electron_accessibility = Some(true);
    if let Err(thrown) = accessibility_changed(realm) {
        realm.host_errors.push(thrown);
    }
}

fn define(
    realm: &Realm,
    object: &Object,
    name: &str,
    length: u32,
    code: impl Fn(&mut Realm, Value, &[Value]) -> crate::Completion + 'static,
) {
    crate::electron_window::define(realm, object, name, length, code);
}

fn resolved(realm: &mut Realm, value: Value) -> crate::Completion {
    let (promise, resolve, _) = crate::promise_builtin::capability(realm);
    ops::call(realm, &resolve, Value::Undefined, &[value])?;
    Ok(promise)
}

fn number(object: &Object, name: &str, value: f64) {
    object.define(Key::name(name), Property::data(Value::Number(value)));
}

/// Chromium's feature status names when the GPU process is not used.
const GPU_FEATURES: &[(&str, &str)] = &[
    ("2d_canvas", "unavailable_software"),
    ("canvas_oop_rasterization", "disabled_off"),
    ("direct_rendering_display_compositor", "disabled_off_ok"),
    ("gpu_compositing", "disabled_software"),
    ("multiple_raster_threads", "enabled_on"),
    ("opengl", "disabled_off"),
    ("rasterization", "disabled_software"),
    ("raw_draw", "disabled_off_ok"),
    ("skia_graphite", "disabled_off"),
    ("video_decode", "disabled_software"),
    ("video_encode", "disabled_software"),
    ("vulkan", "disabled_off"),
    ("webgl", "unavailable_software"),
    ("webgl2", "unavailable_software"),
    ("webgpu", "disabled_off"),
    ("webnn", "disabled_off"),
];

/// Installs the methods on `app`.
pub(crate) fn install(realm: &Realm, app: &Object) {
    define(realm, app, "enableSandbox", 0, |_, _, _| {
        Ok(Value::Undefined)
    });
    define(realm, app, "setAppLogsPath", 1, |realm, _, args| {
        let path = match args.first() {
            Some(Value::String(path)) => path.to_rust_lossy(),
            Some(Value::Undefined) | None => {
                match crate::electron_builtin::app_path(realm, "userData")? {
                    Value::String(data) => alloc::format!("{}\\logs", data.to_rust_lossy()),
                    _ => return Ok(Value::Undefined),
                }
            }
            Some(_) => {
                return Err(realm.throw(
                    crate::ErrorKind::Type,
                    "setAppLogsPath expects an absolute path",
                ));
            }
        };
        realm.electron_app_paths.retain(|(name, _)| name != "logs");
        realm.electron_app_paths.push(("logs".into(), path));
        Ok(Value::Undefined)
    });
    define(realm, app, "focus", 1, |realm, _, _| {
        let first = realm
            .electron_windows
            .iter()
            .map(|(window, _, _)| crate::app_host::Window::from_raw(*window))
            .find(|window| crate::app_host::is_window(*window));
        if let Some(window) = first {
            crate::app_host::set_window_state(window, crate::app_host::WindowState::Focus);
        }
        Ok(Value::Undefined)
    });
    define(realm, app, "getAppMetrics", 0, |realm, _, _| {
        let metric = realm.object();
        number(&metric, "pid", f64::from(crate::platform::process_id()));
        metric.define(Key::name("type"), Property::data(Value::str("Browser")));
        number(
            &metric,
            "creationTime",
            crate::process_usage::creation_time_ms(),
        );
        let (working, peak, private) = crate::process_usage::memory_kilobytes();
        let memory = realm.object();
        number(&memory, "workingSetSize", working);
        number(&memory, "peakWorkingSetSize", peak);
        number(&memory, "privateBytes", private);
        metric.define(Key::name("memory"), Property::data(Value::Object(memory)));
        let cpu = realm.object();
        number(&cpu, "percentCPUUsage", 0.0);
        number(&cpu, "idleWakeupsPerSecond", 0.0);
        metric.define(Key::name("cpu"), Property::data(Value::Object(cpu)));
        metric.define(
            Key::name("sandboxed"),
            Property::data(Value::Boolean(false)),
        );
        metric.define(
            Key::name("integrityLevel"),
            Property::data(Value::str("medium")),
        );
        Ok(Value::Object(
            realm.array(alloc::vec![Value::Object(metric)]),
        ))
    });
    define(realm, app, "getGPUFeatureStatus", 0, |realm, _, _| {
        let status = realm.object();
        for (feature, value) in GPU_FEATURES {
            status.define(Key::name(feature), Property::data(Value::str(value)));
        }
        Ok(Value::Object(status))
    });
    define(realm, app, "getGPUInfo", 1, |realm, _, _| {
        let info = realm.object();
        info.define(
            Key::name("gpuDevice"),
            Property::data(Value::Object(realm.array(Vec::new()))),
        );
        info.define(
            Key::name("auxAttributes"),
            Property::data(Value::Object(realm.object())),
        );
        resolved(realm, Value::Object(info))
    });
    define(realm, app, "getJumpListSettings", 0, |realm, _, _| {
        let settings = realm.object();
        number(&settings, "minItems", 10.0);
        settings.define(
            Key::name("removedItems"),
            Property::data(Value::Object(realm.array(Vec::new()))),
        );
        Ok(Value::Object(settings))
    });
    // Accessibility support: a screen reader's, or the program's choice.
    define(
        realm,
        app,
        "isAccessibilitySupportEnabled",
        0,
        |realm, _, _| Ok(Value::Boolean(accessibility(realm))),
    );
    define(realm, app, "setAccessibilitySupportEnabled", 1, choose);
    let getter = realm.function(
        "get accessibilitySupportEnabled",
        0,
        false,
        |realm, _, _| Ok(Value::Boolean(accessibility(realm))),
    );
    let setter = realm.function("set accessibilitySupportEnabled", 1, false, choose);
    ops::define_accessor(
        app,
        Key::name("accessibilitySupportEnabled"),
        Some(getter),
        Some(setter),
    );
    // The default session's proxy settings, as `app`'s are.
    for name in ["setProxy", "resolveProxy"] {
        define(realm, app, name, 1, move |realm, _, args| {
            let Some(session) = realm.electron_session.clone() else {
                return Err(realm.throw(
                    crate::ErrorKind::Error,
                    "the default session is not available",
                ));
            };
            let session = Value::Object(session);
            let method = ops::get_named(realm, &session, name)?;
            ops::call(realm, &method, session, args)
        });
    }
    define(realm, app, "getFileIcon", 2, |realm, _, _| {
        let image = crate::electron_native_image::empty(realm);
        resolved(realm, Value::Object(image))
    });
}

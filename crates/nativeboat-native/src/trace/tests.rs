use super::*;

#[test]
fn reports_exit_reasons_only_when_enabled() {
    // SAFETY: no other test reads or writes this variable.
    unsafe { std::env::remove_var("NATIVEBOAT_TRACE_EXIT") };
    assert!(!enabled());
    exit("not reported");
    // SAFETY: as above.
    unsafe { std::env::set_var("NATIVEBOAT_TRACE_EXIT", "1") };
    assert!(enabled());
    exit("reported");
    // SAFETY: as above.
    unsafe { std::env::remove_var("NATIVEBOAT_TRACE_EXIT") };
}

#[test]
fn thrown_values_are_described_without_running_scripts() {
    let realm = crate::Realm::new();
    let error = realm.throw(crate::ErrorKind::Type, "x is not a function").0;
    assert_eq!(describe_thrown(&error), "TypeError: x is not a function");
    assert_eq!(
        describe_thrown(&crate::Value::str("plain")),
        "string \"plain\""
    );
    assert_eq!(describe_thrown(&crate::Value::Number(3.0)), "Number(3.0)");
    // A getter for the message is not run.
    let object = realm.object();
    object.define(
        crate::Key::name("message"),
        crate::Property {
            slot: crate::object::Slot::Accessor {
                get: None,
                set: None,
            },
            enumerable: false,
            configurable: true,
        },
    );
    // Without a name or message, its constructor and keys show what it is.
    assert_eq!(
        describe_thrown(&crate::Value::Object(object)),
        "Object object {message}"
    );
    // Tracing is off unless asked for; the result is read once.
    // SAFETY: no other test reads or writes this variable.
    unsafe { std::env::remove_var("NATIVEBOAT_TRACE_THROWS") };
    assert!(!throws_traced());
    thrown(&error);
    assert!(matches!(
        crate::ops::thrown(crate::Value::Null).0,
        crate::Value::Null
    ));
}

#[test]
fn call_profiles_count_and_rank_call_sites_by_time() {
    // Reports wait five seconds after the first record.
    let mut profile = super::CallProfile {
        reported: crate::platform::now(),
        ..super::CallProfile::default()
    };
    let fast = "fast";
    let slow = "this.slow";
    // `slow` calls `fast` three times: its own time leaves them out.
    profile.enter(slow);
    for _ in 0..3 {
        profile.enter(fast);
        assert_eq!(profile.calls_in_progress(5), "fast < this.slow");
        profile.record(fast, 1.0);
    }
    assert_eq!(profile.calls_in_progress(5), "this.slow");
    profile.record(slow, 10.0);
    assert_eq!(profile.calls_in_progress(5), "");
    let report = profile.report(5);
    let lines: Vec<&str> = report.lines().collect();
    assert_eq!(
        lines[0],
        "nativeboat: calls by site (own ms, total ms, count)"
    );
    assert!(
        lines[1].ends_with("7.0       10.0        1 this.slow"),
        "{report}"
    );
    assert!(
        lines[2].ends_with("3.0        3.0        3 fast"),
        "{report}"
    );
    assert_eq!(profile.report(1).lines().count(), 2);
}

/// A thrown object whose name and message are getters, as Node's
/// DOMException has them, is also named as `Error.prototype.toString`
/// reads it.
#[test]
fn thrown_objects_are_named_through_their_getters() {
    let mut realm = crate::Realm::new();
    let prototype = realm.object();
    for (key, text) in [("name", "DOMException"), ("message", "gone")] {
        let get = realm.function(key, 0, false, move |_, _, _| Ok(crate::Value::str(text)));
        prototype.define(
            crate::Key::name(key),
            crate::Property {
                slot: crate::object::Slot::Accessor {
                    get: Some(get),
                    set: None,
                },
                enumerable: false,
                configurable: true,
            },
        );
    }
    let thrown = crate::Object::new(Some(prototype), crate::object::Kind::Ordinary);
    let line = thrown_line(&mut realm, &crate::Value::Object(thrown));
    assert!(line.ends_with("(DOMException: gone)"), "{line}");
    let error = realm.throw(crate::ErrorKind::Type, "plain").0;
    assert_eq!(thrown_line(&mut realm, &error), "TypeError: plain");
}

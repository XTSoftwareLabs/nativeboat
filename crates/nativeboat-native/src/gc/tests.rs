//! Cycle collection tests.
use super::*;
use crate::object::{Key, Kind, Object, Property};
use crate::{Realm, ops};

fn object() -> Object {
    Object::new(None, Kind::Ordinary)
}

fn link(from: &Object, name: &str, to: &Object) {
    from.define(Key::name(name), Property::data(Value::Object(to.clone())));
}

#[test]
fn cycles_nothing_holds_are_freed() {
    let first = object();
    let second = object();
    link(&first, "next", &second);
    link(&second, "next", &first);
    let (first_weak, second_weak) = (first.downgrade(), second.downgrade());
    drop((first, second));
    assert!(
        first_weak.alive() && second_weak.alive(),
        "a cycle outlives its handles"
    );
    let collected = collect();
    assert!(collected.freed >= 2, "{collected:?}");
    assert!(!first_weak.alive() && !second_weak.alive());
}

#[test]
fn cycles_reachable_from_a_held_object_stay() {
    let held = object();
    let first = object();
    let second = object();
    link(&held, "child", &first);
    link(&first, "next", &second);
    link(&second, "next", &first);
    let (first_weak, second_weak) = (first.downgrade(), second.downgrade());
    drop((first, second));
    collect();
    assert!(first_weak.alive() && second_weak.alive());
    // Once nothing holds the way to them, they go.
    drop(held);
    collect();
    assert!(!first_weak.alive() && !second_weak.alive());
    // An object borrowed while the collector runs is not looked into: what
    // it holds counts as held.
    let lone = object();
    let target = object();
    link(&lone, "target", &target);
    link(&target, "me", &target);
    let target_weak = target.downgrade();
    drop(target);
    let borrowed = lone.data_mut();
    collect();
    assert!(target_weak.alive());
    drop(borrowed);
}

#[test]
fn cycles_through_elements_prototypes_and_accessors_are_freed() {
    let realm = Realm::new();
    let array = realm.array(Vec::new());
    let item = object();
    link(&item, "owner", &array);
    array.define(Key::Index(0), Property::data(Value::Object(item.clone())));
    let child = Object::new(Some(item.clone()), Kind::Ordinary);
    let getter = object();
    link(&getter, "of", &child);
    item.define(
        Key::name("child"),
        Property {
            slot: crate::object::Slot::Accessor {
                get: Some(getter.clone()),
                set: None,
            },
            enumerable: true,
            configurable: true,
        },
    );
    let weak = [
        array.downgrade(),
        item.downgrade(),
        child.downgrade(),
        getter.downgrade(),
    ];
    drop((array, item, child, getter));
    collect();
    assert!(weak.iter().all(|weak| !weak.alive()));
    // The realm's own objects stay.
    let global = realm.global_object();
    assert!(global.downgrade().alive());
}

#[test]
fn cycles_through_map_entries_are_freed() {
    let mut realm = Realm::new();
    let global = Value::Object(realm.global_object());
    let constructor = ops::get_named(&mut realm, &global, "Map").unwrap();
    let map = ops::construct(&mut realm, &constructor, &[]).unwrap();
    let key = object();
    let value = object();
    link(&value, "map", map.as_object().unwrap());
    let set = ops::get_named(&mut realm, &map, "set").unwrap();
    ops::call(
        &mut realm,
        &set,
        map.clone(),
        &[Value::Object(key.clone()), Value::Object(value.clone())],
    )
    .unwrap();
    let weak = [
        map.as_object().unwrap().downgrade(),
        key.downgrade(),
        value.downgrade(),
    ];
    drop((map, key, value, set));
    collect();
    assert!(weak.iter().all(|weak| !weak.alive()));
    drop(realm);
}

#[test]
fn cycles_through_promise_results_are_freed() {
    let mut realm = Realm::new();
    let global = Value::Object(realm.global_object());
    let constructor = ops::get_named(&mut realm, &global, "Promise").unwrap();
    let resolve = ops::get_named(&mut realm, &constructor, "resolve").unwrap();
    let result = object();
    let promise = ops::call(
        &mut realm,
        &resolve,
        constructor.clone(),
        &[Value::Object(result.clone())],
    )
    .unwrap();
    link(&result, "promise", promise.as_object().unwrap());
    let weak = [promise.as_object().unwrap().downgrade(), result.downgrade()];
    drop((promise, result, resolve));
    collect();
    assert!(weak.iter().all(|weak| !weak.alive()));
    drop(realm);
}

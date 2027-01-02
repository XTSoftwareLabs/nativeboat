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

/// A proxy's target and handler, and a bound function's target, receiver
/// and leading arguments, are edges: cycles through them are freed.
#[test]
fn cycles_through_proxies_and_bound_functions_are_freed() {
    let mut realm = Realm::new();
    let global = Value::Object(realm.global_object());
    let constructor = ops::get_named(&mut realm, &global, "Proxy").unwrap();
    let target = object();
    let handler = object();
    let proxy = ops::construct(
        &mut realm,
        &constructor,
        &[
            Value::Object(target.clone()),
            Value::Object(handler.clone()),
        ],
    )
    .unwrap();
    link(&handler, "proxy", proxy.as_object().unwrap());
    link(&target, "proxy", proxy.as_object().unwrap());
    let function = realm.function("f", 0, false, |_, _, _| Ok(Value::Undefined));
    let bind = ops::get_named(&mut realm, &Value::Object(function.clone()), "bind").unwrap();
    let receiver = object();
    let argument = object();
    let bound = ops::call(
        &mut realm,
        &bind,
        Value::Object(function.clone()),
        &[
            Value::Object(receiver.clone()),
            Value::Object(argument.clone()),
        ],
    )
    .unwrap();
    link(&receiver, "bound", bound.as_object().unwrap());
    link(&argument, "bound", bound.as_object().unwrap());
    link(&function, "bound", bound.as_object().unwrap());
    let weak = [
        proxy.as_object().unwrap().downgrade(),
        target.downgrade(),
        handler.downgrade(),
        bound.as_object().unwrap().downgrade(),
        receiver.downgrade(),
        argument.downgrade(),
        function.downgrade(),
    ];
    drop((proxy, target, handler, constructor));
    drop((bound, receiver, argument, function, bind));
    collect();
    for (index, weak) in weak.iter().enumerate() {
        assert!(!weak.alive(), "{index} is alive");
    }
    drop(realm);
}

/// A page's table of node wrappers keeps the wrappers of nodes in its
/// document; the wrappers of a detached tree go together once no script
/// holds one of them, and leave the table.
#[cfg(feature = "dom")]
#[test]
fn wrapper_tables_keep_only_reachable_wrappers() {
    use nativeboat_dom::Dom;
    let mut realm = Realm::new();
    let dom = Rc::new(RefCell::new(Dom::from_document(
        &nativeboat_html::parse_document("<p id=shown>text</p>"),
    )));
    let (shown, div, span) = {
        let mut tree = dom.borrow_mut();
        let shown = tree.get_element_by_id(Dom::DOCUMENT, "shown").unwrap();
        let div = tree.create_element("div").unwrap();
        let span = tree.create_element("span").unwrap();
        tree.append_child(div, span).unwrap();
        (shown, div, span)
    };
    let global = Value::Object(realm.global_object());
    let constructor = ops::get_named(&mut realm, &global, "Map").unwrap();
    let map = ops::construct(&mut realm, &constructor, &[]).unwrap();
    register_wrapper_table(map.as_object().unwrap(), &dom);
    let set = ops::get_named(&mut realm, &map, "set").unwrap();
    let wrap = |realm: &mut Realm, node: nativeboat_dom::NodeId| {
        let wrapper = object();
        link(&wrapper, "me", &wrapper);
        ops::call(
            realm,
            &set,
            map.clone(),
            &[
                Value::Number(f64::from(node.0)),
                Value::Object(wrapper.clone()),
            ],
        )
        .unwrap();
        wrapper
    };
    let shown_wrapper = wrap(&mut realm, shown).downgrade();
    let div_wrapper = wrap(&mut realm, div).downgrade();
    let span_wrapper = wrap(&mut realm, span);
    let span_weak = span_wrapper.downgrade();
    // A script holding one wrapper of the detached tree keeps all of them.
    collect();
    assert!(shown_wrapper.alive() && div_wrapper.alive() && span_weak.alive());
    drop(span_wrapper);
    collect();
    assert!(shown_wrapper.alive(), "a wrapper of a shown node stays");
    assert!(!div_wrapper.alive() && !span_weak.alive());
    let size = ops::get_named(&mut realm, &map, "size").unwrap();
    assert!(matches!(size, Value::Number(size) if size == 1.0));
    drop((map, set, realm));
}

/// Detached trees none of whose nodes has a wrapper in a table are
/// emptied; one with a wrapper keeps its nodes.
#[cfg(feature = "dom")]
#[test]
fn trees_without_wrappers_are_emptied() {
    use nativeboat_dom::{Dom, node_type};
    let mut realm = Realm::new();
    let dom = Rc::new(RefCell::new(Dom::new()));
    let (kept, lost) = {
        let mut tree = dom.borrow_mut();
        (
            tree.create_element("div").unwrap(),
            tree.create_element("span").unwrap(),
        )
    };
    // Without a table, nothing is known to be unreachable.
    assert_eq!(release_unreachable_nodes(), 0);
    let global = Value::Object(realm.global_object());
    let constructor = ops::get_named(&mut realm, &global, "Map").unwrap();
    let map = ops::construct(&mut realm, &constructor, &[]).unwrap();
    register_wrapper_table(map.as_object().unwrap(), &dom);
    let set = ops::get_named(&mut realm, &map, "set").unwrap();
    let wrapper = Value::Object(object());
    ops::call(
        &mut realm,
        &set,
        map.clone(),
        &[Value::Number(f64::from(kept.0)), wrapper],
    )
    .unwrap();
    assert_eq!(release_unreachable_nodes(), 1);
    assert_eq!(dom.borrow().node_type(lost), node_type::COMMENT);
    assert_eq!(dom.borrow().node_type(kept), node_type::ELEMENT);
    // A tree in use keeps its nodes until it is not.
    let another = dom.borrow_mut().create_element("p").unwrap();
    let borrowed = dom.borrow_mut();
    assert_eq!(release_unreachable_nodes(), 0);
    drop(borrowed);
    assert_eq!(release_unreachable_nodes(), 1);
    assert_eq!(dom.borrow().node_type(another), node_type::COMMENT);
    drop((map, set, realm));
}

/// A collection of only the new objects frees their cycles and keeps what
/// older objects hold; a full one frees the old cycles too.
#[test]
fn collections_of_new_objects_free_only_new_cycles() {
    let old_first = object();
    let old_second = object();
    link(&old_first, "next", &old_second);
    link(&old_second, "next", &old_first);
    let holder = object();
    collect();
    let (old_first_weak, old_second_weak) = (old_first.downgrade(), old_second.downgrade());
    drop((old_first, old_second));
    let first = object();
    let second = object();
    link(&first, "next", &second);
    link(&second, "next", &first);
    let held = object();
    link(&holder, "held", &held);
    link(&held, "me", &held);
    let (first_weak, second_weak, held_weak) =
        (first.downgrade(), second.downgrade(), held.downgrade());
    drop((first, second, held));
    let collected = collect_new();
    assert!(!collected.full);
    assert!(
        !first_weak.alive() && !second_weak.alive(),
        "a new cycle goes"
    );
    assert!(held_weak.alive(), "an old object keeps what it holds");
    assert!(
        old_first_weak.alive() && old_second_weak.alive(),
        "old cycles wait"
    );
    assert!(collect().full);
    assert!(!old_first_weak.alive() && !old_second_weak.alive());
    assert!(held_weak.alive());
    drop(holder);
    collect();
    assert!(!held_weak.alive());
}

#[test]
fn kind_reports_count_what_collections_keep_and_free() {
    let kept = object();
    link(&kept, "tag", &kept);
    let freed = object();
    let cell: Rc<CellData> = Rc::new(CellData::new(None));
    let vertices = alloc::vec![
        Vertex::Object(kept.0.clone()),
        Vertex::Object(freed.0.clone()),
        Vertex::Cell(cell),
    ];
    let report = report_kinds(&vertices, &[true, false, false]);
    assert_eq!(
        report,
        "nativeboat: gc kept 1, most:\n  1 Object  {tag}\nnativeboat: gc freed 2, most:\n  1 Object  {}\n  1 captured variable\n"
    );
    kept.data_mut().clear(&mut Vec::new());
}

#[test]
fn the_vertex_index_finds_every_address_it_holds_as_it_grows() {
    let mut index = VertexIndex::with_capacity(0);
    assert_eq!(index.get(64), None);
    for position in 0..1000 {
        index.insert(16 * (position + 1), position);
    }
    for position in 0..1000 {
        assert_eq!(index.get(16 * (position + 1)), Some(position));
    }
    assert_eq!(index.get(8), None);
    assert_eq!(index.get(16 * 1001), None);
    // A second insert of an address moves it.
    index.insert(16, 7);
    assert_eq!(index.get(16), Some(7));
    assert_eq!(index.len, 1000);
}

#[test]
fn full_collections_that_find_little_garbage_come_later() {
    // A fifth or more garbage: half again as much as survived.
    assert_eq!(next_full(1000, 1500, 500), 1000 + 500 + THRESHOLD);
    // Less: twice as much, then two and a half times as much.
    assert_eq!(next_full(1000, 1100, 100), 1000 + 1000 + THRESHOLD);
    assert_eq!(next_full(1000, 1010, 10), 1000 + 1500 + THRESHOLD);
}

#[test]
fn dropped_bindings_leave_the_registry_at_once() {
    let empty = || {
        with_registry(|registry| {
            registry
                .cells
                .borrow()
                .iter()
                .filter(|entry| entry.ptr_eq(&Weak::new()))
                .count()
        })
        .unwrap()
    };
    collect();
    let gone: Vec<crate::binding::Binding> = (0..10).map(|_| crate::binding::new(None)).collect();
    // The registry's handle is the only other one, which the drop takes.
    assert_eq!(Rc::weak_count(&gone[0]), 1);
    drop(gone);
    assert_eq!(empty(), 10);
    // A collection drops the empty entries and moves the others, which
    // still find theirs.
    let first = crate::binding::new(None);
    let moved = crate::binding::new(Some(Value::Null));
    drop(first);
    collect();
    assert_eq!(empty(), 0);
    drop(moved);
    assert_eq!(empty(), 1);
    // Storage no registry lists leaves none.
    drop(CellData::new(None));
    assert_eq!(empty(), 1);
}

#[test]
fn functions_record_what_they_captured() {
    let function = Object::new(
        None,
        Kind::Function {
            code: alloc::rc::Rc::new(|_, _, _| Ok(Value::Undefined)),
            constructor: false,
            realm: 0,
            pending_prototype: None,
            captured: None,
        },
    );
    let held = object();
    let traced = |function: &Object| {
        let mut count = 0;
        function.data().trace(&mut |_| count += 1);
        count
    };
    // Nothing traceable captured records nothing.
    captured(&function, &mut [None, edge(&Value::Number(1.0))]);
    assert_eq!(traced(&function), 0);
    let mut edges = [edge(&held), None, edge(&Value::Object(held.clone()))];
    captured(&function, &mut edges);
    assert_eq!(traced(&function), 2);
    assert!(edges.iter().all(Option::is_none));
    // Other objects, such as bound functions, keep theirs apart.
    let plain = object();
    captured(&plain, &mut [edge(&held)]);
    assert_eq!(traced(&plain), 1);
}

#[test]
fn dropped_objects_leave_the_registry_at_once() {
    let empty = || {
        with_registry(|registry| {
            registry
                .objects
                .borrow()
                .iter()
                .filter(|entry| entry.ptr_eq(&Weak::new()))
                .count()
        })
        .unwrap()
    };
    let registered = || with_registry(|registry| registry.objects.borrow().len()).unwrap();
    collect();
    let gone: Vec<Object> = (0..10).map(|_| object()).collect();
    drop(gone);
    assert_eq!(empty(), 10);
    // A collection drops the empty entries and moves the others, which
    // still find theirs.
    let first = object();
    let moved = object();
    drop(first);
    collect();
    assert_eq!(empty(), 0);
    let count = registered();
    drop(moved);
    assert_eq!((empty(), registered()), (1, count));
    // An object borrowed while the collector moves it keeps its old
    // position, which is then another's: its drop leaves that entry.
    collect();
    let early = object();
    let late = object();
    let later = object();
    drop(early);
    let guard = late.data_mut();
    collect();
    drop(guard);
    let later_weak = later.downgrade();
    drop(late);
    assert_eq!(empty(), 0);
    assert!(later_weak.alive());
    collect();
    drop(later);
    assert_eq!(empty(), 1);
}

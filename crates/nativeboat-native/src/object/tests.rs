use super::*;

fn data(value: f64) -> Property {
    Property::data(Value::Number(value))
}

fn number(property: Option<Property>) -> Option<f64> {
    match property?.slot {
        Slot::Data {
            value: Value::Number(value),
            ..
        } => Some(value),
        _ => None,
    }
}

fn array(elements: Vec<Option<Value>>) -> Object {
    Object::new(None, Kind::Array(ArrayData::new(elements)))
}

fn length(object: &Object) -> Option<f64> {
    number(object.own_property(&Key::name("length")))
}

fn keys(object: &Object) -> Vec<String> {
    object
        .own_keys()
        .iter()
        .map(|key| key.to_js().to_rust_lossy())
        .collect()
}

fn fixed(value: Value) -> Property {
    Property {
        slot: Slot::Data {
            value,
            writable: false,
        },
        enumerable: true,
        configurable: false,
    }
}

#[test]
fn keys_canonicalize_array_indexes() {
    assert_eq!(Key::name("0"), Key::Index(0));
    assert_eq!(Key::name("4294967294"), Key::Index(4_294_967_294));
    for text in ["4294967295", "99999999999", "01", "-1", "1.5", "", "a"] {
        assert_eq!(Key::name(text), Key::String(JsStr::from(text)), "{text}");
    }
    assert_eq!(Key::Index(7).to_js(), JsStr::from("7"));
    assert_eq!(Key::name("x").to_js(), JsStr::from("x"));
}

#[test]
fn ordinary_properties_keep_language_order_and_attributes() {
    let object = Object::new(None, Kind::Ordinary);
    assert!(format!("{object:?}").starts_with("Object(0x"));
    assert_eq!(object, object.clone());
    assert_ne!(object, Object::new(None, Kind::Ordinary));
    for key in ["b", "2", "a", "0"] {
        assert!(object.define(Key::name(key), data(1.0)));
    }
    let names: Vec<_> = object
        .own_keys()
        .iter()
        .map(|key| key.to_js().to_rust_lossy())
        .collect();
    assert_eq!(names, ["0", "2", "b", "a"]);
    assert!(object.write_own(&Key::name("b"), Value::Number(5.0)));
    assert_eq!(number(object.own_property(&Key::name("b"))), Some(5.0));
    object.define(
        Key::name("fixed"),
        Property {
            slot: Slot::Data {
                value: Value::Null,
                writable: false,
            },
            enumerable: false,
            configurable: false,
        },
    );
    assert!(!object.write_own(&Key::name("fixed"), Value::Null));
    assert!(!object.delete(&Key::name("fixed")));
    object.define(
        Key::name("accessor"),
        Property {
            slot: Slot::Accessor {
                get: None,
                set: None,
            },
            enumerable: true,
            configurable: true,
        },
    );
    assert!(!object.write_own(&Key::name("accessor"), Value::Null));
    assert!(object.delete(&Key::name("missing")));
    object.data_mut().extensible = false;
    assert!(!object.write_own(&Key::name("new"), Value::Null));
    assert!(object.code().is_none());
    assert!(!object.is_array());
}

#[test]
fn removals_compact_and_keep_order() {
    let object = Object::new(None, Kind::Ordinary);
    for index in 0..6 {
        object.define(Key::name(&format!("k{index}")), data(f64::from(index)));
    }
    for index in [0, 2, 4, 5] {
        assert!(object.delete(&Key::name(&format!("k{index}"))));
    }
    let names: Vec<_> = object
        .own_keys()
        .iter()
        .map(|key| key.to_js().to_rust_lossy())
        .collect();
    assert_eq!(names, ["k1", "k3"]);
    assert_eq!(number(object.own_property(&Key::name("k3"))), Some(3.0));
    object.define(Key::name("k1"), data(10.0));
    assert_eq!(number(object.own_property(&Key::name("k1"))), Some(10.0));
}

#[test]
fn arrays_store_dense_and_sparse_elements_with_their_attributes() {
    let list = array(vec![Some(Value::Number(1.0)), None]);
    assert!(list.is_array());
    assert_eq!(number(list.own_property(&Key::Index(0))), Some(1.0));
    assert!(list.own_property(&Key::Index(1)).is_none());
    assert!(list.own_property(&Key::Index(9)).is_none());
    assert_eq!(length(&list), Some(2.0));
    assert!(list.define(Key::name("extra"), data(3.0)));
    assert_eq!(keys(&list), ["0", "length", "extra"]);
    assert!(list.write_own(&Key::Index(3), Value::Number(4.0)));
    assert_eq!(length(&list), Some(4.0));
    // Non-default attributes and far indexes live as sparse properties.
    assert!(list.define(Key::Index(1), Property::hidden(Value::Null)));
    assert!(!list.own_property(&Key::Index(1)).unwrap().enumerable);
    assert!(list.define(Key::Index(1), data(2.0)));
    assert!(list.own_property(&Key::Index(1)).unwrap().enumerable);
    assert!(list.define(Key::Index(0), fixed(Value::Null)));
    assert!(!list.write_own(&Key::Index(0), Value::Number(9.0)));
    assert!(!list.delete(&Key::Index(0)));
    assert!(list.define(Key::Index(u32::MAX - 1), data(0.0)));
    assert_eq!(length(&list), Some(4_294_967_295.0));
    assert!(list.write_own(&Key::Index(5_000_000), Value::Null));
    assert_eq!(
        keys(&list),
        ["0", "1", "3", "5000000", "4294967294", "length", "extra"]
    );
    assert!(!list.define(Key::name("length"), data(0.0)));
    assert!(list.write_own(&Key::name("extra"), Value::Null));
    assert!(list.delete(&Key::Index(5_000_000)));
    assert!(list.delete(&Key::Index(1)));
    assert!(list.delete(&Key::Index(1)));
    assert!(list.delete(&Key::Index(40)));
    assert!(!list.delete(&Key::name("length")));
    assert!(list.delete(&Key::name("extra")));
    // Shrinking stops above a non-configurable element.
    assert!(!list.write_own(&Key::name("length"), Value::Number(0.0)));
    assert_eq!(length(&list), Some(1.0));
    for value in [Value::Number(1.5), Value::Number(-1.0), Value::Null] {
        assert!(!list.write_own(&Key::name("length"), value));
    }
    assert!(list.write_own(&Key::name("length"), Value::Number(3.0)));
    assert_eq!(length(&list), Some(3.0));
    list.prevent_extensions();
    assert!(!list.is_extensible());
    assert!(!list.write_own(&Key::Index(2), Value::Null));
    let shrink = array(vec![Some(Value::Null), Some(Value::Null)]);
    assert!(shrink.write_own(&Key::Index(1), Value::Number(2.0)));
    assert_eq!(number(shrink.own_property(&Key::Index(1))), Some(2.0));
    shrink.define(Key::name("named"), data(1.0));
    shrink.define(Key::Index(0), Property::hidden(Value::Null));
    assert!(shrink.write_own(&Key::name("length"), Value::Number(1.0)));
    assert_eq!(keys(&shrink), ["0", "length", "named"]);
}

#[test]
fn defining_properties_validates_redefinition() {
    let object = Object::new(None, Kind::Ordinary);
    let define = |key: &str, descriptor: Descriptor| {
        object.define_own_property(&Key::name(key), &descriptor)
    };
    let value = |value: f64| Some(Value::Number(value));
    assert!(define(
        "plain",
        Descriptor {
            value: value(1.0),
            ..Descriptor::default()
        }
    ));
    let created = object.own_property(&Key::name("plain")).unwrap();
    assert!(!created.enumerable && !created.configurable);
    assert!(matches!(
        created.slot,
        Slot::Data {
            writable: false,
            ..
        }
    ));
    // Non-configurable, non-writable: only identical values are accepted.
    assert!(define(
        "plain",
        Descriptor {
            value: value(1.0),
            writable: Some(false),
            ..Descriptor::default()
        }
    ));
    assert!(!define(
        "plain",
        Descriptor {
            value: value(2.0),
            ..Descriptor::default()
        }
    ));
    assert!(!define(
        "plain",
        Descriptor {
            writable: Some(true),
            ..Descriptor::default()
        }
    ));
    assert!(!define(
        "plain",
        Descriptor {
            configurable: Some(true),
            ..Descriptor::default()
        }
    ));
    assert!(!define(
        "plain",
        Descriptor {
            enumerable: Some(true),
            ..Descriptor::default()
        }
    ));
    assert!(!define(
        "plain",
        Descriptor {
            get: Some(None),
            ..Descriptor::default()
        }
    ));
    assert!(define(
        "plain",
        Descriptor {
            enumerable: Some(false),
            ..Descriptor::default()
        }
    ));
    let nan = Descriptor {
        value: Some(Value::Number(f64::NAN)),
        writable: Some(true),
        configurable: Some(false),
        ..Descriptor::default()
    };
    assert!(define("nan", nan.clone()));
    assert!(define(
        "nan",
        Descriptor {
            value: Some(Value::Number(f64::NAN)),
            writable: Some(false),
            ..Descriptor::default()
        }
    ));
    assert!(define(
        "nan",
        Descriptor {
            value: Some(Value::Number(f64::NAN)),
            ..Descriptor::default()
        }
    ));
    assert!(!define(
        "nan",
        Descriptor {
            value: Some(Value::Number(0.0)),
            ..Descriptor::default()
        }
    ));
    // Accessors keep their functions unless the property is configurable.
    let getter = Object::new(None, Kind::Ordinary);
    assert!(define(
        "accessor",
        Descriptor {
            get: Some(Some(getter.clone())),
            ..Descriptor::default()
        }
    ));
    assert!(matches!(
        object.own_property(&Key::name("accessor")).unwrap().slot,
        Slot::Accessor { set: None, .. }
    ));
    assert!(define(
        "accessor",
        Descriptor {
            get: Some(Some(getter.clone())),
            set: Some(None),
            ..Descriptor::default()
        }
    ));
    assert!(!define(
        "accessor",
        Descriptor {
            get: Some(None),
            ..Descriptor::default()
        }
    ));
    assert!(!define(
        "accessor",
        Descriptor {
            set: Some(Some(getter.clone())),
            ..Descriptor::default()
        }
    ));
    assert!(!define(
        "accessor",
        Descriptor {
            value: value(1.0),
            ..Descriptor::default()
        }
    ));
    // Configurable properties switch between data and accessor forms.
    assert!(define(
        "flexible",
        Descriptor {
            value: value(1.0),
            configurable: Some(true),
            enumerable: Some(true),
            ..Descriptor::default()
        }
    ));
    assert!(define(
        "flexible",
        Descriptor {
            set: Some(Some(getter.clone())),
            ..Descriptor::default()
        }
    ));
    let switched = object.own_property(&Key::name("flexible")).unwrap();
    assert!(switched.enumerable && switched.configurable);
    assert!(matches!(
        switched.slot,
        Slot::Accessor {
            get: None,
            set: Some(_)
        }
    ));
    assert!(define(
        "flexible",
        Descriptor {
            writable: Some(true),
            ..Descriptor::default()
        }
    ));
    assert!(matches!(
        object.own_property(&Key::name("flexible")).unwrap().slot,
        Slot::Data {
            value: Value::Undefined,
            writable: true
        }
    ));
    assert!(define(
        "flexible",
        Descriptor {
            value: value(5.0),
            ..Descriptor::default()
        }
    ));
    assert_eq!(
        number(object.own_property(&Key::name("flexible"))),
        Some(5.0)
    );
    assert!(define(
        "flexible",
        Descriptor {
            get: Some(None),
            ..Descriptor::default()
        }
    ));
    assert!(define(
        "flexible",
        Descriptor {
            set: Some(None),
            ..Descriptor::default()
        }
    ));
    object.prevent_extensions();
    assert!(!define("fresh", Descriptor::default()));
    assert!(Descriptor::of(&switched).is_accessor());
    assert!(Descriptor::of(&created).is_data());
}

#[test]
fn array_lengths_and_indexes_follow_length_writability() {
    let list = array(vec![
        Some(Value::Null),
        Some(Value::Null),
        Some(Value::Null),
    ]);
    let length_to = |value: Option<Value>, writable: Option<bool>| Descriptor {
        value,
        writable,
        ..Descriptor::default()
    };
    let key = Key::name("length");
    assert!(list.define_own_property(&key, &length_to(Some(Value::Number(3.0)), None)));
    assert!(list.define_own_property(&key, &length_to(Some(Value::Number(2.0)), None)));
    assert_eq!(length(&list), Some(2.0));
    for refused in [
        Descriptor {
            configurable: Some(true),
            ..Descriptor::default()
        },
        Descriptor {
            enumerable: Some(true),
            ..Descriptor::default()
        },
        Descriptor {
            get: Some(None),
            ..Descriptor::default()
        },
    ] {
        assert!(!list.define_own_property(&key, &refused));
    }
    assert!(list.define_own_property(&key, &length_to(Some(Value::Number(1.0)), Some(false))));
    assert_eq!(length(&list), Some(1.0));
    assert!(!list.define_own_property(&key, &length_to(None, Some(true))));
    assert!(!list.define_own_property(&key, &length_to(Some(Value::Number(4.0)), None)));
    assert!(list.define_own_property(&key, &length_to(Some(Value::Number(1.0)), None)));
    assert!(!list.write_own(&key, Value::Number(5.0)));
    let past_end = Descriptor {
        value: Some(Value::Null),
        writable: Some(true),
        enumerable: Some(true),
        configurable: Some(true),
        ..Descriptor::default()
    };
    assert!(!list.define_own_property(&Key::Index(3), &past_end));
    assert!(!list.write_own(&Key::Index(3), Value::Null));
    assert!(list.define_own_property(&Key::Index(0), &past_end));
}

#[test]
fn string_wrappers_expose_read_only_units() {
    let text = Object::new(None, Kind::Primitive(Wrapped::String(JsStr::from("ab"))));
    assert_eq!(keys(&text), ["0", "1", "length"]);
    text.define(Key::Index(5), data(1.0));
    text.define(Key::name("extra"), data(1.0));
    assert_eq!(keys(&text), ["0", "1", "5", "length", "extra"]);
    let unit = text.own_property(&Key::Index(1)).unwrap();
    assert!(unit.enumerable && !unit.configurable);
    assert!(
        matches!(unit.slot, Slot::Data { value: Value::String(ref value), writable: false } if value == &JsStr::from("b"))
    );
    assert_eq!(length(&text), Some(2.0));
    assert!(text.own_property(&Key::Index(2)).is_none());
    assert!(!text.define(Key::Index(0), data(0.0)));
    assert!(!text.define(Key::name("length"), data(0.0)));
    assert!(!text.write_own(&Key::Index(0), Value::Null));
    assert!(!text.delete(&Key::Index(0)));
    assert!(text.delete(&Key::Index(5)));
    let same = Descriptor {
        value: Some(Value::str("a")),
        ..Descriptor::default()
    };
    assert!(text.define_own_property(&Key::Index(0), &same));
    let other = Descriptor {
        value: Some(Value::str("z")),
        ..Descriptor::default()
    };
    assert!(!text.define_own_property(&Key::Index(0), &other));
    let number = Object::new(None, Kind::Primitive(Wrapped::Number(1.0)));
    let truth = Object::new(None, Kind::Primitive(Wrapped::Boolean(true)));
    assert!(number.own_keys().is_empty() && truth.own_keys().is_empty());
}

#[test]
fn prototypes_change_without_cycles_or_after_preventing_extensions() {
    let parent = Object::new(None, Kind::Ordinary);
    let child = Object::new(Some(parent.clone()), Kind::Ordinary);
    assert!(child.set_prototype(Some(parent.clone())));
    assert!(!parent.set_prototype(Some(child.clone())));
    assert!(!child.set_prototype(Some(child.clone())));
    assert!(child.set_prototype(None));
    assert!(child.data().prototype.is_none());
    child.prevent_extensions();
    assert!(!child.set_prototype(Some(parent)));
    assert!(child.set_prototype(None));
}

#[test]
fn same_value_distinguishes_zeros_and_equates_nan() {
    let symbol = crate::Symbol::new(None);
    let object = Object::new(None, Kind::Ordinary);
    for (left, right, same) in [
        (Value::Number(f64::NAN), Value::Number(f64::NAN), true),
        (Value::Number(0.0), Value::Number(-0.0), false),
        (Value::Number(1.0), Value::Number(1.0), true),
        (Value::Undefined, Value::Undefined, true),
        (Value::Null, Value::Null, true),
        (Value::Boolean(true), Value::Boolean(true), true),
        (Value::str("a"), Value::str("a"), true),
        (Value::Symbol(symbol.clone()), Value::Symbol(symbol), true),
        (Value::Object(object.clone()), Value::Object(object), true),
        (Value::Null, Value::Undefined, false),
    ] {
        assert_eq!(same_value(&left, &right), same, "{left:?} {right:?}");
    }
}

/// A constructor's `prototype` is made when something first looks at the
/// function's own properties, as if it had been made with the function.
#[test]
fn constructors_make_their_prototype_when_first_looked_at() {
    let realm = Realm::new();
    let key = Key::name;
    let pending = |function: &Object| function.data().prototype_pending();
    let make = || realm.function("f", 0, true, |_, _, _| Ok(Value::Undefined));
    assert!(!pending(
        &realm.function("m", 0, false, |_, _, _| Ok(Value::Undefined))
    ));
    // Other keys, the caches and `delete` leave it pending.
    let function = make();
    let cache = crate::string::LookupCache::new();
    assert!(matches!(
        function.lookup_own(&key("call")),
        OwnLookup::Missing(_)
    ));
    assert!(function.own_property(&key("name")).is_some());
    assert!(matches!(
        function.cached_near(&key("prototype"), &cache),
        Near::Unsure
    ));
    assert!(matches!(
        function.cached_property(&key("prototype"), &cache),
        Cached::Unknown
    ));
    assert!(!function.delete(&key("prototype")));
    assert!(function.delete(&key("missing")));
    assert!(pending(&function));
    // The collector follows it to %Object.prototype% and frees it with the
    // function.
    let mut visited = Vec::new();
    function
        .data()
        .trace(&mut |target| visited.push(target.address()));
    assert!(visited.contains(&(Rc::as_ptr(&realm.object_prototype.0) as *const u8 as usize)));
    let garbage = make();
    let mut dropped = Vec::new();
    garbage.data_mut().clear(&mut dropped);
    assert!(
        dropped.iter().any(
            |value| matches!(value, Value::Object(object) if *object == realm.object_prototype)
        )
    );
    // Looking it up makes it, once.
    let OwnLookup::Found(property) = function.lookup_own(&key("prototype")) else {
        panic!("a constructor has a prototype");
    };
    assert!(!pending(&function));
    assert!(!property.enumerable && !property.configurable);
    let Slot::Data {
        value: Value::Object(prototype),
        writable: true,
    } = property.slot
    else {
        panic!("a writable data property");
    };
    assert_eq!(
        prototype.data().prototype,
        Some(realm.object_prototype.clone())
    );
    assert!(matches!(
        prototype.own_property(&key("constructor")).map(|property| property.slot),
        Some(Slot::Data { value: Value::Object(constructor), .. }) if constructor == function
    ));
    assert!(matches!(
        function.own_property(&key("prototype")).map(|property| property.slot),
        Some(Slot::Data { value: Value::Object(same), .. }) if same == prototype
    ));
    // Objects that are not pending functions have none to make.
    let plain = realm.object();
    plain.make_prototype();
    function.make_prototype();
    assert!(keys(&plain).is_empty());
    // Every other look makes it before what it adds.
    let looks: [fn(&Object); 5] = [
        |function| {
            function.own_property(&Key::name("prototype"));
        },
        |function| {
            function.define(Key::name("added"), Property::data(Value::Null));
        },
        |function| {
            function.write_own(&Key::name("added"), Value::Null);
        },
        |function| {
            function.write_own(&Key::name("prototype"), Value::Null);
        },
        |function| {
            function.own_keys();
        },
    ];
    for look in looks {
        let function = make();
        look(&function);
        assert!(!pending(&function));
        let names = keys(&function);
        assert_eq!(names[..3], ["length", "name", "prototype"], "{names:?}");
    }
}

/// Assignment adds a missing key as `defineProperty` with every attribute
/// would, after the keys before it, on ordinary objects and arrays alike.
#[test]
fn assignment_adds_missing_keys_last_with_every_attribute() {
    let realm = Realm::new();
    let object = realm.object();
    let list = array(vec![Some(Value::Null)]);
    for target in [&object, &list] {
        assert!(target.define(Key::name("first"), data(1.0)));
        assert!(target.write_own(&Key::name("added"), Value::Number(2.0)));
        let added = target.own_property(&Key::name("added")).unwrap();
        assert!(added.enumerable && added.configurable);
        assert!(matches!(
            added.slot,
            Slot::Data {
                value: Value::Number(2.0),
                writable: true
            }
        ));
        let names = keys(target);
        assert_eq!(names[names.len() - 2..], ["first", "added"]);
    }
}

#[test]
fn functions_expose_their_code() {
    let function = Object::new(
        None,
        Kind::Function {
            code: Rc::new(|_, _, _| Ok(Value::Number(7.0))),
            constructor: true,
            realm: 0,
            pending_prototype: None,
            captured: None,
        },
    );
    let (code, constructor) = function.code().unwrap();
    assert!(constructor);
    let mut realm = Realm::new();
    assert!(matches!(
        code(&mut realm, Value::Undefined, &[]),
        Ok(Value::Number(7.0))
    ));
}

#[test]
fn object_state_formats_for_diagnostics() {
    let kinds = [
        Kind::Ordinary,
        Kind::Array(ArrayData::new(vec![None, None])),
        Kind::Primitive(Wrapped::Number(1.0)),
        Kind::Function {
            code: Rc::new(|_, _, _| Ok(Value::Undefined)),
            constructor: false,
            realm: 0,
            pending_prototype: None,
            captured: None,
        },
        Kind::Error,
    ];
    let texts: Vec<_> = kinds
        .into_iter()
        .map(|kind| {
            let object = Object::new(None, kind);
            object.define(Key::name("p"), Property::data(Value::Null));
            format!("{:?}", *object.data())
        })
        .collect();
    assert!(texts[0].contains("kind: Ordinary"));
    assert!(texts[1].contains("kind: Array(2)"));
    assert!(texts[2].contains("kind: Primitive(Number(1.0))"));
    assert!(texts[3].contains("kind: Function(false)"));
    assert!(texts[4].contains("kind: Error"));
    assert!(texts[0].contains("properties: Properties"));
}

#[test]
fn node_private_keys_are_hidden_own_only_and_survive_prevent_extensions() {
    let mut realm = Realm::new();
    let symbol = Symbol::private("node:transfer_mode");
    let weak = symbol.downgrade();
    assert_eq!(weak.upgrade().unwrap(), symbol);
    assert_eq!(
        symbol.descriptive(),
        JsStr::from("Symbol(node:transfer_mode)")
    );
    let key = Key::Symbol(symbol);
    let parent = realm.object();
    parent.prevent_extensions();
    let value = Value::Object(parent.clone());
    crate::ops::set(&mut realm, &value, &key, Value::Number(3.0)).unwrap();
    assert_eq!(number(parent.own_property(&key)), Some(3.0));
    assert!(!parent.own_property(&key).unwrap().enumerable);
    assert!(parent.own_keys().is_empty());
    let child = Value::Object(Object::new(Some(parent.clone()), Kind::Ordinary));
    assert!(matches!(
        crate::ops::get(&mut realm, &child, &key).unwrap(),
        Value::Undefined
    ));
    assert!(!crate::ops::has_property(&mut realm, &key, &child).unwrap());
    assert!(crate::ops::has_property(&mut realm, &key, &value).unwrap());
    crate::ops::set(&mut realm, &child, &key, Value::Number(2.0)).unwrap();
    assert_eq!(number(parent.own_property(&key)), Some(3.0));
    assert!(crate::ops::delete(&mut realm, &child, &key).unwrap());
    assert!(crate::ops::delete(&mut realm, &value, &key).unwrap());
    assert!(!parent.define_own_property(&key, &Descriptor::default()));
    crate::ops::set(&mut realm, &value, &key, Value::Number(3.0)).unwrap();
    assert!(parent.define_own_property(
        &key,
        &Descriptor {
            value: Some(Value::Number(4.0)),
            writable: Some(false),
            enumerable: Some(true),
            configurable: Some(false),
            ..Descriptor::default()
        }
    ));
    assert!(!parent.own_property(&key).unwrap().enumerable);
    assert!(parent.define_own_property(
        &key,
        &Descriptor {
            enumerable: Some(true),
            ..Descriptor::default()
        }
    ));
    assert!(crate::ops::set(&mut realm, &value, &key, Value::Number(1.0)).is_err());
    assert!(crate::ops::delete(&mut realm, &value, &key).is_err());
    assert_eq!(number(parent.own_property(&key)), Some(4.0));
    assert!(parent.own_keys().is_empty());
}

#[test]
fn many_properties_are_found_by_fingerprint_through_removal_and_growth() {
    let object = Object::new(None, Kind::Ordinary);
    let symbol = crate::Symbol::new(None);
    let name = |index: usize| Key::String(JsStr::from(alloc::format!("p{index}").as_str()));
    for index in 0..40 {
        object.define(name(index), data(index as f64));
    }
    object.define(Key::Index(7), data(-7.0));
    object.define(Key::Symbol(symbol.clone()), data(-1.0));
    for index in 0..40 {
        assert_eq!(
            number(object.own_property(&name(index))),
            Some(index as f64)
        );
    }
    // An equal key from another buffer, and a view of a longer string.
    let sliced = JsStr::from("xp39").slice(1, 4);
    assert_eq!(
        number(object.own_property(&Key::String(sliced))),
        Some(39.0)
    );
    assert_eq!(number(object.own_property(&Key::Index(7))), Some(-7.0));
    assert_eq!(
        number(object.own_property(&Key::Symbol(symbol.clone()))),
        Some(-1.0)
    );
    assert!(
        object
            .own_property(&Key::Symbol(crate::Symbol::new(None)))
            .is_none()
    );
    assert!(object.own_property(&name(40)).is_none());
    // Removing keeps the rest findable; a removed key may come back.
    for index in (0..40).step_by(3) {
        assert!(object.delete(&name(index)));
    }
    assert!(object.own_property(&name(3)).is_none());
    assert_eq!(number(object.own_property(&name(4))), Some(4.0));
    object.define(name(3), data(33.0));
    assert_eq!(number(object.own_property(&name(3))), Some(33.0));
    // Removing most slots compacts them, down to a scan.
    for index in 0..40 {
        object.delete(&name(index));
    }
    assert_eq!(keys(&object), ["7", "Symbol()"]);
    assert_eq!(
        number(object.own_property(&Key::Symbol(symbol))),
        Some(-1.0)
    );
    object.define(name(1), data(1.0));
    assert_eq!(keys(&object), ["7", "p1", "Symbol()"]);
}

#[test]
fn sized_objects_hold_more_properties_than_their_room() {
    let realm = crate::Realm::new();
    let object = realm.object_sized(2);
    assert_eq!(object.data().properties.slots.capacity(), 2);
    for (index, name) in ["a", "b", "c"].iter().enumerate() {
        object.define(Key::name(name), data(index as f64));
    }
    assert_eq!(keys(&object), ["a", "b", "c"]);
    assert_eq!(number(object.own_property(&Key::name("c"))), Some(2.0));
}

/// Every value a program makes is an object, so each byte of one counts:
/// what few objects need, such as mapped arguments, private elements and
/// the table for many properties, is kept apart, and what only functions
/// have is part of their kind. With its reference counts and borrow flag
/// an object fills a 128-byte block of the allocator.
#[test]
fn objects_stay_small() {
    let size = core::mem::size_of::<ObjectData>();
    assert!(size <= 104, "an object takes {size} bytes");
    assert!(core::mem::size_of::<Properties>() <= 48);
    // A property's value takes no more room than the value.
    assert_eq!(
        core::mem::size_of::<Stored>(),
        core::mem::size_of::<Value>()
    );
}

/// An object's slots fill the allocator's block for as many properties as
/// objects made the same way had before it, instead of doubling.
#[test]
fn slots_grow_to_the_keys_objects_made_alike_had() {
    assert_eq!(block_room::<[u8; 24]>(9), 9);
    assert_eq!(block_room::<[u8; 24]>(11), 13);
    assert_eq!(block_room::<[u8; 24]>(50), 50);
    assert_eq!(block_room::<()>(3), 16);
    let made = |names: &[&str]| {
        let object = Object::new(None, Kind::Ordinary);
        for name in names {
            object.define(Key::name(name), data(1.0));
        }
        object
    };
    let room = |object: &Object| object.data().properties.slots.capacity();
    let names = ["a", "b", "c", "d", "e", "f", "g", "h", "i"];
    // The first object makes the shapes and grows as a vector does.
    let first = made(&names);
    assert_eq!(room(&first), block_room::<Stored>(16));
    // The next ones find where the first went.
    let second = made(&names);
    assert_eq!(room(&second), block_room::<Stored>(9));
    // One going further grows as a vector does past where they ended, and
    // the next one made like it finds where it went.
    let longer = [&names[..], &["j", "k", "l"]].concat();
    let further = made(&longer);
    let doubled = 2 * block_room::<Stored>(names.len());
    assert_eq!(room(&further), block_room::<Stored>(doubled));
    let again = made(&longer);
    assert_eq!(room(&again), block_room::<Stored>(longer.len()));
    // Objects used as maps, whose every key is new, double.
    let map = made(&["m1", "m2", "m3", "m4", "m5"]);
    assert_eq!(room(&map), block_room::<Stored>(8));
    // So do objects with shapes of their own.
    let own = made(&names);
    own.delete(&Key::name("a"));
    for name in ["j", "k", "l", "m", "n", "o", "p", "q"] {
        own.define(Key::name(name), data(1.0));
    }
    assert!(room(&own) >= 16);
    drop((first, second, further, again, map, own));
}

/// Kinds of objects that share their first keys make room for those until
/// they part ways, not for the keys of whichever kind was made last.
#[test]
fn slots_grow_to_where_kinds_part_ways() {
    let made = |names: &[&str]| {
        let object = Object::new(None, Kind::Ordinary);
        for name in names {
            object.define(Key::name(name), data(1.0));
        }
        object
    };
    let room = |object: &Object| object.data().properties.slots.capacity();
    let base = ["pos", "end", "kind", "id", "flags", "parent"];
    let long = [&base[..], &["a", "b", "c", "d", "e", "f", "g", "h"]].concat();
    let short = [&base[..], &["x"]].concat();
    let kept = (made(&long), made(&short), made(&long));
    // The last made went the long way, yet a short one grows to its own.
    let another = made(&short);
    assert_eq!(room(&another), block_room::<Stored>(short.len()));
    drop((kept, another));
}

/// Objects made alike with more properties than shapes share at first
/// come to share one: each of the first goes a key further along the
/// shared path before keeping a shape of its own. Objects used as maps,
/// whose keys no other object has, keep their own.
#[test]
fn objects_made_alike_with_many_keys_come_to_share_a_shape() {
    let names: Vec<String> = (0..30).map(|index| format!("k{index}")).collect();
    let made = |names: &[String]| {
        let object = Object::new(None, Kind::Ordinary);
        for name in names {
            object.define(Key::name(name), data(1.0));
        }
        object
    };
    let shape = |object: &Object| object.data().properties.shape.clone().unwrap();
    let objects: Vec<Object> = (0..20).map(|_| made(&names)).collect();
    assert!(shape(&objects[0]).shared.is_none());
    assert!(shape(&objects[13]).shared.is_none());
    let shared = shape(&objects[19]);
    assert!(shared.shared.is_some());
    assert!(Rc::ptr_eq(&shared, &shape(&objects[16])));
    assert_eq!(shared.position(&Key::name("k25")), Some(25));
    assert_eq!(shared.position(&Key::name("k30")), None);
    let maps: Vec<Object> = (0..3)
        .map(|map| {
            let keys: Vec<String> = (0..20).map(|index| format!("m{map}.{index}")).collect();
            made(&keys)
        })
        .collect();
    assert!(maps.iter().all(|map| shape(map).shared.is_none()));
}

/// Objects used as maps lead from the root shape to a shape for each first
/// key: objects with the same first key still share theirs, and the
/// transitions of objects gone are dropped.
#[test]
fn many_first_keys_keep_their_shapes_shared() {
    let made = |name: &str| {
        let object = Object::new(None, Kind::Ordinary);
        object.define(Key::name(name), data(1.0));
        object
    };
    let shape = |object: &Object| object.data().properties.shape.clone().unwrap();
    let maps: Vec<Object> = (0..500)
        .map(|index| made(&alloc::format!("key{index}")))
        .collect();
    let again = made("key250");
    assert!(Rc::ptr_eq(&shape(&maps[250]), &shape(&again)));
    assert_eq!(number(again.own_property(&Key::name("key250"))), Some(1.0));
    let root = root_shape().unwrap();
    let count = || root.shared.as_ref().unwrap().transitions.borrow().len();
    assert!(count() >= 500);
    drop(maps);
    drop(again);
    for index in 0..600 {
        drop(made(&alloc::format!("gone{index}")));
    }
    assert!(count() < 100, "{}", count());
    // Objects made and dropped one at a time reuse their transition.
    let before = count();
    for _ in 0..50 {
        drop(made("holder"));
    }
    assert!(count() <= before + 1, "{} {before}", count());
    // One alive with a different attribute keeps its own beside it.
    let kept = made("holder");
    let hidden = Object::new(None, Kind::Ordinary);
    hidden.define(Key::name("holder"), Property::hidden(Value::Number(1.0)));
    assert!(!Rc::ptr_eq(&shape(&kept), &shape(&hidden)));
    drop(hidden);
    let again = Object::new(None, Kind::Ordinary);
    again.define(Key::name("holder"), Property::hidden(Value::Number(2.0)));
    assert!(!Rc::ptr_eq(&shape(&kept), &shape(&again)));
    assert!(count() <= before + 2, "{} {before}", count());
}

/// Objects whose properties were made in the same order with the same
/// attributes share one shape; one that removes a key or changes one's
/// attributes gets its own, leaving the others as they were.
#[test]
fn objects_made_alike_share_their_shape() {
    let made = || {
        let object = Object::new(None, Kind::Ordinary);
        object.define(Key::name("kind"), data(1.0));
        object.define(Key::name("pos"), data(2.0));
        object
    };
    let shape = |object: &Object| object.data().properties.shape.clone().unwrap();
    let (first, second) = (made(), made());
    assert!(Rc::ptr_eq(&shape(&first), &shape(&second)));
    let other = Object::new(None, Kind::Ordinary);
    other.define(Key::name("pos"), data(2.0));
    other.define(Key::name("kind"), data(1.0));
    assert!(!Rc::ptr_eq(&shape(&first), &shape(&other)));
    assert!(second.delete(&Key::name("kind")));
    assert!(!Rc::ptr_eq(&shape(&first), &shape(&second)));
    assert_eq!(number(first.own_property(&Key::name("kind"))), Some(1.0));
    assert_eq!(keys(&second), ["pos"]);
    let third = made();
    assert!(Rc::ptr_eq(&shape(&first), &shape(&third)));
    third.define(Key::name("pos"), Property::hidden(Value::Number(3.0)));
    assert!(first.own_property(&Key::name("pos")).unwrap().enumerable);
    assert!(!third.own_property(&Key::name("pos")).unwrap().enumerable);
    assert_eq!(number(third.own_property(&Key::name("pos"))), Some(3.0));
    assert_eq!(keys(&first), ["kind", "pos"]);
    // Read-only and writable keys lead to shapes of their own.
    let frozen = Object::new(None, Kind::Ordinary);
    frozen.define(
        Key::name("kind"),
        Property {
            slot: Slot::Data {
                value: Value::Number(1.0),
                writable: false,
            },
            enumerable: true,
            configurable: true,
        },
    );
    let writable = Object::new(None, Kind::Ordinary);
    writable.define(Key::name("kind"), data(1.0));
    assert!(!Rc::ptr_eq(&shape(&frozen), &shape(&writable)));
    assert!(!frozen.write_own(&Key::name("kind"), Value::Number(2.0)));
    assert!(writable.write_own(&Key::name("kind"), Value::Number(2.0)));
    assert_eq!(number(writable.own_property(&Key::name("kind"))), Some(2.0));
    assert_eq!(number(frozen.own_property(&Key::name("kind"))), Some(1.0));
    // A shape gone with its objects keeps nothing of its keys.
    let symbol = crate::Symbol::new(None);
    let weak = symbol.downgrade();
    let keyed = made();
    keyed.define(Key::Symbol(symbol), data(0.0));
    drop(keyed);
    assert!(weak.upgrade().is_none());
    // Many keys make a shape of the object's own.
    let map = Object::new(None, Kind::Ordinary);
    for index in 0..40 {
        map.define(Key::Index(1000 + index), data(f64::from(index)));
    }
    assert!(shape(&map).shared.is_none());
    assert_eq!(number(map.own_property(&Key::Index(1039))), Some(39.0));
}

#[test]
fn functions_after_the_first_start_with_its_shape() {
    let realm = crate::Realm::new();
    let first = realm.function("first", 1, false, |_, _, _| Ok(Value::Undefined));
    let second = realm.function("second", 2, true, |_, _, _| Ok(Value::Undefined));
    let third = realm.function("", 0, false, |_, _, _| Ok(Value::Undefined));
    for (function, name, length) in [
        (&first, "first", 1.0),
        (&second, "second", 2.0),
        (&third, "", 0.0),
    ] {
        let length_property = function.own_property(&Key::name("length")).unwrap();
        assert!(!length_property.enumerable && length_property.configurable);
        assert!(matches!(
            length_property.slot,
            Slot::Data { value: Value::Number(found), writable: false } if found == length
        ));
        let name_property = function.own_property(&Key::name("name")).unwrap();
        assert!(!name_property.enumerable && name_property.configurable);
        let Slot::Data {
            value: Value::String(found),
            writable: false,
        } = name_property.slot
        else {
            panic!("{name_property:?}");
        };
        assert_eq!(found.to_string(), name);
    }
    assert_eq!(first.own_keys(), [Key::name("length"), Key::name("name")]);
    assert_eq!(
        second.own_keys(),
        [
            Key::name("length"),
            Key::name("name"),
            Key::name("prototype")
        ]
    );
    // Changing one function's properties leaves the others'.
    second.define(Key::name("name"), Property::data(Value::str("renamed")));
    third.define(Key::name("extra"), data(1.0));
    let name = first.own_property(&Key::name("name")).unwrap();
    assert!(matches!(
        name.slot,
        Slot::Data {
            writable: false,
            ..
        }
    ));
    assert!(first.own_property(&Key::name("extra")).is_none());
    assert_eq!(number(third.own_property(&Key::name("extra"))), Some(1.0));
}

#[test]
fn arguments_objects_hold_their_values_length_callee_and_iterator() {
    let realm = crate::Realm::new();
    let values = [Value::Number(1.0), Value::str("two"), Value::Undefined];
    let arguments = realm.arguments(&values);
    let iterator = Key::Symbol(realm.symbols.iterator.clone());
    assert_eq!(
        arguments.own_keys(),
        [
            Key::Index(0),
            Key::Index(1),
            Key::Index(2),
            Key::name("length"),
            Key::name("callee"),
            iterator.clone(),
        ]
    );
    assert_eq!(number(arguments.own_property(&Key::Index(0))), Some(1.0));
    let element = arguments.own_property(&Key::Index(1)).unwrap();
    assert!(element.enumerable && element.configurable);
    let length = arguments.own_property(&Key::name("length")).unwrap();
    assert!(!length.enumerable && length.configurable);
    assert_eq!(number(Some(length)), Some(3.0));
    let callee = arguments.own_property(&Key::name("callee")).unwrap();
    assert!(!callee.enumerable && !callee.configurable);
    assert!(matches!(
        callee.slot,
        Slot::Accessor {
            get: Some(_),
            set: Some(_)
        }
    ));
    assert!(arguments.own_property(&iterator).is_some());
    // The object changes as any other: keys added and replaced.
    arguments.define(Key::Index(5), data(6.0));
    arguments.define(Key::Index(0), data(7.0));
    assert_eq!(number(arguments.own_property(&Key::Index(5))), Some(6.0));
    assert_eq!(number(arguments.own_property(&Key::Index(0))), Some(7.0));
    // Without values, the same keys but the indices.
    let empty = realm.arguments(&[]);
    assert_eq!(
        empty.own_keys(),
        [Key::name("length"), Key::name("callee"), iterator]
    );
}

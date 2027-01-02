//! The HTML structured clone algorithm, for `structuredClone` and for the
//! values Electron IPC and the preload bridge pass between contexts:
//! primitives, primitive wrappers, dates, regular expressions, maps, sets,
//! errors, array buffers and typed arrays, arrays and plain objects, with
//! shared references and cycles kept. Contexts on one thread clone from one
//! realm into the other; for a realm on another thread a value becomes a
//! [`Sent`], which owns its data, and that realm rebuilds it.

use crate::prelude::*;

use alloc::boxed::Box;

use crate::{ArrayData, ErrorKind, Key, Kind, Object, Realm, Thrown, Value, ops};

pub(crate) fn install(realm: &mut Realm) {
    let function = realm.function("structuredClone", 1, false, |realm, _, args| {
        if args
            .get(1)
            .is_some_and(|options| !matches!(options, Value::Undefined))
        {
            return Err(realm.throw(
                ErrorKind::Type,
                "structuredClone options are not supported by the native target",
            ));
        }
        let value = args.first().cloned().unwrap_or(Value::Undefined);
        let mut cloner = Cloner {
            source: None,
            seen: Vec::new(),
        };
        cloner.clone(realm, &value)
    });
    realm.set_global("structuredClone", Value::Object(function));
}

/// Structured-clones a value from one native execution context into
/// another. This is shared by Electron IPC and the isolated preload bridge.
pub(crate) fn clone_between(
    source_realm: &mut Realm,
    target_realm: &mut Realm,
    value: &Value,
) -> Result<Value, Thrown> {
    let mut cloner = Cloner {
        source: Some(source_realm),
        seen: Vec::new(),
    };
    cloner.clone(target_realm, value)
}

/// Structured-clones a value within one context, as `structuredClone` does.
pub(crate) fn clone_within(realm: &mut Realm, value: &Value) -> Result<Value, Thrown> {
    let mut cloner = Cloner {
        source: None,
        seen: Vec::new(),
    };
    cloner.clone(realm, value)
}

/// One cloning: where values come from, and the objects already cloned.
struct Cloner<'s> {
    /// The context the value comes from; `None` when it is the target's.
    source: Option<&'s mut Realm>,
    seen: Vec<(Object, Object)>,
}

/// What a source object is, read before any of its properties.
enum Shape {
    Wrapper(Value),
    Date(f64),
    RegExp(Vec<u16>, String),
    Collection(bool, Vec<(Value, Value)>),
    Buffer(Vec<u8>),
    View(&'static str, Vec<u8>),
    Error,
    Array(u32),
    Plain,
}

impl Cloner<'_> {
    fn unclonable(target: &Realm, what: &str) -> Thrown {
        unclonable(target, what)
    }

    /// `object[key]` in the source context.
    fn read(&mut self, target: &mut Realm, object: &Object, key: &Key) -> Result<Value, Thrown> {
        let base = Value::Object(object.clone());
        match &mut self.source {
            Some(source) => ops::get(source, &base, key).map_err(|_| {
                target.throw(ErrorKind::Type, "value cannot be cloned between contexts")
            }),
            None => ops::get(target, &base, key),
        }
    }

    fn clone(&mut self, target: &mut Realm, value: &Value) -> Result<Value, Thrown> {
        let Some(source) = value.as_object() else {
            return match value {
                Value::Symbol(_) => Err(Self::unclonable(target, "Symbol()")),
                _ => Ok(value.clone()),
            };
        };
        if let Some((_, clone)) = self.seen.iter().find(|(known, _)| known == source) {
            return Ok(Value::Object(clone.clone()));
        }
        // Read the source's internal state before any accessor runs:
        // getters may change the object being cloned.
        let shape = match shape_of(target, source)? {
            Some(shape) => shape,
            None => return Err(Self::unclonable(target, "function")),
        };
        let clone = match shape {
            Shape::Wrapper(primitive) => {
                let clone = ops::to_object(target, &primitive)?;
                self.seen.push((source.clone(), clone.clone()));
                return Ok(Value::Object(clone));
            }
            Shape::Date(time) => date(target, time),
            Shape::RegExp(pattern, flags) => {
                match crate::regexp_builtin::literal(target, &pattern, &flags)? {
                    Value::Object(object) => object,
                    _ => return Err(Self::unclonable(target, "RegExp")),
                }
            }
            Shape::Collection(set, entries) => {
                let clone = construct(target, if set { "Set" } else { "Map" }, &[])?;
                self.seen.push((source.clone(), clone.clone()));
                let method = Key::name(if set { "add" } else { "set" });
                let method = ops::get(target, &Value::Object(clone.clone()), &method)?;
                for (key, value) in entries {
                    let key = self.clone(target, &key)?;
                    let value = if set {
                        Value::Undefined
                    } else {
                        self.clone(target, &value)?
                    };
                    ops::call(target, &method, Value::Object(clone.clone()), &[key, value])?;
                }
                return Ok(Value::Object(clone));
            }
            Shape::Buffer(bytes) => buffer(target, bytes)?,
            Shape::View(name, bytes) => view(target, name, bytes)?,
            Shape::Error => {
                // The clone is an error of the same standard kind.
                let name = self.read(target, source, &Key::name("name"))?;
                let kind = error_kind(&name);
                let message = self.read(target, source, &Key::name("message"))?;
                let message = match message {
                    Value::Undefined => None,
                    message => Some(ops::to_string(target, &message)?),
                };
                let clone = error(target, kind, message)?;
                self.seen.push((source.clone(), clone.clone()));
                for key in ["stack", "cause"] {
                    let key = Key::name(key);
                    if source.own_property(&key).is_some() {
                        let value = self.read(target, source, &key)?;
                        let value = self.clone(target, &value)?;
                        clone.define(key, crate::Property::hidden(value));
                    }
                }
                return Ok(Value::Object(clone));
            }
            Shape::Array(length) => {
                let clone = array(target, length);
                self.seen.push((source.clone(), clone.clone()));
                self.properties(target, source, &clone)?;
                return Ok(Value::Object(clone));
            }
            Shape::Plain => {
                let clone = plain(target);
                self.seen.push((source.clone(), clone.clone()));
                self.properties(target, source, &clone)?;
                return Ok(Value::Object(clone));
            }
        };
        self.seen.push((source.clone(), clone.clone()));
        Ok(Value::Object(clone))
    }

    /// Copies the source's own enumerable string-keyed properties.
    fn properties(
        &mut self,
        target: &mut Realm,
        source: &Object,
        clone: &Object,
    ) -> Result<(), Thrown> {
        for key in source.own_keys() {
            if matches!(key, Key::Symbol(_))
                || !source
                    .own_property(&key)
                    .is_some_and(|property| property.enumerable)
            {
                continue;
            }
            let value = self.read(target, source, &key)?;
            let value = self.clone(target, &value)?;
            clone.define(key, crate::Property::data(value));
        }
        Ok(())
    }
}

/// A target-context global constructor called with arguments.
fn construct(target: &mut Realm, name: &str, args: &[Value]) -> Result<Object, Thrown> {
    let global = Value::Object(target.global_object());
    let constructor = ops::get(target, &global, &Key::name(name))?;
    match ops::construct(target, &constructor, args)? {
        Value::Object(object) => Ok(object),
        _ => Err(unclonable(target, name)),
    }
}

fn unclonable(realm: &Realm, what: &str) -> Thrown {
    realm.throw(ErrorKind::Type, &format!("{what} could not be cloned."))
}

/// What `source` is, read before any of its properties, as `realm` clones
/// it; `None` for a function.
fn shape_of(realm: &Realm, source: &Object) -> Result<Option<Shape>, Thrown> {
    let data = source.data();
    Ok(Some(match &data.kind {
        Kind::Primitive(wrapped) => Shape::Wrapper(match wrapped {
            crate::object::Wrapped::Boolean(value) => Value::Boolean(*value),
            crate::object::Wrapped::Number(value) => Value::Number(*value),
            crate::object::Wrapped::String(value) => Value::String(value.clone()),
            crate::object::Wrapped::BigInt(value) => Value::BigInt(value.clone()),
        }),
        Kind::Date(time) => Shape::Date(*time),
        Kind::RegExp(regexp) => {
            Shape::RegExp(regexp.source.units().to_vec(), regexp.flags.to_rust_lossy())
        }
        Kind::Collection(collection) => {
            Shape::Collection(collection.set, collection.snapshot(usize::MAX))
        }
        Kind::ArrayBuffer(bytes) => Shape::Buffer(bytes.borrow().clone()),
        Kind::TypedArray(view) => {
            let bytes = view.bytes.borrow();
            let width = view.element.size();
            let end = (view.offset + view.length * width).min(bytes.len());
            Shape::View(
                view.element.name(),
                bytes[view.offset.min(end)..end].to_vec(),
            )
        }
        Kind::Error => Shape::Error,
        Kind::Array(array) => Shape::Array(array.length()),
        Kind::Ordinary => Shape::Plain,
        Kind::Function { .. } | Kind::BuiltinConstructor { .. } | Kind::BoundFunction { .. } => {
            return Ok(None);
        }
        _ => {
            return Err(realm.throw(
                ErrorKind::Type,
                "This object type cannot be cloned by the native target",
            ));
        }
    }))
}

fn date(target: &Realm, time: f64) -> Object {
    Object::new(Some(target.date_prototype.clone()), Kind::Date(time))
}

fn buffer(target: &mut Realm, bytes: Vec<u8>) -> Result<Object, Thrown> {
    let clone = construct(target, "ArrayBuffer", &[Value::Number(bytes.len() as f64)])?;
    if let Kind::ArrayBuffer(storage) = &clone.data().kind {
        *storage.borrow_mut() = bytes;
    }
    Ok(clone)
}

fn view(target: &mut Realm, name: &str, bytes: Vec<u8>) -> Result<Object, Thrown> {
    let buffer = buffer(target, bytes)?;
    construct(target, name, &[Value::Object(buffer)])
}

/// The standard error constructor an error named `name` is cloned as.
fn error_kind(name: &Value) -> &'static str {
    let name = match name {
        Value::String(name) => name.to_rust_lossy(),
        _ => String::new(),
    };
    [
        "EvalError",
        "RangeError",
        "ReferenceError",
        "SyntaxError",
        "TypeError",
        "URIError",
    ]
    .into_iter()
    .find(|known| *known == name)
    .unwrap_or("Error")
}

fn error(target: &mut Realm, kind: &str, message: Option<crate::JsStr>) -> Result<Object, Thrown> {
    let message: Vec<Value> = message.into_iter().map(Value::String).collect();
    construct(target, kind, &message)
}

fn array(target: &Realm, length: u32) -> Object {
    let clone = Object::new(
        Some(target.array_prototype.clone()),
        Kind::Array(ArrayData::new(Vec::new())),
    );
    clone.define_own_property(
        &Key::name("length"),
        &crate::Descriptor {
            value: Some(Value::Number(f64::from(length))),
            ..crate::Descriptor::default()
        },
    );
    clone
}

fn plain(target: &Realm) -> Object {
    Object::new(Some(target.object_prototype.clone()), Kind::Ordinary)
}

/// A structured clone that owns its data, for a realm on another thread to
/// rebuild with [`receive`]: what messages to and from workers running on
/// threads of their own carry. Objects are numbered in the order they are
/// first met; a later reference to one is [`Sent::Seen`].
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Sent {
    Undefined,
    Null,
    Boolean(bool),
    Number(f64),
    String(Vec<u16>),
    BigInt(crate::bigint::BigInt),
    Wrapper(Box<Sent>),
    Date(f64),
    RegExp(Vec<u16>, String),
    Map(Vec<(Sent, Sent)>),
    Set(Vec<Sent>),
    Buffer(Vec<u8>),
    View(&'static str, Vec<u8>),
    Error {
        kind: &'static str,
        message: Option<Vec<u16>>,
        fields: Vec<(&'static str, Sent)>,
    },
    Array(u32, Vec<(SentKey, Sent)>),
    Plain(Vec<(SentKey, Sent)>),
    Seen(usize),
}

/// A property key of a [`Sent`] object.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SentKey {
    Index(u32),
    Name(Vec<u16>),
}

/// Structured-clones `value` of `realm` into a form another thread's realm
/// rebuilds.
// Threaded workers, next, post what these make.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn send(realm: &mut Realm, value: &Value) -> Result<Sent, Thrown> {
    Sender { seen: Vec::new() }.send(realm, value)
}

/// Rebuilds in `realm` a value another realm sent.
// Threaded workers, next, post what these make.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn receive(realm: &mut Realm, sent: Sent) -> Result<Value, Thrown> {
    Receiver { seen: Vec::new() }.receive(realm, sent)
}

struct Sender {
    seen: Vec<Object>,
}

impl Sender {
    fn send(&mut self, realm: &mut Realm, value: &Value) -> Result<Sent, Thrown> {
        let source = match value {
            Value::Undefined => return Ok(Sent::Undefined),
            Value::Null => return Ok(Sent::Null),
            Value::Boolean(value) => return Ok(Sent::Boolean(*value)),
            Value::Number(value) => return Ok(Sent::Number(*value)),
            Value::String(text) => return Ok(Sent::String(text.units().to_vec())),
            Value::BigInt(value) => return Ok(Sent::BigInt((**value).clone())),
            Value::Symbol(_) => return Err(unclonable(realm, "Symbol()")),
            Value::Object(object) => object,
        };
        if let Some(index) = self.seen.iter().position(|known| known == source) {
            return Ok(Sent::Seen(index));
        }
        self.seen.push(source.clone());
        let Some(shape) = shape_of(realm, source)? else {
            return Err(unclonable(realm, "function"));
        };
        Ok(match shape {
            Shape::Wrapper(primitive) => Sent::Wrapper(Box::new(self.send(realm, &primitive)?)),
            Shape::Date(time) => Sent::Date(time),
            Shape::RegExp(pattern, flags) => Sent::RegExp(pattern, flags),
            Shape::Collection(true, entries) => Sent::Set(
                entries
                    .iter()
                    .map(|(key, _)| self.send(realm, key))
                    .collect::<Result<_, _>>()?,
            ),
            Shape::Collection(false, entries) => Sent::Map(
                entries
                    .iter()
                    .map(|(key, value)| Ok((self.send(realm, key)?, self.send(realm, value)?)))
                    .collect::<Result<_, Thrown>>()?,
            ),
            Shape::Buffer(bytes) => Sent::Buffer(bytes),
            Shape::View(name, bytes) => Sent::View(name, bytes),
            Shape::Error => {
                let base = Value::Object(source.clone());
                let name = ops::get(realm, &base, &Key::name("name"))?;
                let kind = error_kind(&name);
                let message = match ops::get(realm, &base, &Key::name("message"))? {
                    Value::Undefined => None,
                    message => Some(ops::to_string(realm, &message)?.units().to_vec()),
                };
                let mut fields = Vec::new();
                for field in ["stack", "cause"] {
                    let key = Key::name(field);
                    if source.own_property(&key).is_some() {
                        let value = ops::get(realm, &base, &key)?;
                        fields.push((field, self.send(realm, &value)?));
                    }
                }
                Sent::Error {
                    kind,
                    message,
                    fields,
                }
            }
            Shape::Array(length) => Sent::Array(length, self.properties(realm, source)?),
            Shape::Plain => Sent::Plain(self.properties(realm, source)?),
        })
    }

    /// The source's own enumerable string-keyed properties.
    fn properties(
        &mut self,
        realm: &mut Realm,
        source: &Object,
    ) -> Result<Vec<(SentKey, Sent)>, Thrown> {
        let mut properties = Vec::new();
        for key in source.own_keys() {
            let sent = match &key {
                Key::Symbol(_) => continue,
                Key::Index(index) => SentKey::Index(*index),
                Key::String(name) => SentKey::Name(name.units().to_vec()),
            };
            if !source
                .own_property(&key)
                .is_some_and(|property| property.enumerable)
            {
                continue;
            }
            let value = ops::get(realm, &Value::Object(source.clone()), &key)?;
            properties.push((sent, self.send(realm, &value)?));
        }
        Ok(properties)
    }
}

struct Receiver {
    seen: Vec<Object>,
}

impl Receiver {
    /// Numbers a rebuilt object, in the order the sender met it.
    fn met(&mut self, object: Object) -> Value {
        self.seen.push(object.clone());
        Value::Object(object)
    }

    fn receive(&mut self, realm: &mut Realm, sent: Sent) -> Result<Value, Thrown> {
        Ok(match sent {
            Sent::Undefined => Value::Undefined,
            Sent::Null => Value::Null,
            Sent::Boolean(value) => Value::Boolean(value),
            Sent::Number(value) => Value::Number(value),
            Sent::String(units) => Value::String(crate::JsStr::from_units(&units)),
            Sent::BigInt(value) => Value::BigInt(alloc::rc::Rc::new(value)),
            Sent::Seen(index) => match self.seen.get(index) {
                Some(object) => Value::Object(object.clone()),
                None => return Err(unclonable(realm, "a reference")),
            },
            Sent::Wrapper(primitive) => {
                // Primitives take no number, so the wrapper's comes next.
                let primitive = self.receive(realm, *primitive)?;
                let object = ops::to_object(realm, &primitive)?;
                self.met(object)
            }
            Sent::Date(time) => {
                let object = date(realm, time);
                self.met(object)
            }
            Sent::RegExp(pattern, flags) => {
                match crate::regexp_builtin::literal(realm, &pattern, &flags)? {
                    Value::Object(object) => self.met(object),
                    _ => return Err(unclonable(realm, "RegExp")),
                }
            }
            Sent::Map(entries) => {
                let map = construct(realm, "Map", &[])?;
                let value = self.met(map);
                let method = ops::get(realm, &value, &Key::name("set"))?;
                for (key, entry) in entries {
                    let key = self.receive(realm, key)?;
                    let entry = self.receive(realm, entry)?;
                    ops::call(realm, &method, value.clone(), &[key, entry])?;
                }
                value
            }
            Sent::Set(entries) => {
                let set = construct(realm, "Set", &[])?;
                let value = self.met(set);
                let method = ops::get(realm, &value, &Key::name("add"))?;
                for key in entries {
                    let key = self.receive(realm, key)?;
                    ops::call(realm, &method, value.clone(), &[key])?;
                }
                value
            }
            Sent::Buffer(bytes) => {
                let object = buffer(realm, bytes)?;
                self.met(object)
            }
            Sent::View(name, bytes) => {
                let object = view(realm, name, bytes)?;
                self.met(object)
            }
            Sent::Error {
                kind,
                message,
                fields,
            } => {
                let message = message.map(|units| crate::JsStr::from_units(&units));
                let object = error(realm, kind, message)?;
                let value = self.met(object.clone());
                for (field, sent) in fields {
                    let field_value = self.receive(realm, sent)?;
                    object.define(Key::name(field), crate::Property::hidden(field_value));
                }
                value
            }
            Sent::Array(length, properties) => {
                let object = array(realm, length);
                let value = self.met(object.clone());
                self.properties(realm, &object, properties)?;
                value
            }
            Sent::Plain(properties) => {
                let object = plain(realm);
                let value = self.met(object.clone());
                self.properties(realm, &object, properties)?;
                value
            }
        })
    }

    fn properties(
        &mut self,
        realm: &mut Realm,
        object: &Object,
        properties: Vec<(SentKey, Sent)>,
    ) -> Result<(), Thrown> {
        for (key, sent) in properties {
            let key = match key {
                SentKey::Index(index) => Key::Index(index),
                SentKey::Name(units) => Key::from_js(&crate::JsStr::from_units(&units)),
            };
            let value = self.receive(realm, sent)?;
            object.define(key, crate::Property::data(value));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;

//! Objects: a prototype link, ordered own properties and an optional native
//! behavior (array storage or a compiled function with its environment).
//!
//! Handles are reference counted. Acyclic data is released as soon as its
//! last handle goes; cyclic data needs the bounded cycle detection planned in
//! the design before applications with cycles can claim bounded memory.

#[allow(unused_imports)]
use crate::prelude::*;

use crate::binding::Binding;
use crate::realm::Realm;
use crate::string::JsStr;
use crate::symbol::Symbol;
use crate::table::HashMap;
use crate::value::{Completion, Value};
use alloc::rc::{Rc, Weak};
use core::cell::{Ref, RefCell, RefMut};
use core::fmt;

/// A property key. Canonical array indexes are kept numerically so that own
/// keys enumerate in ascending index order before string keys.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    /// A canonical array index, below 2³² − 1.
    Index(u32),
    /// Any other string key.
    String(JsStr),
    /// A symbol key.
    Symbol(Symbol),
}

impl Key {
    /// The key for a string, canonicalizing array indexes.
    pub fn from_js(text: &JsStr) -> Key {
        let units = text.units();
        let canonical = !units.is_empty()
            && units.len() <= 10
            && units.iter().all(|unit| (0x30..=0x39).contains(unit))
            && (units.len() == 1 || units[0] != 0x30);
        if canonical {
            let value = units
                .iter()
                .fold(0u64, |value, unit| value * 10 + u64::from(unit - 0x30));
            if value < u64::from(u32::MAX) {
                return Key::Index(value as u32);
            }
        }
        Key::String(text.clone())
    }

    /// The key for Rust text.
    pub fn name(text: &str) -> Key {
        Key::from_js(&JsStr::from(text))
    }

    /// Node's internal keys are own-only, hidden from reflection lists.
    pub(crate) fn is_private(&self) -> bool {
        matches!(self, Key::Symbol(symbol) if symbol.is_private())
    }

    /// The key as text, for messages and enumeration; symbols give their
    /// descriptive string.
    pub fn to_js(&self) -> JsStr {
        match self {
            Key::Index(index) => JsStr::from(index.to_string().as_str()),
            Key::String(text) => text.clone(),
            Key::Symbol(symbol) => symbol.descriptive(),
        }
    }
}

/// Where a property's value comes from.
#[derive(Clone, Debug)]
pub enum Slot {
    /// A stored value.
    Data {
        /// The value.
        value: Value,
        /// Whether assignment may change it.
        writable: bool,
    },
    /// Getter and setter functions.
    Accessor {
        /// The getter, if any.
        get: Option<Object>,
        /// The setter, if any.
        set: Option<Object>,
    },
}

/// An own property.
#[derive(Clone, Debug)]
pub struct Property {
    /// The value or accessors.
    pub slot: Slot,
    /// Whether enumeration includes it.
    pub enumerable: bool,
    /// Whether it may be deleted or redefined.
    pub configurable: bool,
}

impl Property {
    /// A writable, enumerable, configurable data property, as assignment
    /// and object literals create.
    pub fn data(value: Value) -> Property {
        Property {
            slot: Slot::Data {
                value,
                writable: true,
            },
            enumerable: true,
            configurable: true,
        }
    }

    /// A writable, configurable, non-enumerable data property, as built-in
    /// methods are defined.
    pub fn hidden(value: Value) -> Property {
        Property {
            enumerable: false,
            ..Property::data(value)
        }
    }
}

/// What [`Object::cached_property`] found.
pub(crate) enum Cached {
    /// The property, on the object or its prototype chain.
    Found(Property),
    /// No object on the chain has it.
    Absent,
    /// The chain has objects whose properties need the general lookup.
    Unknown,
}

/// The longest prototype chain the cached lookup walks.
const CACHED_DEPTH: usize = 8;

/// What [`Object::cached_near`] found where a read's cache remembers.
pub(crate) enum Near {
    /// A data property's value.
    Value(Value),
    /// An accessor property's getter.
    Getter(Object),
    /// Nothing there it can be sure of: the general lookup decides.
    Unsure,
}

/// Whether an object's own property of a string key is its stored one:
/// arrays and string wrappers own their length themselves, and proxies,
/// environments and typed arrays answer string keys their own ways.
fn plain_for(data: &ObjectData, key: &Key) -> bool {
    !data.has_mapped_arguments()
        && !(data.prototype_pending() && is_prototype(key))
        && match &data.kind {
            Kind::Proxy(_) | Kind::Environment | Kind::TypedArray(_) => false,
            Kind::Array(_) | Kind::Primitive(Wrapped::String(_)) => !is_length(key),
            _ => true,
        }
}

/// The stored property at `slot` of `data` when its key there is `key`.
fn near_at(data: &ObjectData, slot: usize, key: &Key) -> Option<Near> {
    let properties = &data.properties;
    let entry = properties.shape.as_ref()?.keys.get(slot)?;
    if entry.key.as_ref() != Some(key) {
        return None;
    }
    Some(match properties.slots.get(slot)? {
        Stored::Data(value) => Near::Value(value.clone()),
        Stored::Accessor(pair) => match &pair.0 {
            Some(getter) => Near::Getter(getter.clone()),
            None => Near::Value(Value::Undefined),
        },
    })
}

/// What [`Object::lookup_own`] found.
pub(crate) enum OwnLookup {
    /// The own property.
    Found(Property),
    /// No own property; the prototype to look in next.
    Missing(Option<Object>),
    /// The object's own properties need [`Object::own_property`].
    Exotic,
}

/// Objects with at most this many property slots find keys by scanning
/// their fingerprints: most objects are small, and comparing a few words is
/// cheaper than probing a table.
const LINEAR_PROPERTIES: usize = 16;

/// A key's fingerprint for finding it among an object's properties: never
/// zero, equal for equal keys. String keys cache theirs.
fn key_fingerprint(key: &Key) -> u64 {
    let mix = |word: u64| {
        let word = (word ^ (word >> 31)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        (word ^ (word >> 29)) | 1
    };
    match key {
        Key::String(text) => text.fingerprint(),
        Key::Index(index) => mix(u64::from(*index) ^ 0x5bd1_e995_0000_0000),
        Key::Symbol(symbol) => mix(symbol.address() as u64),
    }
}

/// Own properties in creation order: the object's slots, and the shape that
/// names them. Objects made alike share their shape, so each keeps only its
/// values.
#[derive(Debug, Default)]
struct Properties {
    shape: Option<Rc<Shape>>,
    /// The value or accessors of each of the shape's keys; a removed key's
    /// slot holds `undefined` until the shape is compacted.
    slots: Vec<Stored>,
}

/// The keys of objects whose own properties were made in the same order
/// with the same attributes. A shared shape leads, for each key added to
/// it, to the shared shape with that key last, made once; an object that
/// removes a key or changes one's attributes gets a shape of its own, which
/// it changes in place, as do objects with many keys.
#[derive(Debug)]
struct Shape {
    keys: Vec<ShapeKey>,
    /// Removed keys, in a shape of one object's own.
    removed: u32,
    /// A bit for each key's fingerprint, so most keys an object lacks, as in
    /// lookups along prototype chains, are refused without a search.
    bloom: u64,
    /// Once there are more keys than a scan suits.
    index: Option<alloc::boxed::Box<Index>>,
    /// Set for a shared shape.
    shared: Option<Shared>,
    /// For a shape of an object's own, the shared shape the object left,
    /// held so that objects made alike see others went that way.
    origin: Option<Rc<Shape>>,
}

/// What a shared shape keeps beyond its keys.
#[derive(Debug)]
struct Shared {
    /// The shapes adding a key leads to, by that key's fingerprint and the
    /// order they were made. They hold nothing once their objects are gone,
    /// not even the key, and are dropped as their number doubles. A tree,
    /// as the root shape alone leads to a shape for each first key objects
    /// used as maps have: a sorted list moved half its entries for each.
    transitions: RefCell<alloc::collections::BTreeMap<(u64, u32), Weak<Shape>>>,
    /// The shape last followed from this one, tried before the tree:
    /// objects made alike add the same keys, so most shapes lead on to one.
    last: RefCell<Weak<Shape>>,
    /// How many transitions were left when dead ones were last dropped.
    pruned: core::cell::Cell<usize>,
    /// How many transitions were made, which orders the next.
    made: core::cell::Cell<u32>,
    /// The shape this one adds its last key to: held, never read, so the
    /// next objects made alike pass through the same shapes.
    #[allow(dead_code)]
    parent: Option<Rc<Shape>>,
}

/// A key of a shape: its fingerprint, zero once removed, and attributes.
#[derive(Debug, Clone)]
struct ShapeKey {
    fingerprint: u64,
    key: Option<Key>,
    enumerable: bool,
    configurable: bool,
    /// For a data property: whether assignment may change it.
    writable: bool,
}

/// What an object keeps for each of its shape's keys: a data property's
/// value, whose writability is the shape's, or accessors. Accessors are
/// rare and kept apart, so a slot takes no more room than a value.
#[derive(Debug)]
enum Stored {
    Data(Value),
    Accessor(alloc::boxed::Box<(Option<Object>, Option<Object>)>),
}

impl Stored {
    /// The stored part of `slot`, and whether it is writable.
    fn of(slot: Slot) -> (Stored, bool) {
        match slot {
            Slot::Data { value, writable } => (Stored::Data(value), writable),
            Slot::Accessor { get, set } => {
                (Stored::Accessor(alloc::boxed::Box::new((get, set))), false)
            }
        }
    }
}

/// An open-addressing table of key positions plus one (zero is empty), by
/// fingerprint.
#[derive(Debug, Clone)]
struct Index {
    slots: Vec<u32>,
    /// The occupied entries, including ones for removed keys.
    indexed: usize,
}

/// Shapes with more keys than this are shared only where another object
/// went before: objects used as maps would otherwise make a shape, each a
/// copy of the last with a table of its own, for every key they add, while
/// objects a constructor makes alike, with more properties, share one
/// instead of each keeping its own. Index keys, as maps by number use, are
/// not shared either.
const SHARED_KEYS: usize = LINEAR_PROPERTIES;

/// Shapes with more keys than this are never shared.
const MOST_SHARED_KEYS: usize = 64;

/// A fingerprint's bit in [`Shape::bloom`].
fn bloom_bit(fingerprint: u64) -> u64 {
    1 << (fingerprint >> 58)
}

impl Shape {
    fn empty(shared: bool) -> Shape {
        Shape {
            keys: Vec::new(),
            removed: 0,
            bloom: 0,
            index: None,
            origin: None,
            shared: shared.then(|| Shared {
                transitions: RefCell::new(alloc::collections::BTreeMap::new()),
                last: RefCell::new(Weak::new()),
                pruned: core::cell::Cell::new(0),
                made: core::cell::Cell::new(0),
                parent: None,
            }),
        }
    }

    /// A copy for one object to change.
    fn own(&self) -> Shape {
        Shape {
            keys: self.keys.clone(),
            removed: self.removed,
            bloom: self.bloom,
            index: self.index.clone(),
            shared: None,
            origin: None,
        }
    }

    fn position(&self, key: &Key) -> Option<usize> {
        let fingerprint = key_fingerprint(key);
        if self.bloom & bloom_bit(fingerprint) == 0 {
            return None;
        }
        match &self.index {
            None => (0..self.keys.len()).find(|position| self.matches(*position, fingerprint, key)),
            Some(index) => {
                let mask = index.slots.len() - 1;
                let mut slot = (fingerprint >> 7) as usize & mask;
                loop {
                    match index.slots[slot] {
                        0 => return None,
                        stored if self.matches(stored as usize - 1, fingerprint, key) => {
                            return Some(stored as usize - 1);
                        }
                        _ => slot = (slot + 1) & mask,
                    }
                }
            }
        }
    }

    /// Whether the key at `position` is `key`, whose fingerprint is
    /// `fingerprint`.
    fn matches(&self, position: usize, fingerprint: u64, key: &Key) -> bool {
        self.keys.get(position).is_some_and(|entry| {
            entry.fingerprint == fingerprint && entry.key.as_ref() == Some(key)
        })
    }

    /// Adds a key at the end.
    fn push(&mut self, entry: ShapeKey) {
        self.bloom |= bloom_bit(entry.fingerprint);
        self.keys.push(entry);
        if let Some(index) = &self.index {
            if (index.indexed + 1) * 2 > index.slots.len() {
                self.reindex();
            } else {
                self.place(self.keys.len() - 1);
            }
        } else if self.keys.len() > LINEAR_PROPERTIES {
            self.reindex();
        }
    }

    /// Adds a key's position to the table.
    fn place(&mut self, position: usize) {
        let fingerprint = self.keys[position].fingerprint;
        let Some(index) = &mut self.index else {
            return;
        };
        let mask = index.slots.len() - 1;
        let mut slot = (fingerprint >> 7) as usize & mask;
        while index.slots[slot] != 0 {
            slot = (slot + 1) & mask;
        }
        index.slots[slot] = position as u32 + 1;
        index.indexed += 1;
    }

    /// Builds the table for the live keys, or drops it for few keys.
    fn reindex(&mut self) {
        let live = self.keys.len() - self.removed as usize;
        if self.keys.len() <= LINEAR_PROPERTIES {
            self.index = None;
            return;
        }
        self.index = Some(alloc::boxed::Box::new(Index {
            slots: alloc::vec![0; (live * 4).next_power_of_two()],
            indexed: 0,
        }));
        for position in 0..self.keys.len() {
            if self.keys[position].fingerprint != 0 {
                self.place(position);
            }
        }
    }

    /// The shared shape that follows this shared one with `entry` last.
    fn follow(self: &Rc<Shape>, entry: ShapeKey) -> Rc<Shape> {
        let shared = self
            .shared
            .as_ref()
            .expect("only shared shapes are followed");
        if let Some(next) = shared.last.borrow().upgrade()
            && next.ends_with(&entry)
        {
            return next;
        }
        let next = self.follow_tree(shared, entry);
        *shared.last.borrow_mut() = Rc::downgrade(&next);
        next
    }

    /// How many keys objects that reached this shared shape went on to
    /// have, following the shapes last followed from it up to one where
    /// they part ways, at most `limit`; for a shape no other object holds,
    /// `limit`, as objects used as maps make a new one for each key.
    fn expected_keys(self: &Rc<Shape>, limit: usize) -> usize {
        let mut shape = self.clone();
        loop {
            if shape.keys.len() >= limit {
                return limit;
            }
            let Some(shared) = shape.shared.as_ref() else {
                return shape.keys.len();
            };
            // Where objects made alike part ways, as kinds of one base do
            // after its keys, the way last taken is only one of theirs.
            if shared.transitions.borrow().len() > 1 {
                return shape.keys.len();
            }
            let next = shared.last.borrow().upgrade();
            match next {
                Some(next) => shape = next,
                // The object and this function hold a shape just made.
                None if Rc::ptr_eq(&shape, self) && Rc::strong_count(self) <= 2 => return limit,
                None => return shape.keys.len(),
            }
        }
    }

    /// Whether a shape's last key is `entry`.
    fn ends_with(&self, entry: &ShapeKey) -> bool {
        self.keys.last().is_some_and(|last| {
            last.fingerprint == entry.fingerprint
                && last.key == entry.key
                && last.enumerable == entry.enumerable
                && last.configurable == entry.configurable
                && last.writable == entry.writable
        })
    }

    /// The shared shape that follows this one with `entry` last, from the
    /// transitions or new.
    fn follow_tree(self: &Rc<Shape>, shared: &Shared, entry: ShapeKey) -> Rc<Shape> {
        let fingerprint = entry.fingerprint;
        let mut transitions = shared.transitions.borrow_mut();
        // A dead transition with the same fingerprint is reused: objects
        // made and dropped one at a time, as JSON.stringify's holders are,
        // would otherwise add one each.
        let mut dead = None;
        for (order, next) in transitions.range((fingerprint, 0)..=(fingerprint, u32::MAX)) {
            match next.upgrade() {
                Some(next) if next.ends_with(&entry) => return next,
                Some(_) => {}
                None => dead = dead.or(Some(order.1)),
            }
        }
        let mut next = Shape {
            shared: Some(Shared {
                transitions: RefCell::new(alloc::collections::BTreeMap::new()),
                last: RefCell::new(Weak::new()),
                pruned: core::cell::Cell::new(0),
                made: core::cell::Cell::new(0),
                parent: Some(self.clone()),
            }),
            ..self.own()
        };
        next.push(entry);
        let next = Rc::new(next);
        let made = dead.unwrap_or_else(|| {
            let made = shared.made.get();
            shared.made.set(made.wrapping_add(1));
            made
        });
        transitions.insert((fingerprint, made), Rc::downgrade(&next));
        if transitions.len() >= 2 * shared.pruned.get().max(8) {
            transitions.retain(|_, next| next.strong_count() > 0);
            shared.pruned.set(transitions.len());
        }
        next
    }
}

/// The size classes of the allocator executables use (nativeboat-start's
/// `CLASSES`): a vector's block is one of these when it is no larger.
const BLOCK_SIZES: [usize; 20] = [
    16, 32, 48, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448, 512, 640, 768, 896, 1024,
];

/// How many `T` the allocator's block for `count` of them holds.
fn block_room<T>(count: usize) -> usize {
    let size = core::mem::size_of::<T>().max(1);
    BLOCK_SIZES
        .iter()
        .find(|&&block| block >= count * size)
        .map_or(count, |block| block / size)
}

/// The empty shared shape objects start from, for the thread that collects
/// garbage; objects of other threads keep shapes of their own.
#[cfg(not(test))]
fn root_shape() -> Option<Rc<Shape>> {
    struct Root(core::cell::UnsafeCell<Option<Rc<Shape>>>);
    // SAFETY: only the collecting thread uses the root, below.
    unsafe impl Sync for Root {}
    static ROOT: Root = Root(core::cell::UnsafeCell::new(None));
    if !crate::gc::on_collecting_thread() {
        return None;
    }
    // SAFETY: this is the collecting thread, the only one that uses the
    // root, and nothing borrows it across this call.
    let root = unsafe { &mut *ROOT.0.get() };
    Some(
        root.get_or_insert_with(|| Rc::new(Shape::empty(true)))
            .clone(),
    )
}

#[cfg(test)]
fn root_shape() -> Option<Rc<Shape>> {
    std::thread_local! {
        static ROOT: Rc<Shape> = Rc::new(Shape::empty(true));
    }
    Some(ROOT.with(Rc::clone))
}

impl Properties {
    /// Room for `count` properties without growing.
    fn with_capacity(count: usize) -> Properties {
        Properties {
            shape: None,
            slots: Vec::with_capacity(count),
        }
    }

    fn position(&self, key: &Key) -> Option<usize> {
        self.shape.as_ref()?.position(key)
    }

    /// The property at a position [`Properties::position`] gave.
    fn property_at(&self, position: usize) -> Property {
        let entry = &self.shape.as_ref().expect("a position has a shape").keys[position];
        let slot = match &self.slots[position] {
            Stored::Data(value) => Slot::Data {
                value: value.clone(),
                writable: entry.writable,
            },
            Stored::Accessor(pair) => Slot::Accessor {
                get: pair.0.clone(),
                set: pair.1.clone(),
            },
        };
        Property {
            slot,
            enumerable: entry.enumerable,
            configurable: entry.configurable,
        }
    }

    fn get(&self, key: &Key) -> Option<Property> {
        let position = self.position(key)?;
        Some(self.property_at(position))
    }

    /// The value of the writable data property at `position`, if it is one.
    fn writable_at(&mut self, position: usize) -> Option<&mut Value> {
        let writable = self.shape.as_ref()?.keys.get(position)?.writable;
        match self.slots.get_mut(position)? {
            Stored::Data(value) if writable => Some(value),
            _ => None,
        }
    }

    /// The shape for this object alone to change.
    fn own_shape(&mut self) -> &mut Shape {
        let shape = self
            .shape
            .get_or_insert_with(|| Rc::new(Shape::empty(false)));
        if shape.shared.is_some() || Rc::get_mut(shape).is_none() {
            *shape = Rc::new(shape.own());
        }
        Rc::get_mut(shape).expect("an object's own shape is not shared")
    }

    fn insert(&mut self, key: Key, property: Property) {
        let Property {
            slot,
            enumerable,
            configurable,
        } = property;
        let (stored, writable) = Stored::of(slot);
        if let Some(position) = self.position(&key) {
            self.slots[position] = stored;
            let entry = &self.shape.as_ref().expect("a position has a shape").keys[position];
            if entry.enumerable != enumerable
                || entry.configurable != configurable
                || entry.writable != writable
            {
                let entry = &mut self.own_shape().keys[position];
                entry.enumerable = enumerable;
                entry.configurable = configurable;
                entry.writable = writable;
            }
            return;
        }
        self.push(key, stored, writable, enumerable, configurable);
    }

    /// Adds a key the properties lack.
    fn push(
        &mut self,
        key: Key,
        stored: Stored,
        writable: bool,
        enumerable: bool,
        configurable: bool,
    ) {
        let entry = ShapeKey {
            fingerprint: key_fingerprint(&key),
            key: Some(key),
            enumerable,
            configurable,
            writable,
        };
        let sharable = !matches!(entry.key, Some(Key::Index(_)));
        let shared = match &self.shape {
            None if sharable => root_shape(),
            // Past the first keys, a shape leads on only from a shape
            // another object holds, or a later shape's path or an object
            // that left it: the first objects made alike keep their own,
            // each taking the shared path a key further for the next.
            Some(shape)
                if sharable
                    && shape.shared.is_some()
                    && (shape.keys.len() < SHARED_KEYS
                        || (shape.keys.len() < MOST_SHARED_KEYS
                            && Rc::strong_count(shape) > 1)) =>
            {
                Some(shape.clone())
            }
            _ => None,
        };
        match shared {
            Some(shape) => self.shape = Some(shape.follow(entry)),
            None => {
                // An object that leaves a shared shape no other went on from
                // holds it, for the next made alike to go a key further.
                let left = self
                    .shape
                    .as_ref()
                    .filter(|shape| {
                        sharable && shape.shared.is_some() && shape.keys.len() < MOST_SHARED_KEYS
                    })
                    .cloned();
                let own = self.own_shape();
                if left.is_some() {
                    own.origin = left;
                }
                own.push(entry);
            }
        }
        if self.slots.len() == self.slots.capacity() {
            self.grow();
        }
        self.slots.push(stored);
    }

    /// Makes room for at least one more slot: as many as objects that went
    /// the same way before had keys, as the shapes they left tell, up to
    /// twice as many as there are; for a new way or an own shape, twice as
    /// many. The room is rounded up to what the allocator's block holds.
    #[inline(never)]
    fn grow(&mut self) {
        let len = self.slots.len();
        let doubled = (2 * len).max(4);
        let wanted = match &self.shape {
            Some(shape) if shape.shared.is_some() => shape.expected_keys(doubled),
            _ => doubled,
        };
        self.slots
            .reserve_exact(block_room::<Stored>(wanted.max(len + 1)) - len);
    }

    fn remove(&mut self, key: &Key) {
        let Some(position) = self.position(key) else {
            return;
        };
        // The table keeps the key's entry, which no longer matches.
        let shape = self.own_shape();
        shape.keys[position] = ShapeKey {
            fingerprint: 0,
            key: None,
            enumerable: false,
            configurable: false,
            writable: false,
        };
        shape.removed += 1;
        let compact = shape.removed as usize * 2 > shape.keys.len();
        let removed = core::mem::replace(&mut self.slots[position], Stored::Data(Value::Undefined));
        if compact {
            let shape = Rc::get_mut(self.shape.as_mut().expect("removal leaves a shape"))
                .expect("an object's own shape is not shared");
            let mut kept = 0;
            for position in 0..shape.keys.len() {
                if shape.keys[position].key.is_some() {
                    shape.keys.swap(kept, position);
                    self.slots.swap(kept, position);
                    kept += 1;
                }
            }
            shape.keys.truncate(kept);
            self.slots.truncate(kept);
            shape.bloom = shape
                .keys
                .iter()
                .fold(0, |bloom, entry| bloom | bloom_bit(entry.fingerprint));
            shape.removed = 0;
            shape.reindex();
        }
        drop(removed);
    }

    fn keys(&self) -> impl Iterator<Item = &Key> {
        self.iter().map(|(key, _)| key)
    }

    /// The keys and what is stored for them, in creation order.
    fn iter(&self) -> impl Iterator<Item = (&Key, &Stored)> {
        self.shape
            .iter()
            .flat_map(|shape| shape.keys.iter())
            .zip(&self.slots)
            .filter_map(|(entry, slot)| entry.key.as_ref().map(|key| (key, slot)))
    }

    /// Whether the key at `position` is `key`, whose fingerprint is
    /// `fingerprint`, as an inline cache checks a remembered position.
    fn holds_at(&self, position: usize, fingerprint: u64, key: &Key) -> bool {
        self.shape
            .as_ref()
            .is_some_and(|shape| shape.matches(position, fingerprint, key))
    }

    fn into_slots(self) -> Vec<Stored> {
        self.slots
    }
}

/// A compiled function body: the receiver and arguments in, a completion out.
pub type NativeCode = Rc<dyn Fn(&mut Realm, Value, &[Value]) -> Completion>;

/// A native built-in construction operation, with its explicit new target.
pub type ConstructorCode =
    Rc<dyn Fn(&mut Realm, Object, &[Value]) -> Result<Object, crate::Thrown>>;

/// What an object does beyond holding properties.
pub enum Kind {
    /// A plain object.
    Ordinary,
    /// An unmapped strict arguments object with ordinary indexed properties.
    Arguments,
    /// A symbol wrapper with the primitive symbol as its internal data.
    SymbolObject(Symbol),
    /// An array exotic object.
    Array(ArrayData),
    /// A Boolean, Number or String wrapper with its primitive value. String
    /// wrappers expose read-only index and length properties.
    Primitive(Wrapped),
    /// A function compiled to native code.
    Function {
        /// The behavior, with its closure environment captured inside.
        code: NativeCode,
        /// Whether `new` may call it.
        constructor: bool,
        /// The id of the realm that made it, whose globals its code reads.
        realm: u32,
        /// For a constructor whose `prototype` object is not made yet, the
        /// `%Object.prototype%` to make it from. As in V8, it is made when
        /// something first looks at the function's own properties, so the
        /// many functions never constructed make no object and no cycle.
        pending_prototype: Option<Object>,
        /// What a compiled closure captured, for the cycle collector. Kept
        /// here rather than on every object, so that other objects stay
        /// smaller.
        captured: Option<alloc::boxed::Box<[crate::gc::Edge]>>,
    },
    /// A native built-in with distinct call and construction behavior.
    BuiltinConstructor {
        /// The ordinary call behavior.
        code: NativeCode,
        /// The native object-creation behavior.
        construct: ConstructorCode,
    },
    /// A native bound function with its target and leading arguments.
    BoundFunction {
        /// The call behavior, capturing the bound receiver and arguments.
        code: NativeCode,
        /// The original callable object, also used for construction/instanceof.
        target: Object,
        /// Arguments prepended to construction arguments.
        arguments: Rc<[Value]>,
        /// Whether the target supports construction.
        constructor: bool,
    },
    /// An error object.
    Error,
    /// A built-in array or string iterator.
    Iterator(crate::iter::State),
    /// An insertion-ordered native Map or Set.
    Collection(crate::collection_builtin::Collection),
    /// A live native Map/Set iterator.
    CollectionIterator(crate::collection_builtin::CollectionIterator),
    /// A regular expression with its source, flags and compiled pattern.
    RegExp(crate::regexp_builtin::RegExpData),
    /// A RegExp String Iterator, as `matchAll` returns.
    RegExpStringIterator(Rc<core::cell::RefCell<crate::regexp_builtin::StringIterator>>),
    /// A promise and its reactions.
    Promise(crate::promise_builtin::Shared),
    /// A timer or immediate handle with its lifetime state.
    Timer(Rc<crate::event_loop::Timer>),
    /// A generator object and its suspended body.
    Generator(Rc<crate::coroutine::Coroutine>),
    /// An async generator object: its body and queued requests.
    AsyncGenerator(Rc<crate::coroutine::AsyncGenerator>),
    /// A native view of Windows environment variables.
    Environment,
    /// A date and its time value in milliseconds since the epoch, or NaN.
    Date(f64),
    /// An `ArrayBuffer`'s bytes.
    ArrayBuffer(crate::typed_array_builtin::Bytes),
    /// A typed array: an integer-indexed window over a buffer.
    TypedArray(crate::typed_array_builtin::View),
    /// A `DataView` over a buffer.
    DataView(crate::typed_array_builtin::DataView),
    /// A WeakMap or WeakSet.
    WeakCollection(crate::weak_builtin::WeakCollection),
    /// A WeakRef and its target.
    WeakRef(crate::weak_builtin::WeakKey),
    /// A FinalizationRegistry and its registrations.
    FinalizationRegistry(alloc::rc::Rc<crate::weak_builtin::Registry>),
    /// Data a native binding keeps for script code to hold and pass back
    /// opaquely, such as an edit-history snapshot.
    Native(alloc::rc::Rc<dyn core::any::Any>),
    /// A proxy exotic object.
    Proxy(crate::proxy_builtin::Proxy),
}

impl fmt::Debug for Kind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Kind::Ordinary => formatter.write_str("Ordinary"),
            Kind::Arguments => formatter.write_str("Arguments"),
            Kind::SymbolObject(symbol) => write!(formatter, "SymbolObject({symbol:?})"),
            Kind::Array(array) => write!(formatter, "Array({})", array.length),
            Kind::Primitive(value) => write!(formatter, "Primitive({value:?})"),
            Kind::Function { constructor, .. } => write!(formatter, "Function({constructor})"),
            Kind::BuiltinConstructor { .. } => formatter.write_str("BuiltinConstructor"),
            Kind::BoundFunction { constructor, .. } => {
                write!(formatter, "BoundFunction({constructor})")
            }
            Kind::Error => formatter.write_str("Error"),
            Kind::Iterator(state) => write!(formatter, "Iterator({state:?})"),
            Kind::Collection(collection) => write!(
                formatter,
                "Collection({}, {})",
                collection.set,
                collection.size()
            ),
            Kind::CollectionIterator(iterator) => {
                write!(formatter, "CollectionIterator({})", iterator.set)
            }
            Kind::RegExp(data) => write!(formatter, "RegExp(/{}/{})", data.source, data.flags),
            Kind::RegExpStringIterator(_) => formatter.write_str("RegExpStringIterator"),
            Kind::Promise(state) => write!(formatter, "Promise({:?})", state.borrow().state),
            Kind::Timer(state) => write!(formatter, "Timer({})", state.id.get()),
            Kind::Generator(coroutine) => write!(formatter, "Generator({coroutine:?})"),
            Kind::AsyncGenerator(_) => write!(formatter, "AsyncGenerator"),
            Kind::Environment => formatter.write_str("Environment"),
            Kind::Date(time) => write!(formatter, "Date({time})"),
            Kind::ArrayBuffer(bytes) => write!(formatter, "ArrayBuffer({})", bytes.borrow().len()),
            Kind::TypedArray(view) => write!(formatter, "{}({})", view.element.name(), view.length),
            Kind::DataView(view) => write!(formatter, "DataView({})", view.length),
            Kind::WeakCollection(collection) => {
                write!(formatter, "WeakCollection({})", collection.set)
            }
            Kind::WeakRef(_) => formatter.write_str("WeakRef"),
            Kind::FinalizationRegistry(_) => formatter.write_str("FinalizationRegistry"),
            Kind::Native(_) => formatter.write_str("Native"),
            Kind::Proxy(_) => formatter.write_str("Proxy"),
        }
    }
}

/// The state behind an object handle.
#[derive(Debug)]
pub struct ObjectData {
    /// The prototype, if any.
    pub prototype: Option<Object>,
    /// Whether properties may be added.
    pub extensible: bool,
    /// Native behavior.
    pub kind: Kind,
    properties: Properties,
    /// What few objects have, kept apart so that the others stay small.
    rare: Option<alloc::boxed::Box<Rare>>,
    /// Where the collector's registry lists the object, which it leaves
    /// when it is dropped; `u32::MAX` for objects of other threads.
    pub(crate) registered: u32,
}

/// What few objects have.
#[derive(Debug, Default)]
struct Rare {
    /// Sloppy arguments indices linked to their formal parameter bindings.
    mapped_arguments: HashMap<u32, Binding>,
    /// Private class elements, keyed by their class's private names. They are
    /// invisible to property operations and reflection.
    private: Vec<(Symbol, Property)>,
    /// What the call behavior of an object other than a compiled function,
    /// such as a bound function, captured, for the cycle collector.
    captured: Option<alloc::boxed::Box<[crate::gc::Edge]>>,
}

/// How many objects are alive, as `NATIVEBOAT_TRACE_MEMORY` reports.
static LIVE_OBJECTS: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

/// How many objects are alive on all threads.
pub fn live_objects() -> usize {
    LIVE_OBJECTS.load(core::sync::atomic::Ordering::Relaxed)
}

impl Drop for ObjectData {
    fn drop(&mut self) {
        LIVE_OBJECTS.fetch_sub(1, core::sync::atomic::Ordering::Relaxed);
        if self.registered != u32::MAX {
            crate::gc::unregister_object(self, self.registered);
        }
    }
}

impl ObjectData {
    /// Whether this is a function whose `prototype` object is yet to be
    /// made.
    fn prototype_pending(&self) -> bool {
        matches!(
            self.kind,
            Kind::Function {
                pending_prototype: Some(_),
                ..
            }
        )
    }

    fn rare_mut(&mut self) -> &mut Rare {
        self.rare.get_or_insert_with(Default::default)
    }

    fn private(&self) -> &[(Symbol, Property)] {
        self.rare
            .as_ref()
            .map(|rare| rare.private.as_slice())
            .unwrap_or(&[])
    }

    fn has_mapped_arguments(&self) -> bool {
        self.rare
            .as_ref()
            .is_some_and(|rare| !rare.mapped_arguments.is_empty())
    }

    /// The parameter binding a mapped arguments index is linked to.
    fn mapped(&self, index: u32) -> Option<&Binding> {
        self.rare.as_ref()?.mapped_arguments.get(&index)
    }

    fn unmap(&mut self, index: u32) {
        if let Some(rare) = &mut self.rare {
            rare.mapped_arguments.remove(&index);
        }
    }

    /// Calls `visit` with each reference the object holds that the cycle
    /// collector follows, each once: its prototype, property values and
    /// accessors, mapped arguments' bindings, array elements and its Map
    /// or Set storage.
    pub(crate) fn trace(&self, visit: &mut dyn FnMut(crate::gc::Target<'_>)) {
        use crate::gc::Target;
        if let Some(prototype) = &self.prototype {
            visit(Target::Object(&prototype.0));
        }
        let slot = |slot: &Slot, visit: &mut dyn FnMut(Target<'_>)| match slot {
            Slot::Data { value, .. } => {
                if let Some(target) = Target::of(value) {
                    visit(target);
                }
            }
            Slot::Accessor { get, set } => {
                for function in [get, set].into_iter().flatten() {
                    visit(Target::Object(&function.0));
                }
            }
        };
        // A removed key's slot holds `undefined`.
        for own in &self.properties.slots {
            match own {
                Stored::Data(value) => {
                    if let Some(target) = Target::of(value) {
                        visit(target);
                    }
                }
                Stored::Accessor(pair) => {
                    for function in [&pair.0, &pair.1].into_iter().flatten() {
                        visit(Target::Object(&function.0));
                    }
                }
            }
        }
        for (_, own) in self.private() {
            slot(&own.slot, visit);
        }
        for binding in self
            .rare
            .iter()
            .flat_map(|rare| rare.mapped_arguments.values())
        {
            visit(Target::Cell(binding));
        }
        let captured = match &self.kind {
            Kind::Function {
                captured: Some(edges),
                ..
            } => &edges[..],
            _ => self
                .rare
                .as_ref()
                .and_then(|rare| rare.captured.as_deref())
                .unwrap_or(&[]),
        };
        for edge in captured {
            match edge {
                crate::gc::Edge::Cell(cell) => {
                    if let Some(cell) = cell.upgrade() {
                        visit(Target::Cell(&cell));
                    }
                }
                crate::gc::Edge::Object(object) => {
                    if let Some(object) = object.upgrade() {
                        visit(Target::Object(&object));
                    }
                }
            }
        }
        match &self.kind {
            Kind::Array(array) => {
                for element in array.elements.iter().flatten() {
                    if let Some(target) = Target::of(element) {
                        visit(target);
                    }
                }
            }
            Kind::Collection(collection) => collection.trace(visit),
            Kind::Promise(shared) => visit(Target::Promise(shared)),
            Kind::Function {
                pending_prototype: Some(prototype),
                ..
            } => visit(Target::Object(&prototype.0)),
            Kind::Proxy(proxy) => proxy.trace(visit),
            // The call behavior holds the target and the bound receiver,
            // which the function records as captured; the leading
            // arguments are shared.
            Kind::BoundFunction {
                target, arguments, ..
            } => {
                visit(Target::Object(&target.0));
                for argument in arguments.iter() {
                    if let Some(target) = Target::of(argument) {
                        visit(target);
                    }
                }
            }
            _ => {}
        }
    }

    /// The name of the object's edge to the object or cell at `address`, for
    /// the collector's report of what keeps objects alive.
    pub(crate) fn edge_name(&self, address: usize) -> Option<alloc::string::String> {
        use alloc::string::ToString;
        let leads = |value: &Value| {
            crate::gc::Target::of(value).is_some_and(|target| target.address() == address)
        };
        let to_object = |object: &Object| Rc::as_ptr(&object.0) as *const u8 as usize == address;
        if self.prototype.as_ref().is_some_and(to_object) {
            return Some("[[Prototype]]".into());
        }
        let named = |key: &Key| match key {
            Key::Index(index) => alloc::format!("[{index}]"),
            Key::String(text) => text.to_string(),
            Key::Symbol(symbol) => alloc::format!(
                "[{}]",
                symbol
                    .description()
                    .map_or_else(|| "symbol".into(), ToString::to_string)
            ),
        };
        let holds = |slot: &Slot| match slot {
            Slot::Data { value, .. } => leads(value),
            Slot::Accessor { get, set } => [get, set].into_iter().flatten().any(to_object),
        };
        for (key, own) in self.properties.iter() {
            let held = match own {
                Stored::Data(value) => leads(value),
                Stored::Accessor(pair) => [&pair.0, &pair.1].into_iter().flatten().any(to_object),
            };
            if held {
                return Some(named(key));
            }
        }
        for (key, own) in self.private() {
            if holds(&own.slot) {
                let _ = key;
                return Some("#private".into());
            }
        }
        if let Kind::Array(array) = &self.kind
            && let Some(position) = array
                .elements
                .iter()
                .position(|element| element.as_ref().is_some_and(leads))
        {
            return Some(alloc::format!("[{position}]"));
        }
        match &self.kind {
            Kind::Proxy(proxy) => {
                if let Some(name) = proxy.holds(address) {
                    return Some(name.into());
                }
            }
            Kind::BoundFunction {
                target, arguments, ..
            } => {
                if to_object(target) {
                    return Some("[[BoundTargetFunction]]".into());
                }
                if arguments.iter().any(leads) {
                    return Some("[[BoundArguments]]".into());
                }
            }
            _ => {}
        }
        if matches!(
            self.kind,
            Kind::Function {
                captured: Some(_),
                ..
            }
        ) || self
            .rare
            .as_ref()
            .is_some_and(|rare| rare.captured.is_some())
        {
            return Some("[[Captured]]".into());
        }
        None
    }

    /// What the object is, for the collector's report: its kind, and the
    /// name of the function or of its prototype's constructor.
    pub(crate) fn describe(&self) -> alloc::string::String {
        use alloc::string::ToString;
        let name_of = |data: &ObjectData| match data
            .properties
            .get(&Key::name("name"))
            .map(|property| property.slot)
        {
            Some(Slot::Data {
                value: Value::String(name),
                ..
            }) => Some(name.to_string()),
            _ => None,
        };
        let kind = match &self.kind {
            Kind::Function { .. }
            | Kind::BuiltinConstructor { .. }
            | Kind::BoundFunction { .. } => {
                return alloc::format!("function {}", name_of(self).unwrap_or_default());
            }
            Kind::Array(array) => return alloc::format!("Array({})", array.elements.len()),
            Kind::Collection(_) => "Collection",
            Kind::Promise(_) => "Promise",
            Kind::Native(_) => "Native",
            Kind::Proxy(_) => "Proxy",
            Kind::WeakCollection(_) => "WeakCollection",
            Kind::Environment => "Environment",
            Kind::Error => "Error",
            _ => "Object",
        };
        let constructor = self.prototype.as_ref().and_then(|prototype| {
            let prototype = prototype.0.try_borrow().ok()?;
            match &prototype.properties.get(&Key::name("constructor"))?.slot {
                Slot::Data {
                    value: Value::Object(constructor),
                    ..
                } => name_of(&*constructor.0.try_borrow().ok()?),
                _ => None,
            }
        });
        let keys = self
            .properties
            .iter()
            .filter_map(|(key, _)| match key {
                Key::String(text) => Some(text.to_string()),
                _ => None,
            })
            .take(4)
            .collect::<Vec<_>>()
            .join(",");
        alloc::format!("{kind} {} {{{keys}}}", constructor.unwrap_or_default())
    }

    /// Records what a function's call behavior captured: a compiled
    /// function in its kind, others, such as bound functions, apart.
    pub(crate) fn set_captured(&mut self, edges: alloc::boxed::Box<[crate::gc::Edge]>) {
        match &mut self.kind {
            Kind::Function { captured, .. } => *captured = Some(edges),
            _ => self.rare_mut().captured = Some(edges),
        }
    }

    /// Drops what the object holds, as the cycle collector does to garbage;
    /// the values it held go into `dropped`.
    pub(crate) fn clear(&mut self, dropped: &mut Vec<Value>) {
        if let Some(prototype) = self.prototype.take() {
            dropped.push(Value::Object(prototype));
        }
        let properties = core::mem::take(&mut self.properties);
        let Rare {
            mapped_arguments,
            private,
            ..
        } = self.rare.take().map(|rare| *rare).unwrap_or_default();
        for stored in properties.into_slots() {
            match stored {
                Stored::Data(value) => dropped.push(value),
                Stored::Accessor(pair) => {
                    let (get, set) = *pair;
                    dropped.extend([get, set].into_iter().flatten().map(Value::Object));
                }
            }
        }
        for slot in private.into_iter().map(|(_, property)| property.slot) {
            match slot {
                Slot::Data { value, .. } => dropped.push(value),
                Slot::Accessor { get, set } => {
                    dropped.extend([get, set].into_iter().flatten().map(Value::Object));
                }
            }
        }
        drop(mapped_arguments);
        let kind = core::mem::replace(&mut self.kind, Kind::Ordinary);
        match kind {
            Kind::Array(array) => dropped.extend(array.elements.into_iter().flatten()),
            Kind::Function {
                pending_prototype: Some(prototype),
                ..
            } => dropped.push(Value::Object(prototype)),
            Kind::Proxy(proxy) => {
                if let Some((target, handler)) = proxy.take_parts() {
                    dropped.extend([Value::Object(target), Value::Object(handler)]);
                }
            }
            _ => {}
        }
    }
}

/// A shared handle to an object. Equality is identity.
#[derive(Clone)]
pub struct Object(pub(crate) Rc<RefCell<ObjectData>>);

impl PartialEq for Object {
    fn eq(&self, other: &Object) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl core::hash::Hash for Object {
    fn hash<H: core::hash::Hasher>(&self, state: &mut H) {
        core::ptr::hash(Rc::as_ptr(&self.0), state);
    }
}

impl fmt::Debug for Object {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Object({:p})", Rc::as_ptr(&self.0))
    }
}

/// A handle that does not keep its object alive, for an object's own code
/// referring back to the object without a reference cycle.
#[derive(Clone, Debug)]
pub struct WeakObject(Weak<RefCell<ObjectData>>);

impl WeakObject {
    /// The object, while it is alive.
    pub fn upgrade(&self) -> Option<Object> {
        self.0.upgrade().map(Object)
    }

    /// Whether the object is still alive.
    pub fn alive(&self) -> bool {
        self.0.strong_count() > 0
    }

    /// The object's identity; reused only after the object is gone.
    pub fn address(&self) -> usize {
        self.0.as_ptr() as *const u8 as usize
    }
}

/// How far past its dense storage an array index may be written before the
/// element is kept as a sparse property instead of growing the storage.
const DENSE_GAP: usize = 1 << 10;

/// Array storage: elements with default attributes (writable, enumerable and
/// configurable data) are dense; elements with other attributes, and those
/// far beyond the dense storage, are ordinary indexed properties.
#[derive(Debug, Clone)]
pub struct ArrayData {
    elements: Vec<Option<Value>>,
    length: u32,
    length_writable: bool,
}

impl ArrayData {
    /// The array's internal length, without invoking source getters.
    pub(crate) fn length(&self) -> u32 {
        self.length
    }

    /// Dense storage; `None` is a hole.
    pub fn new(elements: Vec<Option<Value>>) -> ArrayData {
        let length = u32::try_from(elements.len()).expect("array lengths fit in u32");
        ArrayData {
            elements,
            length,
            length_writable: true,
        }
    }

    fn dense(&self, index: u32) -> Option<&Value> {
        self.elements.get(index as usize).and_then(Option::as_ref)
    }

    /// Scans the dense elements in `from..end` until `test` accepts one:
    /// `Ok` with its index, or `Err` with the first index not stored
    /// densely (`end` when none is), which the caller reads in full. A
    /// dense element is a plain data property, so it reads as itself.
    pub(crate) fn scan(
        &self,
        from: u64,
        end: u64,
        mut test: impl FnMut(&Value) -> bool,
    ) -> Result<u64, u64> {
        let mut index = from;
        while index < end {
            let stored = usize::try_from(index)
                .ok()
                .and_then(|slot| self.elements.get(slot))
                .and_then(Option::as_ref);
            match stored {
                Some(value) if test(value) => return Ok(index),
                Some(_) => index += 1,
                None => return Err(index),
            }
        }
        Err(end)
    }

    fn fits(&self, index: u32) -> bool {
        let index = index as usize;
        index < self.elements.len() + DENSE_GAP || index < self.elements.len() * 2
    }
}

/// The primitive value a Boolean, Number or String wrapper holds.
#[derive(Debug, Clone)]
pub enum Wrapped {
    /// `[[BooleanData]]`.
    Boolean(bool),
    /// `[[NumberData]]`.
    Number(f64),
    /// `[[StringData]]`.
    String(JsStr),
    /// `[[BigIntData]]`.
    BigInt(alloc::rc::Rc<crate::bigint::BigInt>),
}

/// A property descriptor: each field is present or absent, as in
/// `Object.defineProperty`.
#[derive(Debug, Clone, Default)]
pub struct Descriptor {
    /// `value`.
    pub value: Option<Value>,
    /// `writable`.
    pub writable: Option<bool>,
    /// `get`: a function or `undefined`.
    pub get: Option<Option<Object>>,
    /// `set`: a function or `undefined`.
    pub set: Option<Option<Object>>,
    /// `enumerable`.
    pub enumerable: Option<bool>,
    /// `configurable`.
    pub configurable: Option<bool>,
}

impl Descriptor {
    /// Whether `get` or `set` is present.
    pub fn is_accessor(&self) -> bool {
        self.get.is_some() || self.set.is_some()
    }

    /// Whether `value` or `writable` is present.
    pub fn is_data(&self) -> bool {
        self.value.is_some() || self.writable.is_some()
    }

    /// The complete descriptor of an existing property.
    /// `CompletePropertyDescriptor`: absent fields take their defaults.
    pub fn complete(&self) -> Property {
        let slot = if self.is_accessor() {
            Slot::Accessor {
                get: self.get.clone().flatten(),
                set: self.set.clone().flatten(),
            }
        } else {
            Slot::Data {
                value: self.value.clone().unwrap_or_default(),
                writable: self.writable.unwrap_or(false),
            }
        };
        Property {
            slot,
            enumerable: self.enumerable.unwrap_or(false),
            configurable: self.configurable.unwrap_or(false),
        }
    }

    pub fn of(property: &Property) -> Descriptor {
        let (value, writable, get, set) = match &property.slot {
            Slot::Data { value, writable } => (Some(value.clone()), Some(*writable), None, None),
            Slot::Accessor { get, set } => (None, None, Some(get.clone()), Some(set.clone())),
        };
        Descriptor {
            value,
            writable,
            get,
            set,
            enumerable: Some(property.enumerable),
            configurable: Some(property.configurable),
        }
    }
}

/// `SameValue`: NaN equals itself and the two zeros differ.
pub fn same_value(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(left), Value::Number(right)) => {
            (left.is_nan() && right.is_nan()) || left.to_bits() == right.to_bits()
        }
        (Value::Undefined, Value::Undefined) | (Value::Null, Value::Null) => true,
        (Value::Boolean(left), Value::Boolean(right)) => left == right,
        (Value::String(left), Value::String(right)) => left == right,
        (Value::Symbol(left), Value::Symbol(right)) => left == right,
        (Value::BigInt(left), Value::BigInt(right)) => left == right,
        (Value::Object(left), Value::Object(right)) => left == right,
        _ => false,
    }
}

/// The code units of a String wrapper, if this is one.
fn wrapped_text(kind: &Kind) -> Option<&JsStr> {
    match kind {
        Kind::Primitive(Wrapped::String(text)) => Some(text),
        _ => None,
    }
}

/// The shape of an object's properties, for objects made alike to start
/// with: theirs then are as if the same keys were defined, with the same
/// attributes, in the same order.
#[derive(Debug, Clone)]
pub(crate) struct StartShape(Rc<Shape>);

impl Object {
    /// The shape of this object's properties, if every one is a data
    /// property, for [`Object::with_shape`].
    pub(crate) fn start_shape(&self) -> Option<StartShape> {
        let data = self.data();
        let properties = &data.properties;
        let shape = properties.shape.as_ref()?;
        let plain = shape.keys.iter().all(|entry| entry.key.is_some())
            && properties
                .slots
                .iter()
                .all(|slot| matches!(slot, Stored::Data(_)));
        plain.then(|| StartShape(shape.clone()))
    }

    /// A new object whose properties are `shape`'s keys holding `values`,
    /// one for each: as an object [`Object::start_shape`] gave the shape of
    /// with those values.
    pub(crate) fn with_shape(
        prototype: Option<Object>,
        kind: Kind,
        shape: &StartShape,
        values: Vec<Value>,
    ) -> Object {
        debug_assert_eq!(shape.0.keys.len(), values.len());
        let object = Object::new(prototype, kind);
        object.data_mut().properties = Properties {
            shape: Some(shape.0.clone()),
            slots: values.into_iter().map(Stored::Data).collect(),
        };
        object
    }

    /// A new object.
    pub fn new(prototype: Option<Object>, kind: Kind) -> Object {
        Object::with_capacity(prototype, kind, 0)
    }

    /// A new object with room for `properties` properties, as an object
    /// literal knows it needs.
    pub fn with_capacity(prototype: Option<Object>, kind: Kind, properties: usize) -> Object {
        LIVE_OBJECTS.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        let object = Rc::new(RefCell::new(ObjectData {
            prototype,
            extensible: true,
            kind,
            properties: Properties::with_capacity(properties),
            rare: None,
            registered: u32::MAX,
        }));
        crate::gc::register_object(&object);
        Object(object)
    }

    /// A new object with `properties`, whose keys are distinct and include
    /// an index, as defining them in order on an ordinary object gives it:
    /// a shape of its own, which an index key gives an object, built at
    /// once instead of key by key.
    pub(crate) fn with_own_properties(
        prototype: Option<Object>,
        kind: Kind,
        properties: Vec<(Key, Property)>,
    ) -> Object {
        debug_assert!(
            properties
                .iter()
                .any(|(key, _)| matches!(key, Key::Index(_)))
        );
        let object = Object::with_capacity(prototype, kind, properties.len());
        {
            let mut data = object.data_mut();
            let mut shape = Shape::empty(false);
            shape.keys.reserve_exact(properties.len());
            for (key, property) in properties {
                let Property {
                    slot,
                    enumerable,
                    configurable,
                } = property;
                let (stored, writable) = Stored::of(slot);
                data.properties.slots.push(stored);
                shape.push(ShapeKey {
                    fingerprint: key_fingerprint(&key),
                    key: Some(key),
                    enumerable,
                    configurable,
                    writable,
                });
            }
            data.properties.shape = Some(Rc::new(shape));
        }
        object
    }

    /// A handle that does not keep the object alive.
    pub fn downgrade(&self) -> WeakObject {
        WeakObject(Rc::downgrade(&self.0))
    }

    /// Reads the object's state.
    pub fn data(&self) -> Ref<'_, ObjectData> {
        self.0.borrow()
    }

    /// Changes the object's state.
    pub fn data_mut(&self) -> RefMut<'_, ObjectData> {
        self.0.borrow_mut()
    }

    /// The id of the realm a function was made in, or 0.
    /// The code a call runs and the id of the realm a compiled function
    /// was made in, 0 for other callables, read in one borrow.
    pub(crate) fn code_and_home(&self) -> Option<(NativeCode, u32)> {
        match &self.data().kind {
            Kind::Function { code, realm, .. } => Some((code.clone(), *realm)),
            Kind::BoundFunction { code, .. } | Kind::BuiltinConstructor { code, .. } => {
                Some((code.clone(), 0))
            }
            Kind::Proxy(proxy) => proxy.call.clone().map(|code| (code, 0)),
            _ => None,
        }
    }

    /// The compiled code, if this is a function.
    pub fn code(&self) -> Option<(NativeCode, bool)> {
        match &self.data().kind {
            Kind::Function {
                code, constructor, ..
            } => Some((code.clone(), *constructor)),
            Kind::BoundFunction {
                code, constructor, ..
            } => Some((code.clone(), *constructor)),
            Kind::BuiltinConstructor { code, .. } => Some((code.clone(), true)),
            Kind::Proxy(proxy) => proxy
                .call
                .clone()
                .map(|code| (code, proxy.construct.is_some())),
            _ => None,
        }
    }

    /// A built-in's specialized construction operation, if present.
    pub fn constructor_code(&self) -> Option<ConstructorCode> {
        match &self.data().kind {
            Kind::BuiltinConstructor { construct, .. } => Some(construct.clone()),
            Kind::Proxy(proxy) => proxy.construct.clone(),
            _ => None,
        }
    }

    /// Whether this is an array.
    pub fn is_array(&self) -> bool {
        matches!(self.data().kind, Kind::Array(_))
    }

    /// The own property for a key, as a descriptor.
    /// A typed array's view and the numeric index a key names, for keys
    /// the array owns itself.
    fn typed_element(&self, key: &Key) -> Option<(crate::typed_array_builtin::View, f64)> {
        let view = match &self.data().kind {
            Kind::TypedArray(view) => view.clone(),
            _ => return None,
        };
        crate::typed_array_builtin::numeric_key(key).map(|index| (view, index))
    }

    /// An own property lookup in one borrow, for the objects whose own
    /// properties are their stored ones; others, such as proxies, typed
    /// arrays and string wrappers, answer `Exotic` and need
    /// [`Object::own_property`].
    /// The property a string key names on this object or its prototype
    /// chain, read where `cache` remembers it when that slot still holds the
    /// key and the objects before it lack the key, else looked up and
    /// remembered. Objects with exotic properties leave it to the general
    /// lookup.
    /// A string key's property where `cache` remembers it, on this object
    /// or its prototype, read in place: what most reads find, without
    /// [`Object::cached_property`]'s walk. Its prototype's is only taken
    /// where this object's shape shows it lacks the key.
    pub(crate) fn cached_near(&self, key: &Key, cache: &crate::string::LookupCache) -> Near {
        let places = cache.get();
        let data = self.data();
        if !plain_for(&data, key) {
            return Near::Unsure;
        }
        for (holder, slot) in places {
            if holder == 0
                && let Some(near) = near_at(&data, slot, key)
            {
                return near;
            }
        }
        let Some(prototype) = &data.prototype else {
            return Near::Unsure;
        };
        let address = Rc::as_ptr(&prototype.0) as usize;
        if !places.iter().any(|(holder, _)| *holder == address) {
            return Near::Unsure;
        }
        let lacks = data
            .properties
            .shape
            .as_ref()
            .is_none_or(|shape| shape.bloom & bloom_bit(key_fingerprint(key)) == 0);
        if !lacks {
            return Near::Unsure;
        }
        let held = prototype.data();
        if !plain_for(&held, key) {
            return Near::Unsure;
        }
        for (holder, slot) in places {
            if holder == address
                && let Some(near) = near_at(&held, slot, key)
            {
                return near;
            }
        }
        Near::Unsure
    }

    pub(crate) fn cached_property(&self, key: &Key, cache: &crate::string::LookupCache) -> Cached {
        let ordinary = |data: &ObjectData| {
            !data.has_mapped_arguments()
                && !(data.prototype_pending() && is_prototype(key))
                && match &data.kind {
                    Kind::Proxy(_) | Kind::Environment => false,
                    // A typed array's numeric keys are its elements; its
                    // other properties are ordinary.
                    Kind::TypedArray(_) => crate::typed_array_builtin::numeric_key(key).is_none(),
                    // A string wrapper's own length and indices are its
                    // string's; its other properties, as every other
                    // wrapper's, are ordinary.
                    Kind::Array(_) | Kind::Primitive(Wrapped::String(_)) => {
                        !matches!(key, Key::Index(_)) && !is_length(key)
                    }
                    _ => true,
                }
        };
        let fingerprint = key_fingerprint(key);
        let at = |data: &ObjectData, slot: usize| -> Option<Property> {
            let properties = &data.properties;
            properties
                .holds_at(slot, fingerprint, key)
                .then(|| properties.property_at(slot))
        };
        let places = cache.get();
        // Along the chain: where the cache says, else looked up and
        // remembered. Most objects the key is not on refuse it by their
        // bloom; the others are searched where they are, so a key the
        // cache missed is not looked for from the start again.
        let mut current = self.clone();
        for depth in 0..CACHED_DEPTH {
            let next = {
                let data = current.data();
                // An array owns its length.
                if let Kind::Array(array) = &data.kind
                    && is_length(key)
                {
                    return Cached::Found(fixed_length(array.length, array.length_writable));
                }
                if !ordinary(&data) {
                    return Cached::Unknown;
                }
                let address = Rc::as_ptr(&current.0) as usize;
                for (holder, slot) in places {
                    if (holder == address || (holder == 0 && depth == 0))
                        && let Some(property) = at(&data, slot)
                    {
                        return Cached::Found(property);
                    }
                }
                if let Some(position) = data.properties.position(key) {
                    let holder = if depth == 0 { 0 } else { address };
                    cache.set(holder, position);
                    return Cached::Found(data.properties.property_at(position));
                }
                data.prototype.clone()
            };
            match next {
                Some(next) => current = next,
                None => return Cached::Absent,
            }
        }
        Cached::Unknown
    }

    /// Makes a function's pending `prototype`: an ordinary object whose
    /// `constructor` is the function, as making the function would have.
    fn make_prototype(&self) {
        let object_prototype = match &mut self.data_mut().kind {
            Kind::Function {
                pending_prototype, ..
            } => pending_prototype.take(),
            _ => None,
        };
        let Some(object_prototype) = object_prototype else {
            return;
        };
        let prototype = Object::new(Some(object_prototype), Kind::Ordinary);
        prototype.define(
            crate::string::static_key!("constructor"),
            Property::hidden(Value::Object(self.clone())),
        );
        self.data_mut().properties.insert(
            crate::string::static_key!("prototype"),
            Property {
                slot: Slot::Data {
                    value: Value::Object(prototype),
                    writable: true,
                },
                enumerable: false,
                configurable: false,
            },
        );
    }

    /// An array's length, without a lookup; `None` for other objects.
    pub(crate) fn array_length(&self) -> Option<u32> {
        match &self.data().kind {
            Kind::Array(array) => Some(array.length),
            _ => None,
        }
    }

    /// The element at an index of an array that stores it densely, or of a
    /// typed array, read without the general lookup: a dense element is a
    /// plain data property, and a typed array's index outside its bounds
    /// reads undefined without consulting its prototypes. `None` leaves the
    /// read to the general lookup.
    pub(crate) fn fast_element(&self, index: u32) -> Option<Value> {
        match &self.data().kind {
            Kind::Array(array) => array.dense(index).cloned(),
            Kind::TypedArray(view) => Some(view.get(f64::from(index)).unwrap_or(Value::Undefined)),
            _ => None,
        }
    }

    /// Writes an element of an array that stores it densely, or a Number
    /// to an element of a typed array of Numbers, without the general
    /// lookup: a dense element is a writable data property, a Number needs
    /// no content conversion, and a typed array's index outside its bounds
    /// writes nothing. `Err` gives the value back for the general write.
    pub(crate) fn set_fast_element(&self, index: u32, value: Value) -> Result<(), Value> {
        let mut data = self.data_mut();
        let old = match &mut data.kind {
            Kind::Array(array) => match array.elements.get_mut(index as usize) {
                Some(Some(slot)) => core::mem::replace(slot, value),
                _ => return Err(value),
            },
            Kind::TypedArray(view)
                if !view.element.is_bigint() && matches!(value, Value::Number(_)) =>
            {
                view.set(f64::from(index), &value);
                return Ok(());
            }
            _ => return Err(value),
        };
        // The old value is dropped once the object is no longer borrowed.
        drop(data);
        drop(old);
        Ok(())
    }

    pub(crate) fn lookup_own(&self, key: &Key) -> OwnLookup {
        let data = self.data();
        if data.prototype_pending() && is_prototype(key) {
            drop(data);
            self.make_prototype();
            return self.lookup_own(key);
        }
        match &data.kind {
            Kind::Proxy(_) | Kind::Environment | Kind::TypedArray(_) | Kind::Primitive(_) => {
                return OwnLookup::Exotic;
            }
            Kind::Array(array) => {
                if let Key::Index(index) = key
                    && let Some(value) = array.dense(*index)
                {
                    return OwnLookup::Found(Property::data(value.clone()));
                }
                if is_length(key) {
                    return OwnLookup::Found(fixed_length(array.length, array.length_writable));
                }
            }
            _ => {}
        }
        if data.has_mapped_arguments() {
            return OwnLookup::Exotic;
        }
        match data.properties.get(key) {
            Some(property) => OwnLookup::Found(property),
            None => OwnLookup::Missing(data.prototype.clone()),
        }
    }

    pub fn own_property(&self, key: &Key) -> Option<Property> {
        if let Some((view, index)) = self.typed_element(key) {
            return view.get(index).map(Property::data);
        }
        let data = self.data();
        if data.prototype_pending() && is_prototype(key) {
            drop(data);
            self.make_prototype();
            return self.own_property(key);
        }
        if matches!(data.kind, Kind::Environment) {
            return crate::environment_builtin::property(key);
        }
        if let Kind::Array(array) = &data.kind {
            if let Key::Index(index) = key
                && let Some(value) = array.dense(*index)
            {
                return Some(Property::data(value.clone()));
            }
            if is_length(key) {
                return Some(fixed_length(array.length, array.length_writable));
            }
        }
        if let Some(text) = wrapped_text(&data.kind) {
            match key {
                Key::Index(index) if (*index as usize) < text.len() => {
                    let unit = JsStr::from_units(&text.units()[*index as usize..=*index as usize]);
                    return Some(Property {
                        slot: Slot::Data {
                            value: Value::String(unit),
                            writable: false,
                        },
                        enumerable: true,
                        configurable: false,
                    });
                }
                key if is_length(key) => {
                    return Some(fixed_length(text.len() as u32, false));
                }
                _ => {}
            }
        }
        let mut property = data.properties.get(key)?;
        if let Key::Index(index) = key
            && let Some(binding) = data.mapped(*index)
            && let Slot::Data { value, .. } = &mut property.slot
        {
            *value = binding.get().unwrap_or_default();
        }
        Some(property)
    }

    /// Links an existing indexed arguments property to its formal parameter.
    pub(crate) fn map_argument(&self, index: u32, binding: Binding) {
        if self.own_property(&Key::Index(index)).is_some() {
            self.data_mut()
                .rare_mut()
                .mapped_arguments
                .insert(index, binding);
        }
    }

    /// Defines or replaces an own property without the redefinition checks
    /// of `defineProperty`: used for object literals, built-ins and fresh
    /// objects. Returns false for keys an exotic object owns itself (array
    /// `length`, String wrapper indexes and `length`).
    pub fn define(&self, key: Key, mut property: Property) -> bool {
        if key.is_private() {
            property.enumerable = false;
        }
        if self.typed_element(&key).is_some() {
            return self.define_own_property(&key, &Descriptor::of(&property));
        }
        let mut data = self.data_mut();
        // The pending `prototype` comes before every key added after it.
        if data.prototype_pending() {
            drop(data);
            self.make_prototype();
            data = self.data_mut();
        }
        if wrapped_text(&data.kind).is_some_and(|text| owned_by_text(text, &key)) {
            return false;
        }
        if let Kind::Array(array) = &mut data.kind {
            if is_length(&key) {
                return false;
            }
            if let Key::Index(index) = key {
                array.length = array.length.max(index + 1);
                // Default-attribute data elements are dense.
                if let Property {
                    slot:
                        Slot::Data {
                            value,
                            writable: true,
                        },
                    enumerable: true,
                    configurable: true,
                } = &property
                    && array.fits(index)
                {
                    let slot = index as usize;
                    if slot >= array.elements.len() {
                        array.elements.resize(slot + 1, None);
                    }
                    array.elements[slot] = Some(value.clone());
                    data.properties.remove(&key);
                    return true;
                }
                if let Some(slot) = array.elements.get_mut(index as usize) {
                    *slot = None;
                }
            }
        }
        data.properties.insert(key, property);
        true
    }

    /// Removes an own property; false if it is not configurable.
    pub fn delete(&self, key: &Key) -> bool {
        if let Some((view, index)) = self.typed_element(key) {
            return view.index(index).is_none();
        }
        let mut data = self.data_mut();
        if wrapped_text(&data.kind).is_some_and(|text| owned_by_text(text, key)) {
            return false;
        }
        // A function's `prototype`, made or not, is not configurable.
        if data.prototype_pending() && is_prototype(key) {
            return false;
        }
        if let Kind::Array(array) = &mut data.kind {
            if is_length(key) {
                return false;
            }
            if let Key::Index(index) = key
                && let Some(slot @ Some(_)) = array.elements.get_mut(*index as usize)
            {
                *slot = None;
                return true;
            }
        }
        if data
            .properties
            .get(key)
            .is_some_and(|property| !property.configurable)
        {
            return false;
        }
        data.properties.remove(key);
        if let Key::Index(index) = key {
            data.unmap(*index);
        }
        true
    }

    /// Replaces the value of an own writable data property, the common
    /// assignment, in one lookup, first where `cache` says; gives the value
    /// back when the object or the property needs the general `[[Set]]`.
    pub(crate) fn overwrite_data(
        &self,
        key: &Key,
        value: Value,
        cache: Option<&crate::string::LookupCache>,
    ) -> Result<(), Value> {
        let mut data = self.data_mut();
        let plain = !data.has_mapped_arguments()
            && match &data.kind {
                Kind::Proxy(_) | Kind::Environment | Kind::TypedArray(_) | Kind::Primitive(_) => {
                    false
                }
                Kind::Array(_) => !matches!(key, Key::Index(_)) && !is_length(key),
                _ => true,
            };
        if !plain {
            return Err(value);
        }
        let properties = &mut data.properties;
        let cached = cache.and_then(|cache| {
            let fingerprint = key_fingerprint(key);
            cache.get().into_iter().find_map(|(holder, slot)| {
                (holder == 0 && properties.holds_at(slot, fingerprint, key)).then_some(slot)
            })
        });
        let position = match cached {
            Some(slot) => Some(slot),
            None => {
                let position = properties.position(key);
                if let (Some(cache), Some(position)) = (cache, position) {
                    cache.set(0, position);
                }
                position
            }
        };
        let old = match position.and_then(|position| properties.writable_at(position)) {
            Some(slot) => core::mem::replace(slot, value),
            None => return Err(value),
        };
        // The old value is dropped once the object is no longer borrowed.
        drop(data);
        drop(old);
        Ok(())
    }

    /// Writes the value of an existing own writable data property, or adds
    /// a new data property. Returns false if the write is refused.
    pub(crate) fn write_own(&self, key: &Key, value: Value) -> bool {
        let mut guard = self.data_mut();
        if guard.prototype_pending() {
            drop(guard);
            self.make_prototype();
            guard = self.data_mut();
        }
        let mapped = match key {
            Key::Index(index) => guard.mapped(*index).cloned(),
            _ => None,
        };
        let ObjectData {
            extensible,
            kind,
            properties,
            ..
        } = &mut *guard;
        let extensible = *extensible || key.is_private();
        if wrapped_text(kind).is_some_and(|text| owned_by_text(text, key)) {
            return false;
        }
        if let Kind::Array(array) = kind {
            if is_length(key) {
                return array.length_writable
                    && match value {
                        Value::Number(length) => set_length(array, properties, length),
                        _ => false,
                    };
            }
            if let Key::Index(index) = key {
                if let Some(Some(slot)) = array.elements.get_mut(*index as usize) {
                    *slot = value;
                    return true;
                }
                if properties.get(key).is_none()
                    && (!extensible || (*index >= array.length && !array.length_writable))
                {
                    return false;
                }
            }
        }
        let position = properties.position(key);
        match position.map(|position| properties.writable_at(position)) {
            Some(Some(slot)) => {
                *slot = value.clone();
                if let Some(binding) = mapped {
                    drop(binding.replace(Some(value)));
                }
                true
            }
            Some(_) => false,
            // A new named property of an ordinary object, the common
            // addition, goes in at once: the lookup found it missing.
            None if extensible
                && !key.is_private()
                && !matches!(kind, Kind::Array(_) | Kind::TypedArray(_)) =>
            {
                properties.push(key.clone(), Stored::Data(value), true, true, true);
                true
            }
            None if extensible => {
                drop(guard);
                self.define(key.clone(), Property::data(value))
            }
            None => false,
        }
    }

    /// `[[DefineOwnProperty]]` with the language's validation: false when a
    /// non-configurable or non-extensible object refuses the change.
    pub fn define_own_property(&self, key: &Key, descriptor: &Descriptor) -> bool {
        let mut private_descriptor;
        let descriptor = if key.is_private() {
            private_descriptor = descriptor.clone();
            private_descriptor.enumerable = Some(false);
            &private_descriptor
        } else {
            descriptor
        };
        // Typed array elements are writable, enumerable, configurable data.
        if let Some((view, index)) = self.typed_element(key) {
            let allowed = view.index(index).is_some()
                && descriptor.configurable != Some(false)
                && descriptor.enumerable != Some(false)
                && !descriptor.is_accessor()
                && descriptor.writable != Some(false);
            if allowed && let Some(value) = &descriptor.value {
                let value = if view.element.is_bigint() {
                    match value {
                        Value::BigInt(_) => value.clone(),
                        Value::Boolean(flag) => Value::BigInt(alloc::rc::Rc::new(
                            crate::bigint::BigInt::from_i64(i64::from(*flag)),
                        )),
                        Value::String(text) => {
                            let Some(integer) = crate::bigint::BigInt::parse(text.units()) else {
                                return false;
                            };
                            Value::BigInt(alloc::rc::Rc::new(integer))
                        }
                        _ => return false,
                    }
                } else {
                    Value::Number(crate::typed_array_builtin::primitive_number(value))
                };
                view.set(index, &value);
            }
            return allowed;
        }
        {
            let mut guard = self.data_mut();
            let ObjectData {
                kind, properties, ..
            } = &mut *guard;
            if let Kind::Array(array) = kind {
                if is_length(key) {
                    return define_length(array, properties, descriptor);
                }
                if let Key::Index(index) = key
                    && *index >= array.length
                    && !array.length_writable
                {
                    return false;
                }
            }
        }
        let current = self.own_property(key);
        let extensible = self.data().extensible;
        let Some(current) = current else {
            if !extensible {
                return false;
            }
            let slot = if descriptor.is_accessor() {
                Slot::Accessor {
                    get: descriptor.get.clone().flatten(),
                    set: descriptor.set.clone().flatten(),
                }
            } else {
                Slot::Data {
                    value: descriptor.value.clone().unwrap_or_default(),
                    writable: descriptor.writable.unwrap_or(false),
                }
            };
            let property = Property {
                slot,
                enumerable: descriptor.enumerable.unwrap_or(false),
                configurable: descriptor.configurable.unwrap_or(false),
            };
            return self.define(key.clone(), property);
        };
        if !compatible(&current, descriptor) {
            return false;
        }
        let merged = merge(current, descriptor);
        if wrapped_text(&self.data().kind).is_some_and(|text| owned_by_text(text, key)) {
            // A compatible redefinition of a String wrapper's own index or
            // length changes nothing.
            return true;
        }
        let mapped = match key {
            Key::Index(index) => self.data().mapped(*index).cloned(),
            _ => None,
        };
        let disconnect = descriptor.is_accessor() || descriptor.writable == Some(false);
        let defined = self.define(key.clone(), merged);
        if defined && let Some(binding) = mapped {
            if let Some(value) = &descriptor.value {
                drop(binding.replace(Some(value.clone())));
            }
            if disconnect && let Key::Index(index) = key {
                self.data_mut().unmap(*index);
            }
        }
        defined
    }

    /// `[[SetPrototypeOf]]`: false for a non-extensible object whose
    /// prototype would change, or a change that would create a cycle.
    pub fn set_prototype(&self, prototype: Option<Object>) -> bool {
        if self.data().prototype == prototype {
            return true;
        }
        if !self.is_extensible() {
            return false;
        }
        let mut current = prototype.clone();
        while let Some(object) = current {
            if &object == self {
                return false;
            }
            current = object.data().prototype.clone();
        }
        self.data_mut().prototype = prototype;
        true
    }

    /// A private element, if present.
    pub fn private_property(&self, name: &Symbol) -> Option<Property> {
        self.data()
            .private()
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, property)| property.clone())
    }

    /// Adds or replaces a private element.
    pub fn set_private(&self, name: &Symbol, property: Property) {
        let mut data = self.data_mut();
        let private = &mut data.rare_mut().private;
        match private.iter_mut().find(|(key, _)| key == name) {
            Some(entry) => entry.1 = property,
            None => private.push((name.clone(), property)),
        }
    }

    /// Whether properties may be added.
    pub fn is_extensible(&self) -> bool {
        self.data().extensible
    }

    /// `[[PreventExtensions]]`.
    pub fn prevent_extensions(&self) {
        self.data_mut().extensible = false;
    }

    /// Own property keys in the source language's order: indexes ascending,
    /// then strings in creation order, then symbols in creation order.
    pub fn own_keys(&self) -> Vec<Key> {
        let mut data = self.data();
        if data.prototype_pending() {
            drop(data);
            self.make_prototype();
            data = self.data();
        }
        if matches!(data.kind, Kind::Environment) {
            return crate::environment_builtin::keys();
        }
        let mut indexes: Vec<u32> = Vec::new();
        let mut strings = Vec::new();
        let mut symbols = Vec::new();
        if let Kind::Array(array) = &data.kind {
            indexes.extend(
                array
                    .elements
                    .iter()
                    .enumerate()
                    .filter(|(_, value)| value.is_some())
                    .map(|(index, _)| index as u32),
            );
            strings.push(Key::name("length"));
        }
        if let Kind::TypedArray(view) = &data.kind {
            indexes.extend(0..view.length as u32);
        }
        if let Some(text) = wrapped_text(&data.kind) {
            indexes.extend(0..text.len() as u32);
            strings.push(Key::name("length"));
        }
        for key in data.properties.keys() {
            match key {
                Key::Index(index) => indexes.push(*index),
                Key::String(_) => strings.push(key.clone()),
                Key::Symbol(symbol) => {
                    if !symbol.is_private() {
                        symbols.push(key.clone());
                    }
                }
            }
        }
        indexes.sort_unstable();
        indexes
            .into_iter()
            .map(Key::Index)
            .chain(strings)
            .chain(symbols)
            .collect()
    }
}

/// `ArraySetLength`. The caller has converted a new length value.
fn define_length(
    array: &mut ArrayData,
    properties: &mut Properties,
    descriptor: &Descriptor,
) -> bool {
    if descriptor.configurable == Some(true)
        || descriptor.enumerable == Some(true)
        || descriptor.is_accessor()
        || (!array.length_writable && descriptor.writable == Some(true))
    {
        return false;
    }
    let mut done = true;
    if let Some(Value::Number(length)) = &descriptor.value
        && *length != f64::from(array.length)
    {
        done = array.length_writable && set_length(array, properties, *length);
    }
    if descriptor.writable == Some(false) {
        array.length_writable = false;
    }
    done
}

/// Whether a redefinition is allowed by the current property's attributes
/// (`ValidateAndApplyPropertyDescriptor`).
fn compatible(current: &Property, descriptor: &Descriptor) -> bool {
    if current.configurable {
        return true;
    }
    if descriptor.configurable == Some(true)
        || descriptor
            .enumerable
            .is_some_and(|enumerable| enumerable != current.enumerable)
    {
        return false;
    }
    match &current.slot {
        Slot::Accessor { get, set } => {
            !descriptor.is_data()
                && descriptor.get.as_ref().is_none_or(|new| new == get)
                && descriptor.set.as_ref().is_none_or(|new| new == set)
        }
        Slot::Data { value, writable } => {
            !descriptor.is_accessor()
                && (*writable
                    || (descriptor.writable != Some(true)
                        && descriptor
                            .value
                            .as_ref()
                            .is_none_or(|new| same_value(new, value))))
        }
    }
}

/// Applies a compatible descriptor to the current property.
fn merge(current: Property, descriptor: &Descriptor) -> Property {
    let slot = match current.slot {
        Slot::Data { .. } if descriptor.is_accessor() => Slot::Accessor {
            get: descriptor.get.clone().flatten(),
            set: descriptor.set.clone().flatten(),
        },
        Slot::Accessor { .. } if descriptor.is_data() => Slot::Data {
            value: descriptor.value.clone().unwrap_or_default(),
            writable: descriptor.writable.unwrap_or(false),
        },
        Slot::Data { value, writable } => Slot::Data {
            value: descriptor.value.clone().unwrap_or(value),
            writable: descriptor.writable.unwrap_or(writable),
        },
        Slot::Accessor { get, set } => Slot::Accessor {
            get: descriptor.get.clone().unwrap_or(get),
            set: descriptor.set.clone().unwrap_or(set),
        },
    };
    Property {
        slot,
        enumerable: descriptor.enumerable.unwrap_or(current.enumerable),
        configurable: descriptor.configurable.unwrap_or(current.configurable),
    }
}

fn fixed_length(length: u32, writable: bool) -> Property {
    Property {
        slot: Slot::Data {
            value: Value::Number(f64::from(length)),
            writable,
        },
        enumerable: false,
        configurable: false,
    }
}

/// Whether `key` is `prototype`, compared as `is_length` compares.
fn is_prototype(key: &Key) -> bool {
    matches!(key, Key::String(name)
        if <&[u16; 9]>::try_from(name.units()).is_ok_and(|units| *units == PROTOTYPE))
}

pub(crate) fn is_length(key: &Key) -> bool {
    // Compared as an array of fixed size, which compiles to a few loads
    // rather than a call to `memcmp`.
    matches!(key, Key::String(name)
        if <&[u16; 6]>::try_from(name.units()).is_ok_and(|units| *units == LENGTH))
}

/// Whether a String wrapper owns this key itself.
fn owned_by_text(text: &JsStr, key: &Key) -> bool {
    matches!(key, Key::Index(index) if (*index as usize) < text.len()) || is_length(key)
}

const LENGTH: [u16; 6] = [0x6C, 0x65, 0x6E, 0x67, 0x74, 0x68];
const PROTOTYPE: [u16; 9] = [0x70, 0x72, 0x6F, 0x74, 0x6F, 0x74, 0x79, 0x70, 0x65];

/// Sets an array's length: an integral number up to 2³² − 1. Shrinking
/// deletes elements from the end and stops at a non-configurable one, which
/// keeps the length just above it; that partial result returns false.
fn set_length(array: &mut ArrayData, properties: &mut Properties, length: f64) -> bool {
    if crate::float::fract(length) != 0.0 || !(0.0..4_294_967_296.0).contains(&length) {
        return false;
    }
    let length = length as u32;
    if length < array.length {
        let mut sparse: Vec<u32> = properties
            .keys()
            .filter_map(|key| match key {
                Key::Index(index) if *index >= length => Some(*index),
                _ => None,
            })
            .collect();
        sparse.sort_unstable_by(|a, b| b.cmp(a));
        for index in sparse {
            let key = Key::Index(index);
            if properties
                .get(&key)
                .is_some_and(|property| !property.configurable)
            {
                array.length = index + 1;
                array.elements.truncate((index + 1) as usize);
                return false;
            }
            properties.remove(&key);
        }
        array.elements.truncate(length as usize);
    }
    array.length = length;
    true
}

#[cfg(test)]
mod tests;

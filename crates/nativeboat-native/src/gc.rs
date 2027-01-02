//! Cycle collection. Objects and the variables closures capture are
//! reference counted, which frees acyclic garbage at once but never a cycle
//! (an object whose listener's closure captures the object). The collector
//! finds such cycles by trial deletion over the objects and cells this
//! thread made:
//!
//! 1. Each one counts the references the others hold to it, along the edges
//!    the collector can see (properties, prototypes, array elements, Map and
//!    Set entries, captured variables' values).
//! 2. One with more references than that is held from outside (a Rust
//!    local, a realm's field, a closure the collector cannot look into):
//!    it, and everything it reaches, is alive.
//! 3. The rest are garbage cycles: their edges are cleared, so reference
//!    counting frees them.
//!
//! An edge the collector does not see only makes its target look held from
//! outside, so it may leak but never frees what is reachable. That makes
//! collecting safe while a script runs, as long as no traced object is
//! borrowed for writing: what the running code holds, in Rust locals, is
//! held from outside. Collection runs between tasks, and before calls once
//! enough was made, so a long task frees its garbage cycles as it goes.
//!
//! Most collections look only at what was made since the last one: the
//! older objects' references then count as from outside, which keeps what
//! they hold. A full collection, of everything, runs once the survivors
//! have grown by half since the last full one.

#[allow(unused_imports)]
use crate::prelude::*;

use crate::object::ObjectData;
use crate::value::Value;
use alloc::rc::{Rc, Weak};
use alloc::vec::Vec;
use core::cell::{Cell, RefCell};

/// A captured variable's cell.
pub(crate) use crate::binding::CellData;

/// The shared storage of a Map or Set.
pub(crate) type Entries = RefCell<crate::collection_builtin::Data>;

/// The shared state of a promise.
pub(crate) type PromiseState = RefCell<crate::promise_builtin::PromiseData>;

/// What a traced edge leads to.
pub(crate) enum Target<'a> {
    Object(&'a Rc<RefCell<ObjectData>>),
    Cell(&'a Rc<CellData>),
    Entries(&'a Rc<Entries>),
    Promise(&'a Rc<PromiseState>),
}

impl Target<'_> {
    /// The value's target, if it is an object.
    pub(crate) fn of(value: &Value) -> Option<Target<'_>> {
        match value {
            Value::Object(object) => Some(Target::Object(&object.0)),
            _ => None,
        }
    }
}

/// A reference a compiled closure holds, which its function object records
/// weakly so the collector can count it: the closure holds exactly one
/// strong reference to each.
#[derive(Debug)]
pub enum Edge {
    /// A captured variable.
    Cell(Weak<CellData>),
    /// A captured object, such as `this`.
    Object(Weak<RefCell<ObjectData>>),
}

/// What a closure may capture that the collector follows.
pub trait Traced {
    /// The edge to it, if it is a cell or an object.
    fn edge(&self) -> Option<Edge>;
}

impl Traced for Rc<CellData> {
    fn edge(&self) -> Option<Edge> {
        Some(Edge::Cell(Rc::downgrade(self)))
    }
}

impl Traced for crate::object::Object {
    fn edge(&self) -> Option<Edge> {
        Some(Edge::Object(Rc::downgrade(&self.0)))
    }
}

/// A class's frame, which a method captures as its home: not followed, so
/// what it holds counts as held from outside.
impl Traced for Rc<crate::class::Frame> {
    fn edge(&self) -> Option<Edge> {
        None
    }
}

impl Traced for Value {
    fn edge(&self) -> Option<Edge> {
        match self {
            Value::Object(object) => object.edge(),
            _ => None,
        }
    }
}

/// The edge to a captured variable or value, as compiled code records it
/// before its closure takes the value.
pub fn edge<T: Traced + ?Sized>(captured: &T) -> Option<Edge> {
    captured.edge()
}

/// Records what the closure of the compiled function `function` captured.
/// The edges are counted first: collected unsized, the few most closures
/// capture would be allocated for four and then moved to fit.
pub fn captured(function: &crate::object::Object, edges: &mut [Option<Edge>]) {
    let count = edges.iter().filter(|edge| edge.is_some()).count();
    if count == 0 {
        return;
    }
    let mut taken = Vec::with_capacity(count);
    taken.extend(edges.iter_mut().filter_map(Option::take));
    function.data_mut().set_captured(taken.into_boxed_slice());
}

/// A traced node, held for the length of a collection.
enum Vertex {
    Object(Rc<RefCell<ObjectData>>),
    Cell(Rc<CellData>),
    Entries(Rc<Entries>),
    Promise(Rc<PromiseState>),
}

impl Target<'_> {
    pub(crate) fn address(&self) -> usize {
        match self {
            Target::Object(object) => Rc::as_ptr(object) as *const u8 as usize,
            Target::Cell(cell) => Rc::as_ptr(cell) as *const u8 as usize,
            Target::Entries(entries) => Rc::as_ptr(entries) as *const u8 as usize,
            Target::Promise(promise) => Rc::as_ptr(promise) as *const u8 as usize,
        }
    }
}

impl Vertex {
    fn address(&self) -> usize {
        match self {
            Vertex::Object(object) => Rc::as_ptr(object) as *const u8 as usize,
            Vertex::Cell(cell) => Rc::as_ptr(cell) as *const u8 as usize,
            Vertex::Entries(entries) => Rc::as_ptr(entries) as *const u8 as usize,
            Vertex::Promise(promise) => Rc::as_ptr(promise) as *const u8 as usize,
        }
    }

    /// Asks the processor to load the vertex's memory, which the loop
    /// will look at a few vertices later.
    fn prefetch(&self) {
        match self {
            Vertex::Object(object) => prefetch(Rc::as_ptr(object)),
            Vertex::Cell(cell) => prefetch(Rc::as_ptr(cell)),
            Vertex::Entries(entries) => prefetch(Rc::as_ptr(entries)),
            Vertex::Promise(promise) => prefetch(Rc::as_ptr(promise)),
        }
    }

    fn strong(&self) -> usize {
        match self {
            Vertex::Object(object) => Rc::strong_count(object),
            Vertex::Cell(cell) => Rc::strong_count(cell),
            Vertex::Entries(entries) => Rc::strong_count(entries),
            Vertex::Promise(promise) => Rc::strong_count(promise),
        }
    }

    /// Calls `visit` with each edge; false when the vertex is borrowed, so
    /// it cannot be looked into and counts as held from outside.
    fn trace(&self, visit: &mut dyn FnMut(Target<'_>)) -> bool {
        match self {
            Vertex::Object(object) => match object.try_borrow() {
                Ok(data) => {
                    data.trace(visit);
                    true
                }
                Err(_) => false,
            },
            Vertex::Cell(cell) => {
                cell.inspect(|value| {
                    if let Some(target) = value.and_then(Target::of) {
                        visit(target);
                    }
                });
                true
            }
            Vertex::Entries(entries) => match entries.try_borrow() {
                Ok(data) => {
                    data.trace(visit);
                    true
                }
                Err(_) => false,
            },
            Vertex::Promise(promise) => match promise.try_borrow() {
                Ok(data) => {
                    data.trace(visit);
                    true
                }
                Err(_) => false,
            },
        }
    }

    /// Drops the vertex's edges; what they held goes into `dropped`, to be
    /// freed once every garbage vertex is cleared.
    fn clear(&self, dropped: &mut Vec<Value>) {
        match self {
            Vertex::Object(object) => {
                if let Ok(mut data) = object.try_borrow_mut() {
                    data.clear(dropped);
                }
            }
            Vertex::Cell(cell) => {
                if let Some(value) = cell.replace(None) {
                    dropped.push(value);
                }
            }
            Vertex::Entries(entries) => {
                if let Ok(mut data) = entries.try_borrow_mut() {
                    data.clear_for_collection(dropped);
                }
            }
            Vertex::Promise(promise) => {
                if let Ok(mut data) = promise.try_borrow_mut() {
                    data.clear_for_collection(dropped);
                }
            }
        }
    }
}

/// A page's table of node wrappers, by node id, and the tree of those
/// nodes: a wrapper of a node in a document is kept, and the wrappers of
/// one detached tree live as long as one of them does (scripts walk the
/// tree from any of them); the table itself keeps none.
#[cfg(feature = "dom")]
struct WrapperTable {
    map: Weak<RefCell<ObjectData>>,
    dom: Weak<RefCell<nativeboat_dom::Dom>>,
}

/// The objects and cells the collecting thread made, weakly.
struct Registry {
    #[cfg(feature = "dom")]
    tables: RefCell<Vec<WrapperTable>>,
    objects: RefCell<Vec<Weak<RefCell<ObjectData>>>>,
    cells: RefCell<Vec<Weak<CellData>>>,
    /// How many were made since the last collection.
    made: Cell<usize>,
    /// How many of `objects` and `cells` survived the last collection: the
    /// rest are new.
    old: Cell<(usize, usize)>,
    /// The survivors that make the next collection a full one.
    full_at: Cell<usize>,
    /// Whether a collection runs: what it frees may lead to calls, which
    /// must not start another.
    collecting: Cell<bool>,
    /// How far into an object's allocation its data is from the cell that
    /// holds it, as a dropped object finds its own registry entry with.
    data_offset: Cell<usize>,
    /// The empty shared shape the thread's objects start from.
    #[cfg(not(test))]
    root: core::cell::UnsafeCell<Option<Rc<crate::object::Shape>>>,
}

impl Registry {
    const fn new() -> Registry {
        Registry {
            #[cfg(feature = "dom")]
            tables: RefCell::new(Vec::new()),
            objects: RefCell::new(Vec::new()),
            cells: RefCell::new(Vec::new()),
            made: Cell::new(0),
            old: Cell::new((0, 0)),
            full_at: Cell::new(FIRST_FULL),
            collecting: Cell::new(false),
            data_offset: Cell::new(0),
            #[cfg(not(test))]
            root: core::cell::UnsafeCell::new(None),
        }
    }
}

/// New objects and cells that make a collection due.
pub(crate) const THRESHOLD: usize = 100_000;

/// Survivors before the first full collection.
const FIRST_FULL: usize = 1_000_000;

#[cfg(test)]
std::thread_local! {
    static REGISTRY: Registry = const { Registry::new() };
}

#[cfg(test)]
fn with_registry<R>(work: impl FnOnce(&Registry) -> R) -> Option<R> {
    // Objects that thread-locals hold drop as the thread ends, perhaps
    // after the registry.
    REGISTRY.try_with(work).ok()
}

#[cfg(not(test))]
struct Shared(Registry, Cell<u64>);

// SAFETY: only the thread recorded as the owner, the first one to register,
// ever touches the registry; others are refused by `with_registry`.
#[cfg(not(test))]
unsafe impl Sync for Shared {}

#[cfg(not(test))]
static REGISTRY: Shared = Shared(Registry::new(), Cell::new(0));

/// The running thread's id, from its thread environment block.
#[cfg(not(test))]
fn thread_id() -> u64 {
    let id: u64;
    // SAFETY: on x64 Windows `gs` addresses the running thread's TEB, whose
    // client id's thread half is at 0x48.
    unsafe {
        core::arch::asm!("mov {}, gs:[0x48]", out(reg) id, options(nostack, readonly, preserves_flags));
    }
    id
}

/// Runs `work` with the running thread's registry: the static one of the
/// thread that owns it, the first that made an object, which runs the
/// application's windows; or one a worker's thread adopted. Objects of
/// other threads are not collected.
#[cfg(not(test))]
fn with_registry<R>(work: impl FnOnce(&Registry) -> R) -> Option<R> {
    let current = thread_id();
    let owner = REGISTRY.1.get();
    if owner == 0 {
        REGISTRY.1.set(current);
    } else if owner != current {
        return thread_registry().map(work);
    }
    Some(work(&REGISTRY.0))
}

#[cfg(not(test))]
#[link(name = "kernel32", kind = "raw-dylib")]
unsafe extern "system" {
    fn TlsAlloc() -> u32;
    fn TlsFree(index: u32) -> i32;
    fn TlsGetValue(index: u32) -> *mut core::ffi::c_void;
    fn TlsSetValue(index: u32, value: *mut core::ffi::c_void) -> i32;
}

/// The thread-local slot, plus one, where threads other than the owner keep
/// registries of their own; 0 until one adopts one.
#[cfg(not(test))]
static SLOT: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// The registry the running thread adopted, if it did.
#[cfg(not(test))]
fn thread_registry() -> Option<&'static Registry> {
    let slot = SLOT.load(core::sync::atomic::Ordering::Acquire);
    if slot == 0 {
        return None;
    }
    // SAFETY: the slot was allocated; a thread that set no value in it
    // reads null.
    let registry = unsafe { TlsGetValue(slot - 1) }.cast::<Registry>();
    // SAFETY: a registry a thread adopted lives until that thread, the only
    // one that reads it, ends it.
    unsafe { registry.as_ref() }
}

/// Gives the running thread, which does not own the main registry, one of
/// its own, so that the garbage cycles of the realm it runs are collected
/// as the main thread's are. [`end_thread`] ends it.
#[cfg(not(test))]
#[cfg_attr(not(feature = "dom"), allow(dead_code))]
pub(crate) fn adopt_thread() {
    use core::sync::atomic::Ordering;
    if on_main_thread() || thread_registry().is_some() {
        return;
    }
    let mut slot = SLOT.load(Ordering::Acquire);
    if slot == 0 {
        // SAFETY: TlsAlloc has no preconditions.
        let index = unsafe { TlsAlloc() };
        if index == u32::MAX {
            return;
        }
        slot = match SLOT.compare_exchange(0, index + 1, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => index + 1,
            Err(winner) => {
                // SAFETY: the slot was allocated above and never used.
                unsafe { TlsFree(index) };
                winner
            }
        };
    }
    let registry = alloc::boxed::Box::into_raw(alloc::boxed::Box::new(Registry::new()));
    // SAFETY: the slot is allocated; the registry is this thread's to free.
    if unsafe { TlsSetValue(slot - 1, registry.cast()) } == 0 {
        // SAFETY: nothing else has the registry.
        drop(unsafe { alloc::boxed::Box::from_raw(registry) });
    }
}

/// Ends the registry the running thread adopted, once its realm is gone:
/// what is left are garbage cycles, which a full collection frees. The
/// registry goes when nothing it records is alive, and stays otherwise.
#[cfg(not(test))]
#[cfg_attr(not(feature = "dom"), allow(dead_code))]
pub(crate) fn end_thread() {
    let Some(registry) = thread_registry() else {
        return;
    };
    let _ = collect_in(registry, true);
    let alive = registry
        .objects
        .borrow()
        .iter()
        .any(|object| object.strong_count() > 0)
        || registry
            .cells
            .borrow()
            .iter()
            .any(|cell| cell.strong_count() > 0);
    if alive {
        return;
    }
    let slot = SLOT.load(core::sync::atomic::Ordering::Acquire);
    // SAFETY: the slot is allocated, as this thread has a registry in it.
    unsafe { TlsSetValue(slot - 1, core::ptr::null_mut()) };
    let registry = core::ptr::from_ref(registry).cast_mut();
    // SAFETY: the registry was this thread's, boxed by `adopt_thread`, and
    // no reference to it is left: its slot is empty and nothing alive
    // refers to it.
    drop(unsafe { alloc::boxed::Box::from_raw(registry) });
}

/// Tests give each thread a registry of its own already.
#[cfg(test)]
#[cfg_attr(not(feature = "dom"), allow(dead_code))]
pub(crate) fn adopt_thread() {}

/// Tests' registries end with their threads.
#[cfg(test)]
#[cfg_attr(not(feature = "dom"), allow(dead_code))]
pub(crate) fn end_thread() {}

/// The empty shared shape objects of the running thread start from, made
/// with `make` the first time; `None` on a thread without a registry.
#[cfg(not(test))]
pub(crate) fn root_shape(
    make: impl FnOnce() -> Rc<crate::object::Shape>,
) -> Option<Rc<crate::object::Shape>> {
    with_registry(|registry| {
        // SAFETY: only the registry's thread uses its root, and nothing
        // borrows it across this call: making a shape makes no object.
        let root = unsafe { &mut *registry.root.get() };
        root.get_or_insert_with(make).clone()
    })
}

/// Records a new object.
pub(crate) fn register_object(object: &Rc<RefCell<ObjectData>>) {
    with_registry(|registry| {
        let mut objects = registry.objects.borrow_mut();
        place(object, objects.len());
        objects.push(Rc::downgrade(object));
        registry.made.set(registry.made.get() + 1);
        registry
            .data_offset
            .set(object.as_ptr() as usize - Rc::as_ptr(object) as usize);
    });
}

/// Records where in the registry `object` is.
fn place(object: &Rc<RefCell<ObjectData>>, position: usize) {
    // A collection runs while nothing borrows an object for writing; an
    // object that is borrowed keeps its old position, which its drop
    // finds to be another's.
    if let Ok(mut data) = object.try_borrow_mut() {
        data.registered = u32::try_from(position).unwrap_or(u32::MAX);
    }
}

/// Takes a dropped object out of the registry, at `position` if it is
/// still there: its memory is freed now instead of at the next
/// collection, which then does not look at it.
pub(crate) fn unregister_object(data: &ObjectData, position: u32) {
    let address = core::ptr::from_ref(data) as usize;
    with_registry(|registry| {
        // A collection that drops objects as it walks the registry leaves
        // their entries for the next.
        let Ok(mut objects) = registry.objects.try_borrow_mut() else {
            return;
        };
        let offset = registry.data_offset.get();
        if let Some(entry) = objects.get_mut(position as usize)
            && (entry.as_ptr() as usize).wrapping_add(offset) == address
        {
            // The object is being dropped and its memory stays until this
            // last weak handle goes, after the drop.
            *entry = Weak::new();
        }
    });
}

/// Makes `map`, a Map from node ids of `dom` to their wrappers, a table of
/// node wrappers, which keeps only the wrappers a script could still reach.
#[cfg(feature = "dom")]
pub fn register_wrapper_table(map: &crate::object::Object, dom: &Rc<RefCell<nativeboat_dom::Dom>>) {
    with_registry(|registry| {
        registry.tables.borrow_mut().push(WrapperTable {
            map: Rc::downgrade(&map.0),
            dom: Rc::downgrade(dom),
        });
    });
}

#[cfg(feature = "dom")]
type SharedDom = Rc<RefCell<nativeboat_dom::Dom>>;

/// Empties the document nodes no script can reach any more, as
/// [`nativeboat_dom::Dom::release_unreachable`] does, given the nodes with
/// wrappers in the wrapper tables; returns how many it emptied. Run it only
/// between tasks: a running script may hold ids it has not wrapped yet.
#[cfg(feature = "dom")]
pub fn release_unreachable_nodes() -> usize {
    with_registry(|registry| {
        let tables = registry.tables.borrow();
        // The wrapped nodes of each tree; `None` where a table could not be
        // read, whose tree then keeps all its nodes.
        let mut trees: Vec<(SharedDom, Option<Vec<bool>>)> = Vec::new();
        for table in tables.iter() {
            let (Some(map), Some(dom)) = (table.map.upgrade(), table.dom.upgrade()) else {
                continue;
            };
            let position = match trees.iter().position(|(known, _)| Rc::ptr_eq(known, &dom)) {
                Some(position) => position,
                None => {
                    let count = dom.try_borrow().map(|dom| dom.node_count()).ok();
                    trees.push((dom, count.map(|count| alloc::vec![false; count])));
                    trees.len() - 1
                }
            };
            let wrapped = &mut trees[position].1;
            let read = map.try_borrow().ok().and_then(|map| {
                let crate::object::Kind::Collection(collection) = &map.kind else {
                    return None;
                };
                let storage = collection.storage().try_borrow().ok()?;
                let nodes = wrapped.as_mut()?;
                for (key, _) in storage.pairs() {
                    if let Value::Number(id) = key
                        && *id >= 0.0
                        && let Some(slot) = nodes.get_mut(*id as usize)
                    {
                        *slot = true;
                    }
                }
                Some(())
            });
            if read.is_none() {
                *wrapped = None;
            }
        }
        drop(tables);
        let mut released = 0;
        for (dom, wrapped) in trees {
            if let (Some(wrapped), Ok(mut dom)) = (wrapped, dom.try_borrow_mut()) {
                released += dom.release_unreachable(|node| {
                    wrapped.get(node.0 as usize).copied().unwrap_or(true)
                });
            }
        }
        released
    })
    .unwrap_or_default()
}

/// Records a new captured variable's cell.
pub(crate) fn register_cell(cell: &Rc<CellData>) {
    with_registry(|registry| {
        let mut cells = registry.cells.borrow_mut();
        cell.registered
            .set(u32::try_from(cells.len()).unwrap_or(u32::MAX));
        cells.push(Rc::downgrade(cell));
        registry.made.set(registry.made.get() + 1);
    });
}

/// Takes a dropped binding out of the registry, at `position` if it is
/// still there, as [`unregister_object`] takes objects.
pub(crate) fn unregister_cell(cell: &CellData, position: u32) {
    let address = core::ptr::from_ref(cell) as usize;
    with_registry(|registry| {
        // Bindings are dropped while the registry's list is not in use; if
        // one were not, its entry would go at the next collection.
        if let Ok(mut cells) = registry.cells.try_borrow_mut()
            && let Some(entry) = cells.get_mut(position as usize)
            && entry.as_ptr() as usize == address
        {
            *entry = Weak::new();
        }
    });
}

/// Whether this is the thread that runs the application's windows and
/// pages: the first one that made an object. Dedicated workers run on
/// threads of their own.
#[cfg(not(test))]
#[cfg_attr(not(feature = "dom"), allow(dead_code))]
pub(crate) fn on_main_thread() -> bool {
    let owner = REGISTRY.1.get();
    owner == 0 || owner == thread_id()
}

/// Tests run each realm on the thread that made it.
#[cfg(test)]
#[cfg_attr(not(feature = "dom"), allow(dead_code))]
pub(crate) fn on_main_thread() -> bool {
    true
}

/// Whether enough objects were made since the last collection for another.
#[inline]
pub fn due() -> bool {
    with_registry(|registry| registry.made.get() >= THRESHOLD && !registry.collecting.get())
        .unwrap_or(false)
}

/// What a collection did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Collected {
    /// The objects, cells and collection storages looked at.
    pub scanned: usize,
    /// Those found to be garbage and cleared.
    pub freed: usize,
    /// Whether it looked at every object, not only the new ones.
    pub full: bool,
}

/// Collects when enough objects were made since the last collection, as
/// the host does between its steps; `NATIVEBOAT_TRACE_GC` reports each
/// collection on standard error. Every call checks, so the check is inlined
/// and the collection is not.
#[inline]
pub fn collect_when_due() {
    if due() {
        collect_due();
    }
}

#[cold]
#[inline(never)]
fn collect_due() {
    let start = crate::platform::now();
    // Objects alive, and those the registry still has entries for: the
    // memory of those gone stays until their entries go.
    let alive = crate::object::live_objects();
    let mut registered = 0;
    let collected = with_registry(|registry| {
        registered = registry.objects.borrow().len();
        // Reporting what keeps detached trees, every collection is full.
        let full =
            registered + registry.cells.borrow().len() >= registry.full_at.get() || trace_paths();
        collect_in(registry, full)
    })
    .unwrap_or_default();
    if crate::platform::environment_value(&crate::JsStr::from("NATIVEBOAT_TRACE_GC")).is_some() {
        crate::platform::write_stderr(&alloc::format!(
            "nativeboat: gc{} scanned {}, freed {} in {:.1} ms ({alive} objects alive, {registered} registered)\n",
            if collected.full { " (full)" } else { "" },
            collected.scanned,
            collected.freed,
            crate::platform::now() - start
        ));
    }
}

/// Finds and frees the garbage cycles of this thread's objects. Call it
/// only while nothing borrows an object for writing.
pub fn collect() -> Collected {
    with_registry(|registry| collect_in(registry, true)).unwrap_or_default()
}

/// Frees the garbage cycles of what was made since the last collection.
#[cfg(test)]
fn collect_new() -> Collected {
    with_registry(|registry| collect_in(registry, false)).unwrap_or_default()
}

/// Drops the entries of `list` from `first` on whose referent is gone,
/// keeping the others in order, and passes each kept one to `keep`.
/// How many entries ahead of the one it looks at a loop over scattered
/// objects asks for their memory: enough for the loads to overlap.
const PREFETCH_AHEAD: usize = 8;

/// Asks the processor to load the memory at `pointer` into its caches. A
/// collection walks lists of objects scattered over the heap, each a cache
/// miss: loads asked for ahead overlap instead of following one another.
#[inline(always)]
fn prefetch<T>(pointer: *const T) {
    // SAFETY: a prefetch only hints the cache; it never faults or reads the
    // memory into the program, whatever the address.
    unsafe {
        core::arch::x86_64::_mm_prefetch::<{ core::arch::x86_64::_MM_HINT_T0 }>(
            pointer.cast::<i8>(),
        );
    }
}

fn retain_from<T>(list: &mut Vec<Weak<T>>, first: usize, mut keep: impl FnMut(Rc<T>, usize)) {
    let mut kept = first;
    for position in first..list.len() {
        // A weak handle's count is in the allocation, next to the value.
        if let Some(ahead) = list.get(position + PREFETCH_AHEAD) {
            prefetch(ahead.as_ptr());
        }
        if let Some(strong) = list[position].upgrade() {
            keep(strong, kept);
            list.swap(kept, position);
            kept += 1;
        }
    }
    list.truncate(kept);
}

/// Where each vertex of a collection is in its list, by address: a table
/// made once per collection, at most half full, of addresses and positions
/// kept apart, so that the millions of lookups of a full collection touch
/// little memory and hash nothing but a multiplication.
struct VertexIndex {
    /// Zero for an empty slot: no vertex is at address zero.
    addresses: Vec<usize>,
    positions: Vec<u32>,
    /// `64 - log2(addresses.len())`.
    shift: u32,
    len: usize,
}

impl VertexIndex {
    /// Room for `count` vertices before growing.
    fn with_capacity(count: usize) -> VertexIndex {
        let slots = (count.max(4) * 2).next_power_of_two();
        VertexIndex {
            addresses: alloc::vec![0; slots],
            positions: alloc::vec![0; slots],
            shift: 64 - slots.trailing_zeros(),
            len: 0,
        }
    }

    /// The slot where the search for `address` starts. Vertices are at
    /// least word aligned; the multiplication spreads the rest of the
    /// address over the high bits.
    fn home(&self, address: usize) -> usize {
        ((address as u64 >> 3).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> self.shift) as usize
    }

    /// The position of the vertex at `address`.
    fn get(&self, address: usize) -> Option<usize> {
        let mask = self.addresses.len() - 1;
        let mut slot = self.home(address);
        loop {
            match self.addresses[slot] {
                0 => return None,
                found if found == address => return Some(self.positions[slot] as usize),
                _ => slot = (slot + 1) & mask,
            }
        }
    }

    /// Records the position of the vertex at `address`.
    fn insert(&mut self, address: usize, position: usize) {
        if (self.len + 1) * 2 > self.addresses.len() {
            let mut grown = VertexIndex::with_capacity(self.addresses.len());
            for (address, position) in self.addresses.iter().zip(&self.positions) {
                if *address != 0 {
                    grown.insert(*address, *position as usize);
                }
            }
            *self = grown;
        }
        let mask = self.addresses.len() - 1;
        let mut slot = self.home(address);
        loop {
            match self.addresses[slot] {
                0 => {
                    self.addresses[slot] = address;
                    self.positions[slot] = position as u32;
                    self.len += 1;
                    return;
                }
                found if found == address => {
                    self.positions[slot] = position as u32;
                    return;
                }
                _ => slot = (slot + 1) & mask,
            }
        }
    }
}

/// How many objects and cells there are when the next full collection is
/// due, after one that left `survivors` of the `scanned` and freed `freed`:
/// the more of what it looked at was garbage, the sooner. A full collection
/// that finds little is mostly wasted, as a heap's growth then is mostly
/// live data, so the next waits until the heap has grown more.
fn next_full(survivors: usize, scanned: usize, freed: usize) -> usize {
    let growth = if freed * 20 < scanned {
        3
    } else if freed * 5 < scanned {
        2
    } else {
        1
    };
    survivors + survivors * growth / 2 + THRESHOLD
}

fn collect_in(registry: &Registry, full: bool) -> Collected {
    registry.collecting.set(true);
    let collected = collect_unguarded(registry, full);
    registry.collecting.set(false);
    collected
}

fn collect_unguarded(registry: &Registry, full: bool) -> Collected {
    // The vertices, each held once more for the collection: every live
    // object and cell, or only the new ones.
    let (old_objects, old_cells) = if full { (0, 0) } else { registry.old.get() };
    let mut vertices: Vec<Vertex> = Vec::new();
    {
        let mut objects = registry.objects.borrow_mut();
        let first = old_objects.min(objects.len());
        retain_from(&mut objects, first, |object, position| {
            place(&object, position);
            vertices.push(Vertex::Object(object));
        });
        let mut cells = registry.cells.borrow_mut();
        let first = old_cells.min(cells.len());
        retain_from(&mut cells, first, |cell, position| {
            cell.registered
                .set(u32::try_from(position).unwrap_or(u32::MAX));
            vertices.push(Vertex::Cell(cell));
        });
    }
    let mut index = VertexIndex::with_capacity(vertices.len());
    for (position, vertex) in vertices.iter().enumerate() {
        index.insert(vertex.address(), position);
    }
    // Edges, by vertex the range `starts[v]..starts[v + 1]` of `targets`.
    // Map and Set storages become vertices as their collections lead to
    // them.
    let mut targets: Vec<u32> = Vec::with_capacity(vertices.len() * 2);
    let mut starts: Vec<u32> = Vec::with_capacity(vertices.len() + 1);
    let mut opaque: Vec<bool> = Vec::with_capacity(vertices.len());
    let mut discovered: Vec<(usize, Vertex)> = Vec::new();
    let mut next = 0;
    while next < vertices.len() {
        if let Some(ahead) = vertices.get(next + PREFETCH_AHEAD) {
            ahead.prefetch();
        }
        starts.push(targets.len() as u32);
        let traced = vertices[next].trace(&mut |target| {
            let address = target.address();
            match index.get(address) {
                Some(position) => targets.push(position as u32),
                None => match target {
                    Target::Entries(entries) => {
                        discovered.push((address, Vertex::Entries(Rc::clone(entries))));
                    }
                    Target::Promise(promise) => {
                        discovered.push((address, Vertex::Promise(Rc::clone(promise))));
                    }
                    _ => {}
                },
            }
        });
        for (address, vertex) in discovered.drain(..) {
            let position = match index.get(address) {
                Some(position) => position,
                None => {
                    vertices.push(vertex);
                    index.insert(address, vertices.len() - 1);
                    vertices.len() - 1
                }
            };
            targets.push(position as u32);
        }
        opaque.push(!traced);
        next += 1;
    }
    starts.push(targets.len() as u32);
    let edges = |position: usize| {
        targets[starts[position] as usize..starts[position + 1] as usize]
            .iter()
            .map(|target| *target as usize)
    };
    let mut internal = alloc::vec![0_u32; vertices.len()];
    for target in &targets {
        internal[*target as usize] += 1;
    }
    // Held from outside: more references than the traced ones, beyond the
    // one this collection holds.
    let mut live = alloc::vec![false; vertices.len()];
    // With NATIVEBOAT_TRACE_GC=paths, the vertex each was first reached
    // from, to report what keeps wrappers of detached nodes alive.
    let paths = full && trace_paths();
    let mut parent: Vec<u32> = if paths {
        alloc::vec![u32::MAX; vertices.len()]
    } else {
        Vec::new()
    };
    let mut pending: Vec<usize> = Vec::new();
    for (position, vertex) in vertices.iter().enumerate() {
        if let Some(ahead) = vertices.get(position + PREFETCH_AHEAD) {
            ahead.prefetch();
        }
        if opaque[position] || vertex.strong().saturating_sub(1) > internal[position] as usize {
            live[position] = true;
            pending.push(position);
        }
    }
    // Only a full collection sees a whole detached tree's wrappers, which
    // live and go together.
    let tables = if full {
        wrapper_tables(registry, &vertices, &index)
    } else {
        Vec::new()
    };
    for table in &tables {
        for root in &table.roots {
            if !live[*root] {
                live[*root] = true;
                pending.push(*root);
            }
        }
    }
    // The group each wrapper of a detached tree is in, by vertex.
    let mut group_of: crate::table::HashMap<usize, (usize, usize)> = crate::table::HashMap::new();
    for (table_index, table) in tables.iter().enumerate() {
        for (group_index, group) in table.groups.iter().enumerate() {
            for member in group {
                group_of.insert(*member, (table_index, group_index));
            }
        }
    }
    let mut woken: crate::table::HashMap<(usize, usize), ()> = crate::table::HashMap::new();
    let mut wake = |position: usize, live: &mut Vec<bool>, pending: &mut Vec<usize>| {
        if let Some(group) = group_of.get(&position)
            && woken.insert(*group, ()).is_none()
        {
            for member in &tables[group.0].groups[group.1] {
                if !live[*member] {
                    live[*member] = true;
                    pending.push(*member);
                }
            }
        }
    };
    for position in pending.clone() {
        wake(position, &mut live, &mut pending);
    }
    while let Some(position) = pending.pop() {
        // A wrapper table's entries do not keep the wrappers.
        if tables.iter().any(|table| table.storage == position) {
            continue;
        }
        for target in edges(position) {
            if !live[target] {
                live[target] = true;
                if paths {
                    parent[target] = position as u32;
                }
                pending.push(target);
                wake(target, &mut live, &mut pending);
            }
        }
    }
    let scanned = vertices.len();
    if paths {
        report_paths(&vertices, &tables, &live, &parent);
    }
    if trace_mode().as_deref() == Some("kinds") {
        crate::platform::write_stderr(&report_kinds(&vertices, &live));
        crate::platform::write_stderr(&report_dom(&tables, &live));
    }
    let mut dropped = Vec::new();
    // Garbage wrappers leave their tables.
    for table in &tables {
        let Vertex::Entries(storage) = &vertices[table.storage] else {
            continue;
        };
        if let Ok(mut data) = storage.try_borrow_mut() {
            for (key, member) in &table.members {
                if !live[*member] {
                    data.delete_for_collection(key, &mut dropped);
                }
            }
        }
    }
    let mut freed = 0;
    for (position, vertex) in vertices.iter().enumerate() {
        if !live[position] {
            vertex.clear(&mut dropped);
            freed += 1;
        }
    }
    drop(vertices);
    drop(dropped);
    registry.made.set(0);
    // What is left is old now.
    let mut objects = registry.objects.borrow_mut();
    let first = old_objects.min(objects.len());
    retain_from(&mut objects, first, |object, position| {
        place(&object, position)
    });
    let mut cells = registry.cells.borrow_mut();
    let first = old_cells.min(cells.len());
    retain_from(&mut cells, first, |_, _| {});
    registry.old.set((objects.len(), cells.len()));
    if full {
        registry
            .full_at
            .set(next_full(objects.len() + cells.len(), scanned, freed));
    }
    Collected {
        scanned,
        freed,
        full,
    }
}

/// Whether NATIVEBOAT_TRACE_GC asks for the paths that keep detached
/// nodes' wrappers alive.
fn trace_paths() -> bool {
    !cfg!(test) && trace_mode().as_deref() == Some("paths")
}

/// The value of NATIVEBOAT_TRACE_GC, if set.
fn trace_mode() -> Option<alloc::string::String> {
    crate::platform::environment_value(&crate::JsStr::from("NATIVEBOAT_TRACE_GC"))
        .map(|value| alloc::format!("{value}"))
}

/// The most common kinds of what a collection kept and freed, as
/// NATIVEBOAT_TRACE_GC=kinds reports on each collection: on full ones what
/// makes a program's memory, on the others what its garbage cycles are.
/// For each document tree with a wrapper table: its nodes, and those no
/// script can reach any more, given the wrappers that stay.
#[cfg(feature = "dom")]
fn report_dom(tables: &[TableView], live: &[bool]) -> alloc::string::String {
    let mut out = alloc::string::String::new();
    for table in tables {
        let Some(dom) = table.dom.upgrade() else {
            continue;
        };
        let Ok(dom) = dom.try_borrow() else {
            continue;
        };
        let mut wrapped = alloc::vec![false; dom.node_count()];
        for (key, member) in &table.members {
            if let Value::Number(id) = key
                && live[*member]
                && let Some(slot) = wrapped.get_mut(*id as usize)
            {
                *slot = true;
            }
        }
        let unreachable = dom.unreachable_nodes(|node| wrapped[node.0 as usize]);
        out.push_str(&alloc::format!(
            "nativeboat: dom {} nodes, {unreachable} unreachable\n",
            dom.node_count()
        ));
    }
    out
}

#[cfg(not(feature = "dom"))]
fn report_dom(_: &[TableView], _: &[bool]) -> alloc::string::String {
    alloc::string::String::new()
}

fn report_kinds(vertices: &[Vertex], live: &[bool]) -> alloc::string::String {
    use alloc::string::String;
    let mut tally: crate::table::HashMap<(bool, String), usize> = crate::table::HashMap::new();
    for (position, vertex) in vertices.iter().enumerate() {
        let key = (live[position], describe(vertex));
        let count = tally.get(&key).copied().unwrap_or(0);
        tally.insert(key, count + 1);
    }
    let mut counted: Vec<(&(bool, String), &usize)> = tally.iter().collect();
    counted.sort_by(|left, right| right.1.cmp(left.1).then_with(|| left.0.cmp(right.0)));
    let mut report = String::new();
    for (kept, label) in [(true, "kept"), (false, "freed")] {
        let total: usize = counted
            .iter()
            .filter(|((live, _), _)| *live == kept)
            .map(|(_, count)| **count)
            .sum();
        report.push_str(&alloc::format!("nativeboat: gc {label} {total}, most:\n"));
        for ((_, name), count) in counted
            .iter()
            .filter(|((live, _), _)| *live == kept)
            .take(25)
        {
            report.push_str(&alloc::format!("  {count} {name}\n"));
        }
    }
    report
}

/// Reports on standard error, for a few live wrappers of detached trees,
/// the chain of references that keeps them, from the vertex held from
/// outside.
fn report_paths(vertices: &[Vertex], tables: &[TableView], live: &[bool], parent: &[u32]) {
    use alloc::string::String;
    let mut report = String::new();
    let mut shown = 0;
    let mut seen_groups = 0;
    for table in tables {
        for group in &table.groups {
            let Some(&member) = group.first() else {
                continue;
            };
            if !live[member] {
                continue;
            }
            seen_groups += 1;
            // Every eighth kept tree, at most twelve.
            if seen_groups % 8 != 1 || shown >= 12 {
                continue;
            }
            shown += 1;
            // The member reached first from outside the group.
            let reached = group
                .iter()
                .copied()
                .find(|member| parent[*member] != u32::MAX)
                .unwrap_or(member);
            report.push_str(&alloc::format!(
                "nativeboat: gc path to a detached tree of {} wrappers:\n",
                group.len()
            ));
            let mut position = reached;
            for _ in 0..40 {
                let above = parent[position];
                let description = describe(&vertices[position]);
                if above == u32::MAX {
                    report.push_str(&alloc::format!("  held from outside: {description}\n"));
                    break;
                }
                let name = edge_name(&vertices[above as usize], vertices[position].address());
                report.push_str(&alloc::format!("  {description} <- .{name} of\n"));
                position = above as usize;
            }
        }
    }
    report.push_str(&alloc::format!(
        "nativeboat: gc kept {seen_groups} detached trees\n"
    ));
    crate::platform::write_stderr(&report);
}

fn describe(vertex: &Vertex) -> alloc::string::String {
    match vertex {
        Vertex::Object(object) => object
            .try_borrow()
            .map_or_else(|_| "(borrowed object)".into(), |data| data.describe()),
        Vertex::Cell(_) => "captured variable".into(),
        Vertex::Entries(_) => "Map or Set entries".into(),
        Vertex::Promise(_) => "promise state".into(),
    }
}

fn edge_name(vertex: &Vertex, address: usize) -> alloc::string::String {
    match vertex {
        Vertex::Object(object) => object
            .try_borrow()
            .ok()
            .and_then(|data| data.edge_name(address))
            .unwrap_or_else(|| "?".into()),
        Vertex::Cell(_) => "value".into(),
        Vertex::Entries(_) => "entry".into(),
        Vertex::Promise(_) => "reaction".into(),
    }
}

/// What the collector knows of a wrapper table: the vertex of its
/// storage, the wrappers that are roots (of nodes in documents, or of
/// nodes it cannot place), the wrappers of each detached tree, and each
/// wrapper's key and vertex.
#[cfg_attr(not(feature = "dom"), allow(dead_code))]
struct TableView {
    storage: usize,
    roots: Vec<usize>,
    groups: Vec<Vec<usize>>,
    members: Vec<(Value, usize)>,
    #[cfg(feature = "dom")]
    dom: Weak<RefCell<nativeboat_dom::Dom>>,
}

#[cfg(feature = "dom")]
fn wrapper_tables(registry: &Registry, vertices: &[Vertex], index: &VertexIndex) -> Vec<TableView> {
    let mut views = Vec::new();
    let mut tables = registry.tables.borrow_mut();
    tables.retain(|table| table.map.strong_count() > 0 && table.dom.strong_count() > 0);
    for table in tables.iter() {
        let (Some(map), Some(dom)) = (table.map.upgrade(), table.dom.upgrade()) else {
            continue;
        };
        let Ok(map) = map.try_borrow() else {
            continue;
        };
        let crate::object::Kind::Collection(collection) = &map.kind else {
            continue;
        };
        let storage = collection.storage();
        let Some(storage_index) = index.get(Rc::as_ptr(storage) as *const u8 as usize) else {
            continue;
        };
        let (Ok(data), Ok(dom)) = (storage.try_borrow(), dom.try_borrow()) else {
            continue;
        };
        let mut view = TableView {
            storage: storage_index,
            roots: Vec::new(),
            groups: Vec::new(),
            members: Vec::new(),
            dom: table.dom.clone(),
        };
        let mut group_by_root: crate::table::HashMap<u32, usize> = crate::table::HashMap::new();
        for (key, wrapper) in data.pairs() {
            let Value::Object(object) = wrapper else {
                continue;
            };
            let Some(member) = index.get(Rc::as_ptr(&object.0) as *const u8 as usize) else {
                continue;
            };
            view.members.push((key.clone(), member));
            let node = match key {
                Value::Number(id) if *id >= 0.0 && *id <= f64::from(u32::MAX) => {
                    nativeboat_dom::NodeId(*id as u32)
                }
                _ => {
                    view.roots.push(member);
                    continue;
                }
            };
            if !dom.exists(node) || dom.is_connected(node) {
                view.roots.push(member);
                continue;
            }
            let root = dom.root_node(node, true).0;
            let group = match group_by_root.get(&root) {
                Some(group) => *group,
                None => {
                    view.groups.push(Vec::new());
                    group_by_root.insert(root, view.groups.len() - 1);
                    view.groups.len() - 1
                }
            };
            view.groups[group].push(member);
        }
        let _ = vertices;
        views.push(view);
    }
    views
}

#[cfg(not(feature = "dom"))]
fn wrapper_tables(_: &Registry, _: &[Vertex], _: &VertexIndex) -> Vec<TableView> {
    Vec::new()
}

#[cfg(test)]
mod tests;

//! Immutable UTF-16 strings. Code units are stored as they are, so unpaired
//! surrogates survive every operation, and lengths and indexes are UTF-16
//! offsets as the source language observes them.
//!
//! A string is one pointer, to a shared buffer or to a view of one:
//! substrings share their parent's code units instead of copying them, as
//! engines' sliced strings do, so scanning text by repeatedly taking its
//! rest costs no copies. String literals compiled into a program live in
//! static memory ([`StaticStr`]), so using one allocates nothing.

#[allow(unused_imports)]
use crate::prelude::*;

use alloc::alloc::{Layout, alloc, dealloc, handle_alloc_error};
use core::cell::Cell;
use core::fmt;
use core::hash::{Hash, Hasher};
use core::ptr::NonNull;
use core::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};

/// The start of a string's storage: its reference count, the hash of its
/// units once a table has hashed them, and its length. A buffer's units
/// follow the header; it also counts the units written after its own,
/// which concatenations append in place while there is room, for views
/// that show the longer text. A view's header starts a [`View`] instead.
#[repr(C)]
struct Header {
    count: Cell<usize>,
    /// The [`fingerprint`] of the string's units once a table has hashed
    /// them; zero before. Property lookups hash the same keys over and over.
    hash: AtomicU64,
    /// The string's length in code units.
    len: u32,
    /// A buffer's units written, at least `len`; [`VIEW`] for a view.
    used: Cell<u32>,
    /// A buffer's room in units.
    capacity: u32,
}

/// The `used` of a view's header.
const VIEW: u32 = u32::MAX;

/// Where a buffer's units start: right after its header, whose alignment
/// suits them.
const UNITS: usize = core::mem::size_of::<Header>();

/// Part of a buffer's units: a long substring, or a concatenation appended
/// in place, whose text the buffer's own string is only the start of.
#[repr(C)]
struct View {
    header: Header,
    /// The buffer, which the view holds a reference to; never a view.
    buffer: NonNull<Header>,
    start: u32,
}

/// A seeded hash of code units, never zero. Equal units hash alike, so a
/// whole buffer's hash, cached, stands for every view of the same units.
fn fingerprint(units: &[u16]) -> u64 {
    let mut hash = crate::table::process_seed();
    for unit in units {
        hash = (hash ^ u64::from(*unit)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash ^= hash >> 29;
    hash = hash.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    (hash ^ (hash >> 32)) | 1
}

/// The header of a string in static memory, a buffer's. Its count is zero,
/// which no shared buffer's count is while a handle exists, so handles to
/// it neither count references nor free it.
#[repr(transparent)]
pub struct StaticHeader(Header);

/// Where reads of a property last found it, the latest two places: a slot
/// of the object read, or of the object on its prototype chain whose
/// address `holder` keeps. Lookups check the slot still holds the key, so a
/// stale entry only misses. Compiled reads of a name each have one, as
/// objects read at one place in a program are mostly alike, or of two
/// kinds, as subclasses with a method each; a static name has one for the
/// reads of runtime code.
#[derive(Debug)]
#[repr(C)]
pub struct LookupCache {
    holder: [AtomicUsize; 2],
    slot: [AtomicU32; 2],
}

impl LookupCache {
    /// An empty cache: all zeros, so a program's caches take no space in
    /// its file.
    #[allow(clippy::new_without_default)]
    pub const fn new() -> LookupCache {
        LookupCache {
            holder: [AtomicUsize::new(0), AtomicUsize::new(0)],
            slot: [AtomicU32::new(0), AtomicU32::new(0)],
        }
    }

    /// The places, latest first: the holder's address, zero for the object
    /// read itself, and the slot.
    pub(crate) fn get(&self) -> [(usize, usize); 2] {
        let entry = |index: usize| {
            (
                self.holder[index].load(Ordering::Relaxed),
                self.slot[index].load(Ordering::Relaxed) as usize,
            )
        };
        [entry(0), entry(1)]
    }

    /// Remembers a place, keeping the latest other one.
    pub(crate) fn set(&self, holder: usize, slot: usize) {
        let latest = self.get()[0];
        if latest == (holder, slot) {
            return;
        }
        self.holder[1].store(latest.0, Ordering::Relaxed);
        self.slot[1].store(latest.1 as u32, Ordering::Relaxed);
        self.holder[0].store(holder, Ordering::Relaxed);
        self.slot[0].store(slot as u32, Ordering::Relaxed);
    }
}

/// A string literal compiled into the program: a header and its units laid
/// out as a shared buffer is. Programs have hundreds of thousands, so it
/// holds nothing else: the reads of the property it names keep their
/// caches at each place in the program.
#[repr(C)]
pub struct StaticStr<const N: usize> {
    /// The header that handles to the string point to.
    pub header: StaticHeader,
    units: [u16; N],
}

// SAFETY: nothing writes a static string but its atomic hash: handles skip
// counting when the count is zero.
unsafe impl<const N: usize> Sync for StaticStr<N> {}

impl<const N: usize> StaticStr<N> {
    /// The UTF-16 encoding of `text`, which has `N` code units.
    pub const fn new(text: &str) -> StaticStr<N> {
        let bytes = text.as_bytes();
        let mut units = [0; N];
        let (mut read, mut written) = (0, 0);
        while read < bytes.len() {
            let lead = bytes[read] as u32;
            let (scalar, width) = if lead < 0x80 {
                (lead, 1)
            } else if lead < 0xe0 {
                (((lead & 0x1f) << 6) | continuation(bytes, read + 1), 2)
            } else if lead < 0xf0 {
                (
                    ((lead & 0x0f) << 12)
                        | (continuation(bytes, read + 1) << 6)
                        | continuation(bytes, read + 2),
                    3,
                )
            } else {
                (
                    ((lead & 0x07) << 18)
                        | (continuation(bytes, read + 1) << 12)
                        | (continuation(bytes, read + 2) << 6)
                        | continuation(bytes, read + 3),
                    4,
                )
            };
            if scalar >= 0x1_0000 {
                let offset = scalar - 0x1_0000;
                units[written] = (0xd800 | (offset >> 10)) as u16;
                units[written + 1] = (0xdc00 | (offset & 0x3ff)) as u16;
                written += 2;
            } else {
                units[written] = scalar as u16;
                written += 1;
            }
            read += width;
        }
        assert!(written == N, "the length is the text's UTF-16 length");
        StaticStr::from_units(units)
    }

    /// A string of the given code units, which may be unpaired surrogates.
    pub const fn from_units(units: [u16; N]) -> StaticStr<N> {
        StaticStr {
            header: StaticHeader(Header {
                count: Cell::new(0),
                hash: AtomicU64::new(0),
                len: N as u32,
                used: Cell::new(N as u32),
                capacity: N as u32,
            }),
            units,
        }
    }
}

impl fmt::Debug for StaticHeader {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("StaticHeader")
            .field(&self.0.len)
            .finish()
    }
}

impl<const N: usize> fmt::Debug for StaticStr<N> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&String::from_utf16_lossy(&self.units), formatter)
    }
}

/// The strings of one code unit below 256.
static UNITS_BELOW_256: [StaticStr<1>; 256] = {
    let mut units = [const { StaticStr::from_units([0]) }; 256];
    let mut unit = 0;
    while unit < 256 {
        units[unit] = StaticStr::from_units([unit as u16]);
        unit += 1;
    }
    units
};

/// The payload bits of the UTF-8 continuation byte at `at`.
const fn continuation(bytes: &[u8], at: usize) -> u32 {
    (bytes[at] as u32) & 0x3f
}

impl StaticHeader {
    /// A handle to the string.
    #[inline]
    pub fn str(&'static self) -> JsStr {
        JsStr(Some(NonNull::from(&self.0)))
    }

    /// The string as a value.
    #[inline]
    pub fn value(&'static self) -> crate::Value {
        crate::Value::String(self.str())
    }

    /// The string as a property key; it must not be an array index, whose
    /// key is [`Key::Index`](crate::Key::Index).
    #[inline]
    pub fn key(&'static self) -> crate::Key {
        crate::Key::String(self.str())
    }
}

/// The property key of an ASCII name in static memory, made without
/// allocating, for keys runtime code uses on every call.
macro_rules! static_key {
    ($text:literal) => {{
        static TEXT: $crate::string::StaticStr<{ $text.len() }> =
            $crate::string::StaticStr::new($text);
        TEXT.header.key()
    }};
}
pub(crate) use static_key;

/// Substrings shorter than this are copied: sharing would keep a large
/// buffer alive for a few units.
const SHARED_SLICE: usize = 16;

/// A shared, immutable sequence of UTF-16 code units: a pointer to the
/// header of a buffer or of a view, none for the empty string.
#[derive(Default)]
pub struct JsStr(Option<NonNull<Header>>);

/// The longest addition after which a concatenation leaves room to append.
const APPENDED_UNITS: usize = 64;

/// The least room a concatenation leaves for appending.
const MIN_ROOM: usize = 16;

/// The layout of a buffer of `len` units and the offset of its units.
fn layout(len: usize) -> (Layout, usize) {
    let (layout, offset) = Layout::new::<Header>()
        .extend(Layout::array::<u16>(len).expect("string length fits in memory"))
        .expect("string length fits in memory");
    (layout.pad_to_align(), offset)
}

/// The length of a string of `len` units, as its header keeps it.
fn length(len: usize) -> u32 {
    u32::try_from(len)
        .ok()
        .filter(|&len| len < VIEW)
        .expect("strings hold fewer than 2³² − 1 code units")
}

/// The first of a buffer's units.
fn units_of(buffer: NonNull<Header>) -> *mut u16 {
    // SAFETY: a buffer's units follow its header in one allocation.
    unsafe { buffer.as_ptr().cast::<u8>().add(UNITS).cast::<u16>() }
}

/// Counts another reference to a header; static ones are not counted.
#[inline]
fn retain(header: NonNull<Header>) {
    // SAFETY: the caller holds a reference that keeps the header alive.
    let count = unsafe { &header.as_ref().count };
    if count.get() != 0 {
        count.set(count.get() + 1);
    }
}

/// Drops a reference to a header: the last frees it, and a view's also
/// drops the view's reference to its buffer.
///
/// # Safety
/// The reference must be one the caller holds and no longer uses.
#[inline]
unsafe fn release(header: NonNull<Header>) {
    // SAFETY: the reference keeps the header alive until it is counted off.
    let count = unsafe { &header.as_ref().count };
    match count.get() {
        0 => {}
        1 => {
            // SAFETY: this was the last reference.
            unsafe { free(header) }
        }
        count_now => count.set(count_now - 1),
    }
}

/// Frees a header no handle refers to any more.
///
/// # Safety
/// No reference to the header may remain.
#[inline(never)]
unsafe fn free(header: NonNull<Header>) {
    // SAFETY: a view's header starts its `View`; a buffer's allocation has
    // the layout of its capacity. A view's buffer is never a view, so this
    // recurses once at most.
    unsafe {
        if header.as_ref().used.get() == VIEW {
            let buffer = header.cast::<View>().as_ref().buffer;
            dealloc(header.as_ptr().cast(), Layout::new::<View>());
            release(buffer);
        } else {
            let (layout, _) = layout(header.as_ref().capacity as usize);
            dealloc(header.as_ptr().cast(), layout);
        }
    }
}

impl JsStr {
    /// A string of `len` units written by `fill`, which gets them all.
    fn build(len: usize, fill: impl FnOnce(&mut [u16])) -> JsStr {
        JsStr::build_with_room(len, len, fill)
    }

    /// [`JsStr::build`] in a buffer with room for `capacity` units.
    fn build_with_room(len: usize, capacity: usize, fill: impl FnOnce(&mut [u16])) -> JsStr {
        if len == 0 {
            return JsStr::default();
        }
        let length = length(len);
        let capacity = capacity.clamp(len, VIEW as usize - 1);
        let (layout, offset) = layout(capacity);
        // SAFETY: the layout has a non-zero size: it holds the header.
        let memory = unsafe { alloc(layout) };
        let Some(header) = NonNull::new(memory.cast::<Header>()) else {
            handle_alloc_error(layout)
        };
        // SAFETY: the allocation holds a header followed by `capacity`
        // units, of which `fill` initializes the first `len` before anything
        // reads them.
        unsafe {
            header.as_ptr().write(Header {
                count: Cell::new(1),
                hash: AtomicU64::new(0),
                len: length,
                used: Cell::new(length),
                capacity: capacity as u32,
            });
            let units = memory.add(offset).cast::<u16>();
            units.write_bytes(0, len);
            fill(core::slice::from_raw_parts_mut(units, len));
        }
        JsStr(Some(header))
    }

    /// A view of `len` of a buffer's units from `start`, taking over a
    /// reference to the buffer the caller counted.
    fn view(buffer: NonNull<Header>, start: usize, len: usize) -> JsStr {
        let layout = Layout::new::<View>();
        // SAFETY: a view has a non-zero size.
        let memory = unsafe { alloc(layout) }.cast::<View>();
        let Some(view) = NonNull::new(memory) else {
            handle_alloc_error(layout)
        };
        // SAFETY: the allocation has a view's layout.
        unsafe {
            view.as_ptr().write(View {
                header: Header {
                    count: Cell::new(1),
                    hash: AtomicU64::new(0),
                    len: length(len),
                    used: Cell::new(VIEW),
                    capacity: 0,
                },
                buffer,
                start: start as u32,
            });
        }
        JsStr(Some(view.cast()))
    }

    /// The buffer that holds the units and where they start in it.
    #[inline]
    fn place(&self) -> Option<(NonNull<Header>, usize)> {
        let header = self.0?;
        // SAFETY: a handle keeps its header alive, and a view's header
        // starts its `View`.
        unsafe {
            if header.as_ref().used.get() == VIEW {
                let view = header.cast::<View>().as_ref();
                Some((view.buffer, view.start as usize))
            } else {
                Some((header, 0))
            }
        }
    }

    /// The buffer holding the units, for tests of what is shared.
    #[cfg(test)]
    fn storage(&self) -> Option<NonNull<Header>> {
        self.place().map(|(buffer, _)| buffer)
    }

    /// A string of the given code units.
    pub fn from_units(units: &[u16]) -> JsStr {
        // Strings of one unit below 256, which reads of strings' units and
        // short slices make in loops, are shared rather than allocated.
        if let [unit] = units
            && let Some(shared) = UNITS_BELOW_256.get(usize::from(*unit))
        {
            return shared.header.str();
        }
        JsStr::build(units.len(), |slots| slots.copy_from_slice(units))
    }

    /// The code units.
    #[inline]
    pub fn units(&self) -> &[u16] {
        let Some((buffer, start)) = self.place() else {
            return &[];
        };
        // SAFETY: the buffer is live while this handle is, and holds the
        // `start..start + len` units the handle was made with, which are
        // never written again.
        unsafe { core::slice::from_raw_parts(units_of(buffer).add(start), self.len()) }
    }

    /// The length in code units.
    #[inline]
    pub fn len(&self) -> usize {
        let Some(header) = self.0 else {
            return 0;
        };
        // SAFETY: a handle keeps its header alive.
        unsafe { header.as_ref().len as usize }
    }

    /// Whether the string has no code units.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The units `start..end`: shared with this string unless they are few.
    pub fn slice(&self, start: usize, end: usize) -> JsStr {
        let units = &self.units()[start..end];
        if units.len() == self.len() {
            return self.clone();
        }
        if units.len() < SHARED_SLICE {
            return JsStr::from_units(units);
        }
        let (buffer, offset) = self.place().expect("a string with units has storage");
        retain(buffer);
        JsStr::view(buffer, offset + start, units.len())
    }

    /// This string followed by another.
    pub fn concat(&self, other: &JsStr) -> JsStr {
        if other.is_empty() {
            return self.clone();
        }
        if self.is_empty() {
            return other.clone();
        }
        let (left, right) = (self.units(), other.units());
        let len = left.len() + right.len();
        let (buffer, start) = self.place().expect("a string with units has storage");
        // SAFETY: a handle keeps its buffer alive.
        let header = unsafe { buffer.as_ref() };
        let used = header.used.get() as usize;
        // A string that ends where its buffer's units do, with room after
        // them, grows in place, as `text += more` in a loop does: the
        // result views the longer units.
        if header.count.get() != 0
            && start + left.len() == used
            && used + right.len() <= header.capacity as usize
        {
            // SAFETY: the units from `used` to the capacity are allocated
            // and no handle views them.
            unsafe {
                core::ptr::copy_nonoverlapping(
                    right.as_ptr(),
                    units_of(buffer).add(used),
                    right.len(),
                );
            }
            header.used.set((used + right.len()) as u32);
            retain(buffer);
            return JsStr::view(buffer, start, len);
        }
        // Short additions, as appended pieces are, leave room for more.
        let room = if right.len() <= APPENDED_UNITS {
            len + len.max(MIN_ROOM)
        } else {
            len
        };
        JsStr::build_with_room(len, room, |slots| {
            slots[..left.len()].copy_from_slice(left);
            slots[left.len()..].copy_from_slice(right);
        })
    }

    /// The text, with each unpaired surrogate replaced by U+FFFD.
    pub fn to_rust_lossy(&self) -> String {
        String::from_utf16_lossy(self.units())
    }

    /// Whether both handles are the same string, which implies equal
    /// contents.
    #[inline]
    pub fn ptr_eq(&self, other: &JsStr) -> bool {
        self.0 == other.0
    }
}

impl Clone for JsStr {
    #[inline]
    fn clone(&self) -> JsStr {
        if let Some(header) = self.0 {
            retain(header);
        }
        JsStr(self.0)
    }
}

impl Drop for JsStr {
    #[inline]
    fn drop(&mut self) {
        if let Some(header) = self.0 {
            // SAFETY: the handle's reference is dropped with it.
            unsafe { release(header) }
        }
    }
}

impl PartialEq for JsStr {
    fn eq(&self, other: &JsStr) -> bool {
        self.ptr_eq(other) || self.units() == other.units()
    }
}

impl Eq for JsStr {}

impl JsStr {
    /// The units' [`fingerprint`], cached in the string's header.
    pub(crate) fn fingerprint(&self) -> u64 {
        let Some(header) = self.0 else {
            return fingerprint(&[]);
        };
        // SAFETY: a handle keeps its header alive.
        let header = unsafe { header.as_ref() };
        match header.hash.load(Ordering::Relaxed) {
            0 => {
                let hash = fingerprint(self.units());
                header.hash.store(hash, Ordering::Relaxed);
                hash
            }
            hash => hash,
        }
    }
}

impl Hash for JsStr {
    fn hash<H: Hasher>(&self, state: &mut H) {
        state.write_u64(self.fingerprint());
    }
}

impl PartialOrd for JsStr {
    fn partial_cmp(&self, other: &JsStr) -> Option<core::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for JsStr {
    fn cmp(&self, other: &JsStr) -> core::cmp::Ordering {
        self.units().cmp(other.units())
    }
}

impl From<&str> for JsStr {
    /// Property keys come from Rust text on every access by name, so the
    /// units are written straight into one allocation of the exact length.
    fn from(text: &str) -> JsStr {
        if text.is_ascii() {
            JsStr::build(text.len(), |slots| {
                for (slot, byte) in slots.iter_mut().zip(text.bytes()) {
                    *slot = u16::from(byte);
                }
            })
        } else {
            JsStr::build(text.encode_utf16().count(), |slots| {
                for (slot, unit) in slots.iter_mut().zip(text.encode_utf16()) {
                    *slot = unit;
                }
            })
        }
    }
}

impl fmt::Debug for JsStr {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.to_rust_lossy(), formatter)
    }
}

impl fmt::Display for JsStr {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.to_rust_lossy())
    }
}

/// Whether a code unit is white space or a line terminator in the source
/// language's numeric string grammar and `trim`.
pub fn is_space(unit: u16) -> bool {
    matches!(
        unit,
        0x09..=0x0D
            | 0x20
            | 0xA0
            | 0x1680
            | 0x2000..=0x200A
            | 0x2028
            | 0x2029
            | 0x202F
            | 0x205F
            | 0x3000
            | 0xFEFF
    )
}

#[cfg(test)]
mod tests;

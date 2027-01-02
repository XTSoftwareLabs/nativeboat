//! Screen recordings for pages' `MediaRecorder`: an area of the screen
//! captured 30 times a second, with the cursor, as Chromium captures a
//! display, and encoded by Media Foundation's H.264 encoder into an MP4
//! file whose bytes the recording hands over when it ends.

use crate::com::{Com, Guid, Hresult};
use alloc::vec::Vec;
use core::ffi::c_void;
use core::ptr::null_mut;
use core::sync::atomic::{AtomicU8, Ordering};

const FREE: u8 = 0;
const RECORDING: u8 = 1;
const STOPPING: u8 = 2;

/// Each recording's state, by handle: free, recording, or asked to stop.
static SLOTS: [AtomicU8; 8] = [const { AtomicU8::new(FREE) }; 8];

/// A handle for a new recording; `None` when as many are recording as can.
pub fn claim() -> Option<usize> {
    claim_in(&SLOTS)
}

fn claim_in(slots: &[AtomicU8]) -> Option<usize> {
    slots.iter().position(|slot| {
        slot.compare_exchange(FREE, RECORDING, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    })
}

/// Asks a recording to end.
pub fn stop(handle: usize) {
    if let Some(slot) = SLOTS.get(handle) {
        let _ = slot.compare_exchange(RECORDING, STOPPING, Ordering::AcqRel, Ordering::Acquire);
    }
}

/// Frees an ended recording's handle.
pub fn release(handle: usize) {
    if let Some(slot) = SLOTS.get(handle) {
        slot.store(FREE, Ordering::Release);
    }
}

fn stopping(handle: usize) -> bool {
    SLOTS
        .get(handle)
        .is_none_or(|slot| slot.load(Ordering::Acquire) != RECORDING)
}

const fn guid(data1: u32, data2: u16, data3: u16, data4: [u8; 8]) -> Guid {
    Guid {
        data1,
        data2,
        data3,
        data4,
    }
}

/// Media types' base GUID, after the first field.
const fn media_subtype(data1: u32) -> Guid {
    guid(
        data1,
        0x0000,
        0x0010,
        [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71],
    )
}

const MF_VERSION: u32 = 0x0002_0070;
const COINIT_MULTITHREADED: u32 = 0;
const MEDIA_TYPE_VIDEO: Guid = media_subtype(0x7364_6976);
const VIDEO_FORMAT_H264: Guid = media_subtype(0x3436_3248);
/// `D3DFMT_X8R8G8B8`: blue, green, red and an unused byte per pixel.
const VIDEO_FORMAT_RGB32: Guid = media_subtype(22);
const MF_MT_MAJOR_TYPE: Guid = guid(
    0x48eb_a18e,
    0xf8c9,
    0x4687,
    [0xbf, 0x11, 0x0a, 0x74, 0xc9, 0xf9, 0x6a, 0x8f],
);
const MF_MT_SUBTYPE: Guid = guid(
    0xf7e3_4c9a,
    0x42e8,
    0x4714,
    [0xb7, 0x4b, 0xcb, 0x29, 0xd7, 0x2c, 0x35, 0xe5],
);
const MF_MT_FRAME_SIZE: Guid = guid(
    0x1652_c33d,
    0xd6b2,
    0x4012,
    [0xb8, 0x34, 0x72, 0x03, 0x08, 0x49, 0xa3, 0x7d],
);
const MF_MT_DEFAULT_STRIDE: Guid = guid(
    0x644b_4e48,
    0x1e02,
    0x4516,
    [0xb0, 0xeb, 0xc0, 0x1c, 0xa9, 0xd4, 0x9a, 0xc6],
);
const MF_MT_AVG_BITRATE: Guid = guid(
    0x2033_2624,
    0xfb0d,
    0x4d9e,
    [0xbd, 0x0d, 0xcb, 0xf6, 0x78, 0x6c, 0x10, 0x2e],
);
const MF_MT_INTERLACE_MODE: Guid = guid(
    0xe272_4bb8,
    0xe676,
    0x4806,
    [0xb4, 0xb2, 0xa8, 0xd6, 0xef, 0xb4, 0x4c, 0xcd],
);
const MF_MT_FRAME_RATE: Guid = guid(
    0xc459_a2e8,
    0x3d2c,
    0x4e44,
    [0xb1, 0x32, 0xfe, 0xe5, 0x15, 0x6c, 0x7b, 0xb0],
);
const MF_MT_PIXEL_ASPECT_RATIO: Guid = guid(
    0xc637_6a1e,
    0x8d0a,
    0x4027,
    [0xbe, 0x45, 0x6d, 0x9a, 0x0a, 0xd3, 0x9b, 0xb6],
);
const MF_MT_MPEG2_PROFILE: Guid = guid(
    0xad76_a80b,
    0x2d5c,
    0x4e0b,
    [0xb3, 0x75, 0x64, 0xe5, 0x20, 0x13, 0x70, 0x36],
);
const MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS: Guid = guid(
    0xa634_a91c,
    0x822b,
    0x41b9,
    [0xa4, 0x94, 0x4d, 0xe4, 0x64, 0x36, 0x12, 0xb0],
);
const MFT_CATEGORY_VIDEO_ENCODER: Guid = guid(
    0xf79e_ac7d,
    0xe545,
    0x4387,
    [0xbd, 0xee, 0xd6, 0x47, 0xd7, 0xbd, 0xe4, 0x2a],
);
/// Synchronous, asynchronous, hardware and local encoders, best first.
const MFT_ENUM_FLAGS: u32 = 0x1 | 0x2 | 0x4 | 0x10 | 0x40;
const PROGRESSIVE: u32 = 2;
/// `eAVEncH264VProfile_Base`, the profile of `avc1.42…`.
const BASELINE_PROFILE: u32 = 66;
const FRAMES_PER_SECOND: u64 = 30;

// Vtable slots: IMFAttributes, which media types and samples extend;
// IMFSinkWriter; IMFSample; IMFMediaBuffer.
const SET_UINT32: usize = 21;
const SET_UINT64: usize = 22;
const SET_GUID: usize = 24;
const ADD_STREAM: usize = 3;
const SET_INPUT_MEDIA_TYPE: usize = 4;
const BEGIN_WRITING: usize = 5;
const WRITE_SAMPLE: usize = 6;
const FINALIZE: usize = 11;
const SET_SAMPLE_TIME: usize = 36;
const SET_SAMPLE_DURATION: usize = 38;
const ADD_BUFFER: usize = 42;
const LOCK: usize = 3;
const UNLOCK: usize = 4;
const SET_CURRENT_LENGTH: usize = 6;

#[repr(C)]
struct TypeInfo {
    major: Guid,
    subtype: Guid,
}

#[link(name = "mfplat", kind = "raw-dylib")]
unsafe extern "system" {
    fn MFStartup(version: u32, flags: u32) -> Hresult;
    fn MFShutdown() -> Hresult;
    fn MFCreateAttributes(attributes: *mut *mut c_void, size: u32) -> Hresult;
    fn MFCreateMediaType(media_type: *mut *mut c_void) -> Hresult;
    fn MFCreateMemoryBuffer(length: u32, buffer: *mut *mut c_void) -> Hresult;
    fn MFCreateSample(sample: *mut *mut c_void) -> Hresult;
    fn MFTEnumEx(
        category: Guid,
        flags: u32,
        input: *const TypeInfo,
        output: *const TypeInfo,
        activates: *mut *mut *mut c_void,
        count: *mut u32,
    ) -> Hresult;
}

#[link(name = "mfreadwrite", kind = "raw-dylib")]
unsafe extern "system" {
    fn MFCreateSinkWriterFromURL(
        url: *const u16,
        byte_stream: *mut c_void,
        attributes: *mut c_void,
        writer: *mut *mut c_void,
    ) -> Hresult;
}

#[link(name = "ole32", kind = "raw-dylib")]
unsafe extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, model: u32) -> Hresult;
    fn CoUninitialize();
}

#[link(name = "kernel32", kind = "raw-dylib")]
unsafe extern "system" {
    fn GetTempPathW(length: u32, path: *mut u16) -> u32;
    fn GetCurrentProcessId() -> u32;
    fn GetTickCount64() -> u64;
    fn Sleep(milliseconds: u32);
    fn DeleteFileW(path: *const u16) -> i32;
}

type Hdc = *mut c_void;
type GdiObject = *mut c_void;

#[repr(C)]
#[derive(Default)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
struct CursorInfo {
    size: u32,
    flags: u32,
    cursor: *mut c_void,
    position: Point,
}

#[repr(C)]
struct IconInfo {
    icon: i32,
    hotspot_x: u32,
    hotspot_y: u32,
    mask: GdiObject,
    color: GdiObject,
}

/// `BITMAPV5HEADER`, as the runtime declares it elsewhere.
#[repr(C)]
#[derive(Default)]
struct BitmapHeader {
    size: u32,
    width: i32,
    height: i32,
    planes: u16,
    bit_count: u16,
    compression: u32,
    size_image: u32,
    x_pixels_per_meter: i32,
    y_pixels_per_meter: i32,
    colors_used: u32,
    colors_important: u32,
    red_mask: u32,
    green_mask: u32,
    blue_mask: u32,
    alpha_mask: u32,
    color_space: u32,
    endpoints: [i32; 9],
    gamma_red: u32,
    gamma_green: u32,
    gamma_blue: u32,
    intent: u32,
    profile_data: u32,
    profile_size: u32,
    reserved: u32,
}

#[link(name = "user32", kind = "raw-dylib")]
unsafe extern "system" {
    fn GetDC(window: *mut c_void) -> Hdc;
    fn ReleaseDC(window: *mut c_void, dc: Hdc) -> i32;
    fn GetCursorInfo(info: *mut CursorInfo) -> i32;
    fn GetIconInfo(icon: *mut c_void, info: *mut IconInfo) -> i32;
    fn DrawIconEx(
        dc: Hdc,
        x: i32,
        y: i32,
        icon: *mut c_void,
        width: i32,
        height: i32,
        step: u32,
        brush: *mut c_void,
        flags: u32,
    ) -> i32;
}

#[link(name = "gdi32", kind = "raw-dylib")]
unsafe extern "system" {
    fn CreateCompatibleDC(dc: Hdc) -> Hdc;
    fn CreateDIBSection(
        dc: Hdc,
        info: *const BitmapHeader,
        usage: u32,
        bits: *mut *mut c_void,
        section: *mut c_void,
        offset: u32,
    ) -> GdiObject;
    fn SelectObject(dc: Hdc, object: GdiObject) -> GdiObject;
    fn DeleteObject(object: GdiObject) -> i32;
    fn DeleteDC(dc: Hdc) -> i32;
    fn BitBlt(
        target: Hdc,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        source: Hdc,
        source_x: i32,
        source_y: i32,
        operation: u32,
    ) -> i32;
    fn GdiFlush() -> i32;
}

/// `SRCCOPY | CAPTUREBLT`: the screen as shown, layered windows included.
const CAPTURE_COPY: u32 = 0x00CC_0020 | 0x4000_0000;
const CURSOR_SHOWING: u32 = 1;
const DI_NORMAL: u32 = 3;

/// An interface a creation function returns through its out pointer.
fn created(create: impl FnOnce(*mut *mut c_void) -> Hresult) -> Option<Com> {
    let mut object = null_mut();
    (create(&mut object) >= 0 && !object.is_null()).then(|| Com(object))
}

fn succeeded(result: Hresult) -> Option<()> {
    (result >= 0).then_some(())
}

/// Runs work with the thread in the multithreaded apartment and Media
/// Foundation started.
fn with_media_foundation<T>(work: impl FnOnce() -> Option<T>) -> Option<T> {
    // SAFETY: balanced below; a thread already in another apartment keeps it.
    let joined = unsafe { CoInitializeEx(null_mut(), COINIT_MULTITHREADED) } >= 0;
    // SAFETY: balanced by `MFShutdown`.
    let started = unsafe { MFStartup(MF_VERSION, 0) } >= 0;
    let result = if started { work() } else { None };
    if started {
        // SAFETY: balances the `MFStartup` above.
        unsafe { MFShutdown() };
    }
    if joined {
        // SAFETY: balances the `CoInitializeEx` above.
        unsafe { CoUninitialize() };
    }
    result
}

/// Whether an H.264 encoder was found: unknown, no or yes.
static AVAILABLE: AtomicU8 = AtomicU8::new(0);

/// Whether Windows has an H.264 encoder to record with, as first found.
pub fn available() -> bool {
    match AVAILABLE.load(Ordering::Acquire) {
        0 => {
            let found = find_encoder();
            AVAILABLE.store(if found { 2 } else { 1 }, Ordering::Release);
            found
        }
        known => known == 2,
    }
}

fn find_encoder() -> bool {
    with_media_foundation(|| {
        let output = TypeInfo {
            major: MEDIA_TYPE_VIDEO,
            subtype: VIDEO_FORMAT_H264,
        };
        let mut activates: *mut *mut c_void = null_mut();
        let mut count = 0u32;
        // SAFETY: the type and out pointers are live for the call.
        let result = unsafe {
            MFTEnumEx(
                MFT_CATEGORY_VIDEO_ENCODER,
                MFT_ENUM_FLAGS,
                core::ptr::null(),
                &output,
                &mut activates,
                &mut count,
            )
        };
        if result < 0 || activates.is_null() {
            return Some(false);
        }
        for index in 0..count as usize {
            // SAFETY: the array holds `count` activation objects, each
            // released once here.
            drop(Com(unsafe { *activates.add(index) }));
        }
        // SAFETY: MFTEnumEx allocated the array with CoTaskMemAlloc.
        unsafe { crate::com::CoTaskMemFree(activates.cast()) };
        Some(count > 0)
    })
    .unwrap_or(false)
}

/// Records an area of the screen, `(x, y, width, height)` in device
/// pixels, at a bit rate until the recording of `handle` is asked to stop:
/// the bytes of its MP4 file, or `None` when it could not be encoded.
pub fn record(handle: usize, area: (i32, i32, i32, i32), bits_per_second: u32) -> Option<Vec<u8>> {
    let mut directory = [0u16; 261];
    // SAFETY: the buffer holds 261 units.
    let length = unsafe { GetTempPathW(261, directory.as_mut_ptr()) } as usize;
    if length == 0 || length > 260 {
        return None;
    }
    let directory = alloc::string::String::from_utf16_lossy(&directory[..length]);
    // SAFETY: GetCurrentProcessId has no preconditions.
    let process = unsafe { GetCurrentProcessId() };
    let path = alloc::format!("{directory}nativeboat-recording-{process}-{handle}.mp4");
    let wide: Vec<u16> = path.encode_utf16().chain([0]).collect();
    let encoded = with_media_foundation(|| encode(handle, area, bits_per_second, &wide));
    let bytes = encoded.and_then(|()| crate::platform::read_file(&path));
    // SAFETY: a null-terminated path; a missing file is not an error here.
    unsafe { DeleteFileW(wide.as_ptr()) };
    bytes
}

fn media_type() -> Option<Com> {
    // SAFETY: the out pointer is writable.
    created(|out| unsafe { MFCreateMediaType(out) })
}

fn set_u32(attributes: &Com, key: &Guid, value: u32) -> Option<()> {
    // SAFETY: IMFAttributes::SetUINT32(key, value) on a live store.
    succeeded(unsafe {
        attributes.method::<unsafe extern "system" fn(*mut c_void, *const Guid, u32) -> Hresult>(
            SET_UINT32,
        )(attributes.0, key, value)
    })
}

fn set_u64(attributes: &Com, key: &Guid, high: u32, low: u32) -> Option<()> {
    // SAFETY: IMFAttributes::SetUINT64(key, value) on a live store.
    succeeded(unsafe {
        attributes.method::<unsafe extern "system" fn(*mut c_void, *const Guid, u64) -> Hresult>(
            SET_UINT64,
        )(attributes.0, key, (u64::from(high) << 32) | u64::from(low))
    })
}

fn set_guid(attributes: &Com, key: &Guid, value: &Guid) -> Option<()> {
    // SAFETY: IMFAttributes::SetGUID(key, value) on a live store.
    succeeded(unsafe {
        attributes
            .method::<unsafe extern "system" fn(*mut c_void, *const Guid, *const Guid) -> Hresult>(
                SET_GUID,
            )(attributes.0, key, value)
    })
}

/// A video media type of a subtype, size and the recording's frame rate.
fn video_type(subtype: &Guid, width: u32, height: u32) -> Option<Com> {
    let media = media_type()?;
    set_guid(&media, &MF_MT_MAJOR_TYPE, &MEDIA_TYPE_VIDEO)?;
    set_guid(&media, &MF_MT_SUBTYPE, subtype)?;
    set_u32(&media, &MF_MT_INTERLACE_MODE, PROGRESSIVE)?;
    set_u64(&media, &MF_MT_FRAME_SIZE, width, height)?;
    set_u64(&media, &MF_MT_FRAME_RATE, FRAMES_PER_SECOND as u32, 1)?;
    set_u64(&media, &MF_MT_PIXEL_ASPECT_RATIO, 1, 1)?;
    Some(media)
}

fn encode(
    handle: usize,
    (x, y, width, height): (i32, i32, i32, i32),
    bits_per_second: u32,
    path: &[u16],
) -> Option<()> {
    // H.264 frames have even sizes.
    let (width, height) = (width & !1, height & !1);
    if width < 2 || height < 2 {
        return None;
    }
    // SAFETY: the out pointer is writable.
    let attributes = created(|out| unsafe { MFCreateAttributes(out, 1) })?;
    set_u32(&attributes, &MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
    // SAFETY: a null-terminated path and a live attribute store.
    let writer = created(|out| unsafe {
        MFCreateSinkWriterFromURL(path.as_ptr(), null_mut(), attributes.0, out)
    })?;
    let (frame_width, frame_height) = (width as u32, height as u32);
    let output = video_type(&VIDEO_FORMAT_H264, frame_width, frame_height)?;
    set_u32(&output, &MF_MT_AVG_BITRATE, bits_per_second.max(1))?;
    set_u32(&output, &MF_MT_MPEG2_PROFILE, BASELINE_PROFILE)?;
    let mut stream = 0u32;
    // SAFETY: IMFSinkWriter::AddStream(type, index) with a live type.
    succeeded(unsafe {
        writer.method::<unsafe extern "system" fn(*mut c_void, *mut c_void, *mut u32) -> Hresult>(
            ADD_STREAM,
        )(writer.0, output.0, &mut stream)
    })?;
    let input = video_type(&VIDEO_FORMAT_RGB32, frame_width, frame_height)?;
    // A positive stride: the rows run top to bottom, as captured.
    set_u32(&input, &MF_MT_DEFAULT_STRIDE, frame_width * 4)?;
    // SAFETY: IMFSinkWriter::SetInputMediaType(stream, type, parameters).
    succeeded(unsafe {
        writer.method::<unsafe extern "system" fn(*mut c_void, u32, *mut c_void, *mut c_void) -> Hresult>(
            SET_INPUT_MEDIA_TYPE,
        )(writer.0, stream, input.0, null_mut())
    })?;
    // SAFETY: IMFSinkWriter::BeginWriting on a configured writer.
    succeeded(unsafe {
        writer.method::<unsafe extern "system" fn(*mut c_void) -> Hresult>(BEGIN_WRITING)(writer.0)
    })?;
    let capture = Capture::new(x, y, width, height)?;
    // SAFETY: GetTickCount64 has no preconditions.
    let started = unsafe { GetTickCount64() };
    let mut next = 0u64;
    let mut written = 0u32;
    loop {
        // A recording has at least its first frame.
        if written > 0 && stopping(handle) {
            break;
        }
        // SAFETY: as above.
        let elapsed = unsafe { GetTickCount64() } - started;
        let due = next * 1000 / FRAMES_PER_SECOND;
        if elapsed < due {
            // Short naps, so that a stop is seen soon.
            // SAFETY: Sleep has no preconditions.
            unsafe { Sleep((due - elapsed).min(10) as u32) };
            continue;
        }
        // Frames a slow capture has no time for are left out.
        next = elapsed * FRAMES_PER_SECOND / 1000 + 1;
        capture.grab();
        write_frame(&writer, stream, capture.pixels(), elapsed * 10_000)?;
        written += 1;
    }
    // SAFETY: IMFSinkWriter::Finalize completes the file.
    succeeded(unsafe {
        writer.method::<unsafe extern "system" fn(*mut c_void) -> Hresult>(FINALIZE)(writer.0)
    })
}

/// Writes one frame at a time in 100-nanosecond units.
fn write_frame(writer: &Com, stream: u32, pixels: &[u8], time: u64) -> Option<()> {
    let length = u32::try_from(pixels.len()).ok()?;
    // SAFETY: the out pointer is writable.
    let buffer = created(|out| unsafe { MFCreateMemoryBuffer(length, out) })?;
    let mut data: *mut u8 = null_mut();
    // SAFETY: IMFMediaBuffer::Lock gives the buffer's memory, at least
    // `length` bytes, until Unlock.
    unsafe {
        succeeded(buffer.method::<unsafe extern "system" fn(
            *mut c_void,
            *mut *mut u8,
            *mut u32,
            *mut u32,
        ) -> Hresult>(LOCK)(
            buffer.0, &mut data, null_mut(), null_mut()
        ))?;
        core::ptr::copy_nonoverlapping(pixels.as_ptr(), data, pixels.len());
        buffer.method::<unsafe extern "system" fn(*mut c_void) -> Hresult>(UNLOCK)(buffer.0);
        succeeded(buffer
            .method::<unsafe extern "system" fn(*mut c_void, u32) -> Hresult>(
                SET_CURRENT_LENGTH,
            )(buffer.0, length))?;
    }
    // SAFETY: the out pointer is writable.
    let sample = created(|out| unsafe { MFCreateSample(out) })?;
    let duration = 10_000_000 / FRAMES_PER_SECOND as i64;
    // SAFETY: IMFSample's AddBuffer, SetSampleTime and SetSampleDuration,
    // then IMFSinkWriter::WriteSample, on live objects.
    unsafe {
        succeeded(sample
            .method::<unsafe extern "system" fn(*mut c_void, *mut c_void) -> Hresult>(
                ADD_BUFFER,
            )(sample.0, buffer.0))?;
        succeeded(sample
            .method::<unsafe extern "system" fn(*mut c_void, i64) -> Hresult>(
                SET_SAMPLE_TIME,
            )(sample.0, time as i64))?;
        succeeded(sample
            .method::<unsafe extern "system" fn(*mut c_void, i64) -> Hresult>(
                SET_SAMPLE_DURATION,
            )(sample.0, duration))?;
        succeeded(writer.method::<unsafe extern "system" fn(
            *mut c_void,
            u32,
            *mut c_void,
        ) -> Hresult>(WRITE_SAMPLE)(
            writer.0, stream, sample.0
        ))
    }
}

/// A bitmap the screen area is copied into, top row first.
struct Capture {
    screen: Hdc,
    memory: Hdc,
    bitmap: GdiObject,
    previous: GdiObject,
    bits: *mut u8,
    area: (i32, i32, i32, i32),
}

impl Capture {
    fn new(x: i32, y: i32, width: i32, height: i32) -> Option<Capture> {
        // SAFETY: the screen's DC, released when the capture drops.
        let screen = unsafe { GetDC(null_mut()) };
        if screen.is_null() {
            return None;
        }
        // SAFETY: a DC compatible with the live screen DC.
        let memory = unsafe { CreateCompatibleDC(screen) };
        let header = BitmapHeader {
            size: core::mem::size_of::<BitmapHeader>() as u32,
            width,
            // A negative height: rows from the top down.
            height: -height,
            planes: 1,
            bit_count: 32,
            ..BitmapHeader::default()
        };
        let mut bits = null_mut();
        // SAFETY: a complete header; the section lives until drop.
        let bitmap = unsafe { CreateDIBSection(memory, &header, 0, &mut bits, null_mut(), 0) };
        let previous = if bitmap.is_null() || memory.is_null() {
            null_mut()
        } else {
            // SAFETY: selects the section into the memory DC until drop.
            unsafe { SelectObject(memory, bitmap) }
        };
        let capture = Capture {
            screen,
            memory,
            bitmap,
            previous,
            bits: bits.cast(),
            area: (x, y, width, height),
        };
        (!memory.is_null() && !bitmap.is_null() && !bits.is_null()).then_some(capture)
    }

    /// Copies the screen area, and the cursor over it.
    fn grab(&self) {
        let (x, y, width, height) = self.area;
        // SAFETY: both DCs are live; the cursor's bitmaps are freed.
        unsafe {
            BitBlt(
                self.memory,
                0,
                0,
                width,
                height,
                self.screen,
                x,
                y,
                CAPTURE_COPY,
            );
            let mut cursor = CursorInfo {
                size: core::mem::size_of::<CursorInfo>() as u32,
                flags: 0,
                cursor: null_mut(),
                position: Point::default(),
            };
            if GetCursorInfo(&mut cursor) != 0 && cursor.flags & CURSOR_SHOWING != 0 {
                let mut icon = IconInfo {
                    icon: 0,
                    hotspot_x: 0,
                    hotspot_y: 0,
                    mask: null_mut(),
                    color: null_mut(),
                };
                if GetIconInfo(cursor.cursor, &mut icon) != 0 {
                    for bitmap in [icon.mask, icon.color] {
                        if !bitmap.is_null() {
                            DeleteObject(bitmap);
                        }
                    }
                }
                DrawIconEx(
                    self.memory,
                    cursor.position.x - x - icon.hotspot_x as i32,
                    cursor.position.y - y - icon.hotspot_y as i32,
                    cursor.cursor,
                    0,
                    0,
                    0,
                    null_mut(),
                    DI_NORMAL,
                );
            }
            GdiFlush();
        }
    }

    fn pixels(&self) -> &[u8] {
        let (_, _, width, height) = self.area;
        // SAFETY: the section holds `width * height` 32-bit pixels, drawn
        // to once GdiFlush has returned.
        unsafe { core::slice::from_raw_parts(self.bits, (width * height * 4) as usize) }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        // SAFETY: these objects were made by `new` and are no longer used.
        unsafe {
            if !self.previous.is_null() {
                SelectObject(self.memory, self.previous);
            }
            if !self.bitmap.is_null() {
                DeleteObject(self.bitmap);
            }
            if !self.memory.is_null() {
                DeleteDC(self.memory);
            }
            ReleaseDC(null_mut(), self.screen);
        }
    }
}

#[cfg(test)]
#[path = "capture/tests.rs"]
mod tests;

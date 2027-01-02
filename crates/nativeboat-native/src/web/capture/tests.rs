//! Screen recording tests.
use super::*;

#[test]
fn recordings_encode_the_screen_as_mp4_until_stopped() {
    let available = available();
    // The encoder is looked for once.
    assert_eq!(super::available(), available);
    let handle = claim().unwrap();
    assert!(!stopping(handle));
    let recorder = std::thread::spawn(move || record(handle, (0, 0, 96, 64), 500_000));
    std::thread::sleep(std::time::Duration::from_millis(150));
    stop(handle);
    assert!(stopping(handle));
    let bytes = recorder.join().unwrap();
    release(handle);
    if available {
        let bytes = bytes.unwrap();
        assert_eq!(&bytes[4..8], b"ftyp");
    } else {
        assert!(bytes.is_none());
    }
    // Areas too small for H.264 frames are not recorded.
    let handle = claim().unwrap();
    assert!(record(handle, (0, 0, 1, 64), 500_000).is_none());
    release(handle);
}

#[test]
fn recording_handles_are_claimed_until_released() {
    let slots = [const { AtomicU8::new(FREE) }; 2];
    assert_eq!(claim_in(&slots), Some(0));
    assert_eq!(claim_in(&slots), Some(1));
    assert_eq!(claim_in(&slots), None);
    slots[0].store(FREE, Ordering::Release);
    assert_eq!(claim_in(&slots), Some(0));
    // Handles out of range are stopped, and stopping or releasing them
    // does nothing.
    assert!(stopping(SLOTS.len()));
    stop(SLOTS.len());
    release(SLOTS.len());
    // Only a recording is asked to stop.
    let handle = claim().unwrap();
    stop(handle);
    stop(handle);
    assert!(stopping(handle));
    release(handle);
}

#[test]
fn captures_copy_the_screen_with_the_cursor() {
    let capture = Capture::new(0, 0, 8, 4).unwrap();
    capture.grab();
    assert_eq!(capture.pixels().len(), 8 * 4 * 4);
}

include!("stack.rs");

use std::sync::atomic::{AtomicI32, Ordering};

static GUARD_DROPS: AtomicI32 = AtomicI32::new(0);
static PAYLOAD_DROPS: AtomicI32 = AtomicI32::new(0);
const CATCH_MARKER: i32 = -999;
const DIAGNOSTIC_OPAQUE: &str = "<non-string panic payload>";
const DIAGNOSTIC_NORMAL: u32 = 0;
const DIAGNOSTIC_CAUGHT: u32 = 1;
const DIAGNOSTIC_TRUNCATED: u32 = 2;
const DIAGNOSTIC_OPAQUE_STATUS: u32 = 3;
const DIAGNOSTIC_INVALID_ARGUMENT: u32 = 4;

struct Guard;
impl Drop for Guard {
    fn drop(&mut self) { GUARD_DROPS.fetch_add(1, Ordering::SeqCst); }
}

struct ProbePayload { bytes: Vec<u8> }
impl Drop for ProbePayload {
    fn drop(&mut self) {
        drop(std::mem::take(&mut self.bytes));
        PAYLOAD_DROPS.fetch_add(1, Ordering::SeqCst);
    }
}

#[inline(never)]
fn panic_if_negative(value: i32) -> i32 {
    if value < 0 {
        let _guard = Guard;
        std::panic::panic_any(ProbePayload { bytes: vec![0x5a; 128] });
    }
    value
}

#[inline(never)]
fn diagnostic_panic(kind: i32) -> ! {
    let _guard = Guard;
    match kind {
        1 => std::panic::panic_any("static diagnostic"),
        2 => std::panic::panic_any(String::from("owned diagnostic")),
        3 => std::panic::panic_any(ProbePayload { bytes: vec![0x5a; 128] }),
        4 => std::panic::panic_any(String::from("unicode diagnostic ☃")),
        5 => std::panic::panic_any(String::from("embedded\0nul")),
        _ => std::panic::panic_any(ProbePayload { bytes: vec![0x5a; 128] }),
    }
}

#[unsafe(no_mangle)]
pub extern "C-unwind" fn rust_catch_probe(value: i32) -> i32 {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| panic_if_negative(value))) {
        Ok(result) => result,
        Err(payload) => { drop(payload); CATCH_MARKER }
    }
}

/// Caller must provide valid, distinct writable out pointers. `buffer` and both out pointers must not overlap. `buffer` must point to
/// `capacity` writable bytes when capacity is nonzero; null is valid at zero.
/// Statuses: 0 normal, 1 caught, 2 caught/truncated, 3 caught/opaque payload,
/// 4 invalid argument; when output pointers are valid, their lengths are zero on this result. Truncation ends at a UTF-8 character boundary and takes precedence over opaque status.
#[unsafe(no_mangle)]
pub extern "C" fn rust_diagnostic_probe(
    kind: i32,
    buffer: *mut u8,
    capacity: u32,
    written: *mut u32,
    required: *mut u64,
) -> u32 {
    if written.is_null() || required.is_null() {
        return DIAGNOSTIC_INVALID_ARGUMENT;
    }
    unsafe { *written = 0; std::ptr::write_unaligned(required, 0); }
    if capacity != 0 && buffer.is_null() { return DIAGNOSTIC_INVALID_ARGUMENT; }
    if kind == 0 { return DIAGNOSTIC_NORMAL; }

    let payload = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> () { diagnostic_panic(kind) })) {
        Ok(()) => return DIAGNOSTIC_NORMAL,
        Err(payload) => payload,
    };
    let (message, opaque) = if let Some(value) = payload.downcast_ref::<&'static str>() {
        (*value, false)
    } else if let Some(value) = payload.downcast_ref::<String>() {
        (value.as_str(), false)
    } else {
        (DIAGNOSTIC_OPAQUE, true)
    };
    let bytes = message.as_bytes();
    let required_len = bytes.len() as u64;
    let mut copied = bytes.len().min(capacity as usize);
    while !message.is_char_boundary(copied) { copied -= 1; }
    if copied != 0 {
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer, copied); }
    }
    let truncated = copied != bytes.len();
    let status = if truncated { DIAGNOSTIC_TRUNCATED } else if opaque { DIAGNOSTIC_OPAQUE_STATUS } else { DIAGNOSTIC_CAUGHT };
    drop(payload);
    unsafe { *written = copied as u32; std::ptr::write_unaligned(required, required_len); }
    status
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_guard_drop_count() -> i32 {
    GUARD_DROPS.load(Ordering::SeqCst)
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_payload_drop_count() -> i32 {
    PAYLOAD_DROPS.load(Ordering::SeqCst)
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_is_panicking() -> bool {
    std::thread::panicking()
}
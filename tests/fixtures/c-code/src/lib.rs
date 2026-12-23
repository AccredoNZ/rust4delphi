//! C code and thread-local destructors linked into a Delphi host.
use std::cell::Cell;
use std::sync::atomic::{AtomicU32, Ordering};

unsafe extern "C-unwind" {
    fn c_code_first(seed: u32) -> u32;
    fn c_code_fill(length: u32);
    fn c_code_raise(length: u32);
    fn c_code_count() -> u32;
}

#[repr(align(64))]
struct Aligned(Cell<u32>);

static DROPS: AtomicU32 = AtomicU32::new(0);

struct CountDrop;

impl Drop for CountDrop {
    fn drop(&mut self) {
        DROPS.fetch_add(1, Ordering::SeqCst);
    }
}

thread_local! {
    static LOCAL: CountDrop = const { CountDrop };
    static COUNT: Aligned = const { Aligned(Cell::new(40)) };
}

/// Gives the calling thread a value that has a destructor.
#[unsafe(no_mangle)]
pub extern "C" fn c_code_use_local() {
    LOCAL.with(|_| ());
}

/// The number of destructors that ran.
#[unsafe(no_mangle)]
pub extern "C" fn c_code_drops() -> u32 {
    DROPS.load(Ordering::SeqCst)
}

/// Counts the calls of each thread in a Rust and in a C thread-local value.
/// Returns 0 if the two counts differ or the Rust value is not aligned.
#[unsafe(no_mangle)]
pub extern "C" fn c_code_thread_count() -> u32 {
    COUNT.with(|count| {
        count.0.set(count.0.get() + 1);
        // SAFETY: the C function takes nothing and uses only its own storage.
        let c_count = unsafe { c_code_count() };
        let aligned = (count as *const Aligned).addr().is_multiple_of(64);
        if aligned && c_count == count.0.get() {
            c_count
        } else {
            0
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn c_code_sum(seed: u32) -> u32 {
    // SAFETY: the C function takes any value and uses only its own storage.
    unsafe { c_code_first(seed) }
}

/// Writes `length` bytes into an 8-byte C array. A `length` above 8 smashes the
/// stack, which the cookie check must turn into a fail-fast exit.
#[unsafe(no_mangle)]
pub extern "C" fn c_code_overflow(length: u32) {
    // SAFETY: none for `length` above 8. The test depends on the cookie check.
    unsafe { c_code_fill(length) }
}

/// Raises a Windows exception through a C frame that wrote `length` bytes into
/// an 8-byte array. The host catches it.
#[unsafe(no_mangle)]
pub extern "C-unwind" fn c_code_raise_after_fill(length: u32) {
    // SAFETY: none for `length` above 8. The test depends on the cookie check.
    unsafe { c_code_raise(length) }
}

/// Returns how many thread-local values were dropped after `count` threads
/// ended.
#[unsafe(no_mangle)]
pub extern "C" fn c_code_thread_drops(count: u32) -> u32 {
    for _ in 0..count {
        let joined = std::thread::spawn(|| LOCAL.with(|_| ())).join();
        if joined.is_err() {
            break;
        }
    }
    DROPS.load(Ordering::SeqCst)
}

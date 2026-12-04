include!("useful.rs");

#[cfg(delphi_allocator)]
use std::alloc::{GlobalAlloc, Layout};

#[cfg(delphi_allocator)]
unsafe extern "C" {
    fn DelphiRustAlloc(size: usize, align: usize) -> *mut u8;
    fn DelphiRustAllocZeroed(size: usize, align: usize) -> *mut u8;
    fn DelphiRustDealloc(ptr: *mut u8, size: usize, align: usize);
    fn DelphiRustRealloc(ptr: *mut u8, old_size: usize, align: usize, new_size: usize) -> *mut u8;
}

#[cfg(delphi_allocator)]
struct DelphiAllocator;

#[cfg(delphi_allocator)]
unsafe impl GlobalAlloc for DelphiAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        unsafe { DelphiRustAlloc(layout.size(), layout.align()) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        unsafe { DelphiRustAllocZeroed(layout.size(), layout.align()) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { DelphiRustDealloc(ptr, layout.size(), layout.align()) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        unsafe { DelphiRustRealloc(ptr, layout.size(), layout.align(), new_size) }
    }
}

#[cfg(delphi_allocator)]
#[global_allocator]
static ALLOCATOR: DelphiAllocator = DelphiAllocator;

#[repr(align(64))]
struct AlignedCounter(std::cell::Cell<u64>);

thread_local! {
    static COUNTER: AlignedCounter = const { AlignedCounter(std::cell::Cell::new(7)) };
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_tls_tick() -> u64 {
    COUNTER.with(|value| {
        let next = value.0.get().wrapping_add(1);
        value.0.set(next);
        next
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_tls_address() -> usize {
    COUNTER.with(|value| value as *const AlignedCounter as usize)
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_force_panic() {
    panic!("intentional Rust panic from Delphi integration test");
}

#[cfg(target_arch = "x86_64")]
type StackCallback = extern "C" fn(usize, usize);

#[cfg(target_arch = "x86_64")]
#[inline(never)]
#[unsafe(no_mangle)]
extern "C" fn rust_stack_inner(callback: StackCallback) {
    let mut frame = [0usize; 16];
    frame[0] = rust_stack_inner as *const () as usize;
    std::hint::black_box(&mut frame);
    callback(
        rust_stack_inner as *const () as usize,
        rust_stack_outer as *const () as usize,
    );
    std::hint::black_box(frame);
}

#[cfg(target_arch = "x86_64")]
#[inline(never)]
#[unsafe(no_mangle)]
extern "C" fn rust_stack_outer(callback: StackCallback) {
    let mut frame = [0usize; 16];
    frame[0] = rust_stack_outer as *const () as usize;
    std::hint::black_box(&mut frame);
    rust_stack_inner(callback);
    std::hint::black_box(frame);
}

#[cfg(target_arch = "x86_64")]
#[unsafe(no_mangle)]
pub extern "C" fn rust_stack_probe(callback: StackCallback) {
    rust_stack_outer(callback);
}

#[cfg(target_arch = "x86")]
pub type StackCallback = unsafe extern "C" fn() -> u32;

#[cfg(target_arch = "x86")]
#[unsafe(no_mangle)]
#[inline(never)]
pub unsafe extern "C" fn rust_stack_inner(callback: StackCallback) -> u32 {
    let frames = unsafe { callback() };
    std::hint::black_box(frames)
}

#[cfg(target_arch = "x86")]
#[unsafe(no_mangle)]
#[inline(never)]
pub unsafe extern "C" fn rust_stack_outer(callback: StackCallback) -> u32 {
    let frames = unsafe { rust_stack_inner(callback) };
    std::hint::black_box(frames)
}

#[cfg(target_arch = "x86")]
#[unsafe(no_mangle)]
#[inline(never)]
pub extern "C" fn rust_stack_end_marker() -> u32 {
    std::hint::black_box(0)
}

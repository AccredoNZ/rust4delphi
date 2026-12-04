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

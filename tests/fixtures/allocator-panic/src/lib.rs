#[cfg(delphi_allocator)]
mod delphi_allocator {
    include!(concat!(env!("RUST4DELPHI_ROOT"), "/src/allocator.rs"));
}

/// Sum Rust-owned values, or deliberately panic when `fail` is nonzero.
///
/// Returns 0 on success, 1 for a caught panic, or 2 for a null output pointer.
///
/// # Safety
/// `total` must be null or point to an aligned, writable `u64`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rust_try_sum(fail: u32, total: *mut u64) -> u32 {
    if total.is_null() {
        return 2;
    }
    unsafe { *total = 0 };
    let outcome = std::panic::catch_unwind(|| {
        let values = std::hint::black_box(vec![1_u64, 2, 3, 4, 5]);
        assert_eq!(fail, 0, "example request failed");
        values.iter().sum()
    });
    match outcome {
        Ok(sum) => {
            unsafe { *total = sum };
            0
        }
        Err(payload) => {
            drop(payload);
            1
        }
    }
}

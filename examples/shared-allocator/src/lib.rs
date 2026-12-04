#[cfg(delphi_allocator)]
mod delphi_allocator {
    include!(concat!(env!("RUST4DELPHI_ROOT"), "/src/allocator.rs"));
}

/// Sum values allocated and released by Rust.
#[unsafe(no_mangle)]
pub extern "C" fn rust_sum() -> u64 {
    let values = std::hint::black_box(vec![1_u64, 2, 3, 4, 5]);
    values.iter().sum()
}

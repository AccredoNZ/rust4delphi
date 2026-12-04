unsafe extern "C" {
    fn native_first(value: i32) -> i32;
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_add(left: i32, right: i32) -> i32 {
    let values = std::hint::black_box(vec![left, right]);
    // SAFETY: native_first accepts every i32 and retains no references.
    unsafe { native_first(values.into_iter().sum()) }
}

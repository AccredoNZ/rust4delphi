/// Returns the sum of the integers from one through `count`.
#[unsafe(no_mangle)]
pub extern "C" fn rust_sum(count: u32) -> u32 {
    let values: Vec<u32> = (1..=count).collect();
    std::hint::black_box(values).iter().sum()
}

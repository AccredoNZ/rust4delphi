#[unsafe(no_mangle)]
pub extern "C" fn rust_add(a: i32, b: i32) -> i32 {
    a.wrapping_add(b)
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_work(n: u32) -> u64 {
    let mut values = Vec::with_capacity(n as usize);
    let mut text = String::new();
    for i in 0..n {
        values.push(u64::from(i));
        text.push_str("rust");
    }
    std::hint::black_box(&values);
    std::hint::black_box(&text);
    values.iter().sum::<u64>() + text.len() as u64
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_scale(a: f64, b: f64) -> f64 {
    a * b
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_half(value: f32) -> f32 {
    value * 0.5
}

#[repr(C)]
pub struct RustMeasure {
    pub value: f64,
    pub count: u32,
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_measure_make(value: f64, count: u32) -> RustMeasure {
    RustMeasure { value, count }
}

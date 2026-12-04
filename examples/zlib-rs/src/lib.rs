pub use libz_rs_sys::*;

use zlib_rs::{
    Deflate, DeflateConfig, DeflateError, DeflateFlush, Inflate, InflateConfig, InflateError,
    Method, Status, Strategy,
};

const RUST_STREAM_ERROR: i32 = -2;

const GZIP_EXTRA: usize = 18;

fn window_bits(format: i32) -> Option<i32> {
    match format {
        0 => Some(15),
        1 => Some(-15),
        2 => Some(31),
        _ => None,
    }
}

unsafe fn input_slice<'a>(pointer: *const u8, length: usize) -> Option<&'a [u8]> {
    if length == 0 {
        Some(&[])
    } else if pointer.is_null() {
        None
    } else {
        Some(unsafe { core::slice::from_raw_parts(pointer, length) })
    }
}

unsafe fn output_slice<'a>(pointer: *mut u8, length: usize) -> Option<&'a mut [u8]> {
    if length == 0 {
        Some(&mut [])
    } else if pointer.is_null() {
        None
    } else {
        Some(unsafe { core::slice::from_raw_parts_mut(pointer, length) })
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn rustzlib_compress_bound(input_len: usize) -> usize {
    zlib_rs::compress_bound(input_len).saturating_add(GZIP_EXTRA)
}

/// # Safety
/// `output_len` must be writable. Nonempty input and output buffers must be valid for
/// their lengths, and all three memory regions must be disjoint.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rustzlib_compress(
    input: *const u8,
    input_len: usize,
    output: *mut u8,
    output_cap: usize,
    output_len: *mut usize,
    format: i32,
    level: i32,
) -> i32 {
    if output_len.is_null() {
        return RUST_STREAM_ERROR;
    }
    unsafe { *output_len = 0 };
    let Some(window_bits) = window_bits(format) else {
        return RUST_STREAM_ERROR;
    };
    let Some(input) = (unsafe { input_slice(input, input_len) }) else {
        return RUST_STREAM_ERROR;
    };
    let Some(output) = (unsafe { output_slice(output, output_cap) }) else {
        return RUST_STREAM_ERROR;
    };
    let config = DeflateConfig {
        level,
        method: Method::Deflated,
        window_bits,
        mem_level: 8,
        strategy: Strategy::Default,
    };
    let (written, code) = zlib_rs::compress_slice(output, input, config);
    unsafe { *output_len = written.len() };
    code as i32
}

/// # Safety
/// `output_len` must be writable. Nonempty input and output buffers must be valid for
/// their lengths, and all three memory regions must be disjoint.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rustzlib_decompress(
    input: *const u8,
    input_len: usize,
    output: *mut u8,
    output_cap: usize,
    output_len: *mut usize,
    format: i32,
) -> i32 {
    if output_len.is_null() {
        return RUST_STREAM_ERROR;
    }
    unsafe { *output_len = 0 };
    let Some(window_bits) = window_bits(format) else {
        return RUST_STREAM_ERROR;
    };
    let Some(input) = (unsafe { input_slice(input, input_len) }) else {
        return RUST_STREAM_ERROR;
    };
    let Some(output) = (unsafe { output_slice(output, output_cap) }) else {
        return RUST_STREAM_ERROR;
    };
    let (written, code) = zlib_rs::decompress_slice(output, input, InflateConfig { window_bits });
    unsafe { *output_len = written.len() };
    code as i32
}

pub struct InflateHandle {
    inflate: Inflate,
    window_bits: i32,
}

fn deflate_args_valid(level: i32, window_bits: i32) -> bool {
    (-1..=9).contains(&level) && matches!(window_bits, -15..=-9 | 8..=15 | 25..=31)
}

fn inflate_window_bits_valid(window_bits: i32) -> bool {
    matches!(window_bits, -15..=-8)
        || ((0..=47).contains(&window_bits) && (window_bits & 15 == 0 || window_bits & 15 >= 8))
}

fn new_inflate(window_bits: i32) -> Inflate {
    if window_bits < 0 {
        Inflate::new(false, (-window_bits) as u8)
    } else {
        Inflate::new(true, window_bits as u8)
    }
}

fn status_code(status: Status) -> i32 {
    match status {
        Status::Ok => Z_OK,
        Status::StreamEnd => Z_STREAM_END,
        Status::BufError => Z_BUF_ERROR,
    }
}

fn deflate_error_code(error: DeflateError) -> i32 {
    match error {
        DeflateError::StreamError => RUST_STREAM_ERROR,
        DeflateError::DataError => -3,
        DeflateError::MemError => -4,
    }
}

fn inflate_error_code(error: InflateError) -> i32 {
    match error {
        InflateError::NeedDict { .. } => 2,
        InflateError::StreamError => RUST_STREAM_ERROR,
        InflateError::DataError => -3,
        InflateError::MemError => -4,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn rustzlib_deflate_new(level: i32, window_bits: i32) -> *mut Deflate {
    if !deflate_args_valid(level, window_bits) {
        return core::ptr::null_mut();
    }
    let config = DeflateConfig {
        level,
        method: Method::Deflated,
        window_bits,
        mem_level: 8,
        strategy: Strategy::Default,
    };
    Box::into_raw(Box::new(Deflate::new_with_config(config)))
}

/// # Safety
/// `handle` must be an exclusive live handle returned by `rustzlib_deflate_new`.
/// The counters must be writable, the buffers valid for their lengths, and these
/// regions must not overlap.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rustzlib_deflate_chunk(
    handle: *mut Deflate,
    input: *const u8,
    input_len: usize,
    input_used: *mut usize,
    output: *mut u8,
    output_cap: usize,
    output_used: *mut usize,
    flush: i32,
) -> i32 {
    if input_used.is_null() || output_used.is_null() {
        return RUST_STREAM_ERROR;
    }
    unsafe {
        *input_used = 0;
        *output_used = 0;
    }
    let flush = match flush {
        Z_NO_FLUSH => DeflateFlush::NoFlush,
        Z_FINISH => DeflateFlush::Finish,
        _ => return RUST_STREAM_ERROR,
    };
    if handle.is_null() {
        return RUST_STREAM_ERROR;
    }
    let Some(input) = (unsafe { input_slice(input, input_len) }) else {
        return RUST_STREAM_ERROR;
    };
    let Some(output) = (unsafe { output_slice(output, output_cap) }) else {
        return RUST_STREAM_ERROR;
    };
    let deflate = unsafe { &mut *handle };
    let start_in = deflate.total_in();
    let start_out = deflate.total_out();
    let result = deflate.compress(input, output, flush);
    unsafe {
        *input_used = (deflate.total_in() - start_in) as usize;
        *output_used = (deflate.total_out() - start_out) as usize;
    }
    match result {
        Ok(status) => status_code(status),
        Err(error) => deflate_error_code(error),
    }
}

/// # Safety
/// `handle` must be null or a live handle returned by `rustzlib_deflate_new`.
/// A nonnull handle must be freed exactly once and not used afterward.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rustzlib_deflate_free(handle: *mut Deflate) {
    if !handle.is_null() {
        drop(unsafe { Box::from_raw(handle) });
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn rustzlib_inflate_new(window_bits: i32) -> *mut InflateHandle {
    if !inflate_window_bits_valid(window_bits) {
        return core::ptr::null_mut();
    }
    Box::into_raw(Box::new(InflateHandle {
        inflate: new_inflate(window_bits),
        window_bits,
    }))
}

/// # Safety
/// `handle` must be an exclusive live handle returned by `rustzlib_inflate_new`.
/// The counters must be writable, the buffers valid for their lengths, and these
/// regions must not overlap.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rustzlib_inflate_chunk(
    handle: *mut InflateHandle,
    input: *const u8,
    input_len: usize,
    input_used: *mut usize,
    output: *mut u8,
    output_cap: usize,
    output_used: *mut usize,
) -> i32 {
    if input_used.is_null() || output_used.is_null() {
        return RUST_STREAM_ERROR;
    }
    unsafe {
        *input_used = 0;
        *output_used = 0;
    }
    if handle.is_null() {
        return RUST_STREAM_ERROR;
    }
    let Some(input) = (unsafe { input_slice(input, input_len) }) else {
        return RUST_STREAM_ERROR;
    };
    let Some(output) = (unsafe { output_slice(output, output_cap) }) else {
        return RUST_STREAM_ERROR;
    };
    let inflate = unsafe { &mut (*handle).inflate };
    let start_in = inflate.total_in();
    let start_out = inflate.total_out();
    let result = inflate.decompress(input, output, zlib_rs::InflateFlush::NoFlush);
    unsafe {
        *input_used = (inflate.total_in() - start_in) as usize;
        *output_used = (inflate.total_out() - start_out) as usize;
    }
    match result {
        Ok(status) => status_code(status),
        Err(error) => inflate_error_code(error),
    }
}

/// # Safety
/// `handle` must be an exclusive live handle returned by `rustzlib_inflate_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rustzlib_inflate_reset(handle: *mut InflateHandle) -> i32 {
    if handle.is_null() {
        return RUST_STREAM_ERROR;
    }
    let handle = unsafe { &mut *handle };
    handle.inflate = new_inflate(handle.window_bits);
    Z_OK
}

/// # Safety
/// `handle` must be null or a live handle returned by `rustzlib_inflate_new`.
/// A nonnull handle must be freed exactly once and not used afterward.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rustzlib_inflate_free(handle: *mut InflateHandle) {
    if !handle.is_null() {
        drop(unsafe { Box::from_raw(handle) });
    }
}

use std::hint::black_box;

mod compression_pipeline {
    pub struct ApplicationRequestContext;
    pub struct CallerOwnedCompressionBuffer;
    pub struct SharedAllocatorConfiguration;
    pub struct PanicRecoveryConfiguration;
    pub struct CallbackExecutionContext;
    pub struct PerThreadRuntimeInitializationState;
    pub struct CrossLanguageOwnershipConfiguration;

    #[inline(never)]
    pub fn rust_generic_frame<T>(callback: extern "C" fn() -> u32) -> u32 {
        let marker = std::hint::black_box(std::mem::size_of::<T>() as u32);
        let result = callback();
        std::hint::black_box(result + marker + 1)
    }

    #[inline(never)]
    pub fn rust_outer_frame<T>(callback: extern "C" fn() -> u32) -> u32 {
        let result = rust_generic_frame::<T>(callback);
        std::hint::black_box(result + 1)
    }
}

#[unsafe(no_mangle)]
#[inline(never)]
pub extern "C" fn rust_mixed_entry(callback: extern "C" fn() -> u32) -> u32 {
    use compression_pipeline::*;
    black_box(rust_outer_frame::<(
        ApplicationRequestContext,
        CallerOwnedCompressionBuffer,
        SharedAllocatorConfiguration,
        PanicRecoveryConfiguration,
        CallbackExecutionContext,
        PerThreadRuntimeInitializationState,
        CrossLanguageOwnershipConfiguration,
    )>(callback))
}

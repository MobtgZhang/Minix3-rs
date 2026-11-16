//! Kernel-side GPU driver framework.
//!
//! This module provides a trait-based abstraction for graphics output so
//! that multiple GPU drivers (virtio-gpu, VBE, DRM/KMS, QXL, …) can be
//! registered and the first usable one takes over console output.
//!
//! The x86_64 path keeps using the UEFI-provided linear framebuffer via
//! `fbcon`. Non-x86 architectures often have a Blt-only UEFI GOP (no
//! linear FB), so a kernel-side driver is required to draw anything on
//! screen.

#![allow(static_mut_refs)]

use alloc::boxed::Box;

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// GPU driver errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuError {
    NoDevice,
    InitFailed,
    NoMemory,
    InvalidMode,
    Unsupported,
}

/// Result type for GPU operations.
pub type GpuResult<T> = Result<T, GpuError>;

// ---------------------------------------------------------------------------
// Trait
// ---------------------------------------------------------------------------

/// Trait implemented by every GPU driver.
///
/// Drivers are expected to be `Send` so the static `CURRENT_GPU` can hold
/// a `Box<dyn GpuDriver + Send>`.
pub trait GpuDriver: Send {
    /// Human-readable driver name (for boot log).
    fn name(&self) -> &'static str;

    /// Initialise the GPU. Must be called exactly once, after `arch::init()`
    /// and `mm::fixmap::init()`.
    fn init(&mut self) -> GpuResult<()>;

    /// Framebuffer width in pixels.
    fn width(&self) -> u32;

    /// Framebuffer height in pixels.
    fn height(&self) -> u32;

    /// Write a single character to the display.
    fn putc(&mut self, b: u8);

    /// Write a byte slice to the display.
    fn write_bytes(&mut self, buf: &[u8]);

    /// Flush any pending framebuffer updates to the scanout.
    fn flush(&mut self);

    /// Clear the screen to black.
    fn clear_screen(&mut self);

    /// True once `init()` has succeeded and the display is usable.
    fn available(&self) -> bool;
}

// ---------------------------------------------------------------------------
// Global driver registry
// ---------------------------------------------------------------------------

/// The currently active GPU driver (None until successfully initialised).
static mut CURRENT_GPU: Option<Box<dyn GpuDriver + Send>> = None;

/// Register and initialise a GPU driver. Returns `Ok` on success.
pub fn register_driver(driver: Box<dyn GpuDriver + Send>) -> GpuResult<()> {
    unsafe {
        if CURRENT_GPU.is_some() {
            return Err(GpuError::Unsupported); // already have one
        }
        let mut d = driver;
        match d.init() {
            Ok(()) => {
                CURRENT_GPU = Some(d);
                common::info!(
                    "gpu: {} active",
                    CURRENT_GPU.as_ref().unwrap().name()
                );
                Ok(())
            }
            Err(e) => Err(e),
        }
    }
}

/// Write one byte to the active GPU (no-op when no driver is active).
pub fn putc(b: u8) {
    unsafe {
        if let Some(d) = CURRENT_GPU.as_mut() {
            d.putc(b);
        }
    }
}

/// Write a byte slice to the active GPU (no-op when no driver is active).
pub fn write_bytes(buf: &[u8]) {
    unsafe {
        if let Some(d) = CURRENT_GPU.as_mut() {
            d.write_bytes(buf);
        }
    }
}

/// Flush the active GPU (no-op when no driver is active).
pub fn flush() {
    unsafe {
        if let Some(d) = CURRENT_GPU.as_mut() {
            d.flush();
        }
    }
}

/// Clear the screen on the active GPU (no-op when no driver is active).
pub fn clear_screen() {
    unsafe {
        if let Some(d) = CURRENT_GPU.as_mut() {
            d.clear_screen();
        }
    }
}

/// True when a GPU driver has been successfully initialised.
pub fn available() -> bool {
    unsafe { CURRENT_GPU.is_some() && CURRENT_GPU.as_ref().unwrap().available() }
}

/// Width of the active display (0 when no driver).
pub fn width() -> u32 {
    unsafe { CURRENT_GPU.as_ref().map(|d| d.width()).unwrap_or(0) }
}

/// Height of the active display (0 when no driver).
pub fn height() -> u32 {
    unsafe { CURRENT_GPU.as_ref().map(|d| d.height()).unwrap_or(0) }
}

// ---------------------------------------------------------------------------
// Sub-modules
// ---------------------------------------------------------------------------

mod virtio;

/// Virtio-GPU driver implementation.
pub use self::virtio::VirtioGpu;

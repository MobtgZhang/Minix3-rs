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

use alloc::boxed::Box;
use spin::Mutex;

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

    fn columns(&self) -> Option<usize>;

    /// True when the console cursor sits at column 0 (current line is
    /// untouched). Drivers without a text cursor report `true`.
    fn at_line_start(&self) -> bool {
        true
    }
}

// ---------------------------------------------------------------------------
// Global driver registry
// ---------------------------------------------------------------------------

/// The currently active GPU driver (None until successfully initialised).
static CURRENT_GPU: Mutex<Option<Box<dyn GpuDriver>>> = Mutex::new(None);

fn with_gpu<R>(access: impl FnOnce(&mut Option<Box<dyn GpuDriver>>) -> R) -> R {
    let was_enabled = arch::disable_irqs();
    let result = access(&mut CURRENT_GPU.lock());
    arch::restore_irqs(was_enabled);
    result
}

/// Register and initialise a GPU driver. Returns `Ok` on success.
pub fn register_driver(mut driver: Box<dyn GpuDriver>) -> GpuResult<()> {
    if with_gpu(|slot| slot.is_some()) {
        return Err(GpuError::Unsupported);
    }
    driver.init()?;
    let name = driver.name();
    with_gpu(|slot| *slot = Some(driver));
    common::info!("gpu: {} active", name);
    Ok(())
}

/// Write one byte to the active GPU (no-op when no driver is active).
pub fn putc(b: u8) {
    with_gpu(|slot| {
        if let Some(driver) = slot {
            driver.putc(b);
        }
    });
}

/// Write a byte slice to the active GPU (no-op when no driver is active).
pub fn write_bytes(buf: &[u8]) {
    with_gpu(|slot| {
        if let Some(driver) = slot {
            driver.write_bytes(buf);
        }
    });
}

/// Write a `&str` to the active GPU (no-op when no driver is active).
pub fn write_str(s: &str) {
    write_bytes(s.as_bytes());
}

/// Flush the active GPU (no-op when no driver is active).
pub fn flush() {
    with_gpu(|slot| {
        if let Some(driver) = slot {
            driver.flush();
        }
    });
}

/// Clear the screen on the active GPU (no-op when no driver is active).
pub fn clear_screen() {
    with_gpu(|slot| {
        if let Some(driver) = slot {
            driver.clear_screen();
        }
    });
}

/// True when a GPU driver has been successfully initialised.
pub fn available() -> bool {
    with_gpu(|slot| slot.as_ref().is_some_and(|driver| driver.available()))
}

pub fn columns() -> Option<usize> {
    with_gpu(|slot| slot.as_ref().and_then(|driver| driver.columns()))
}

/// Width of the active display (0 when no driver).
pub fn width() -> u32 {
    with_gpu(|slot| slot.as_ref().map_or(0, |driver| driver.width()))
}

/// Height of the active display (0 when no driver).
pub fn height() -> u32 {
    with_gpu(|slot| slot.as_ref().map_or(0, |driver| driver.height()))
}

/// Mirror diagnostics without recursing into a driver that faulted while drawing.
pub fn try_log(prefix: Option<&str>, text: &str) {
    let was_enabled = arch::disable_irqs();
    if let Some(mut slot) = CURRENT_GPU.try_lock() {
        if let Some(driver) = slot.as_mut() {
            if let Some(prefix) = prefix {
                if !driver.at_line_start() {
                    driver.write_bytes(b"\n");
                }
                driver.write_bytes(prefix.as_bytes());
                driver.write_bytes(b": ");
            }
            driver.write_bytes(text.as_bytes());
            if prefix.is_some() {
                driver.write_bytes(b"\n");
            }
        }
    }
    arch::restore_irqs(was_enabled);
}

// ---------------------------------------------------------------------------
// Sub-modules
// ---------------------------------------------------------------------------

mod virtio;
mod console;

/// Virtio-GPU driver implementation.
pub use self::virtio::VirtioGpu;

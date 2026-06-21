//! Minimal `log`-like facade used by Minix3-Rust.
//!
//! This intentionally does **not** depend on the external `log` crate.
//! Instead we provide our own `info!`, `warn!`, `error!` macros that
//! forward to a sink registered at startup.

/// A logging sink. The kernel provides [`KernelSink`]; user code may
/// install its own implementation.
pub trait Sink: Sync + Send {
    fn write(&self, level: Level, msg: &str);
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum Level { Error = 0, Warn = 1, Info = 2, Debug = 3, Trace = 4 }

/// Compile-time maximum level. Anything above is compiled out.
pub const MAX_LEVEL: Level = Level::Info;

impl Level {
    pub const fn as_str(self) -> &'static str {
        match self {
            Level::Error => "ERROR",
            Level::Warn  => "WARN ",
            Level::Info  => "INFO ",
            Level::Debug => "DEBUG",
            Level::Trace => "TRACE",
        }
    }
}

use core::sync::atomic::{AtomicPtr, Ordering};

/// Pointer to the data half of the trait object.
static SINK_DATA: AtomicPtr<()> = AtomicPtr::new(core::ptr::null_mut());
/// Pointer to the vtable half of the trait object.
static SINK_VTABLE: AtomicPtr<()> = AtomicPtr::new(core::ptr::null_mut());

/// Install a process-wide sink. The pointer must remain valid for the
/// lifetime of the program.
pub fn set_sink(sink: &'static dyn Sink) {
    let ptr = sink as *const dyn Sink;
    // Trait object pointer layout on stable Rust: (data, vtable).
    let (data, vtable): (*const (), *const ()) =
        unsafe { core::mem::transmute(ptr) };
    SINK_DATA.store(data as *mut (), Ordering::Release);
    SINK_VTABLE.store(vtable as *mut (), Ordering::Release);
}

#[doc(hidden)]
#[inline(always)]
pub fn with_sink<F: FnOnce(&dyn Sink)>(f: F) {
    let data = SINK_DATA.load(Ordering::Acquire);
    let vtable = SINK_VTABLE.load(Ordering::Acquire);
    if data.is_null() || vtable.is_null() {
        return;
    }
    // SAFETY: caller of `set_sink` promised the pointer stays valid.
    let raw: *const dyn Sink =
        unsafe { core::mem::transmute((data, vtable)) };
    let sink: &dyn Sink = unsafe { &*raw };
    f(sink);
}

#[macro_export]
macro_rules! __minix_log {
    ($lvl:expr, $($arg:tt)+) => {{
        let lvl: $crate::log::Level = $lvl;
        if lvl as u32 <= $crate::log::MAX_LEVEL as u32 {
            $crate::log::with_sink(|s| {
                s.write(lvl, core::format_args!($($arg)+).as_str().unwrap_or(""));
            });
        }
    }};
}

#[macro_export]
macro_rules! info  { ($($arg:tt)+) => { $crate::__minix_log!($crate::log::Level::Info,  $($arg)+) } }
#[macro_export]
macro_rules! warn  { ($($arg:tt)+) => { $crate::__minix_log!($crate::log::Level::Warn,  $($arg)+) } }
#[macro_export]
macro_rules! error { ($($arg:tt)+) => { $crate::__minix_log!($crate::log::Level::Error, $($arg)+) } }
#[macro_export]
macro_rules! debug { ($($arg:tt)+) => { $crate::__minix_log!($crate::log::Level::Debug, $($arg)+) } }
#[macro_export]
macro_rules! trace { ($($arg:tt)+) => { $crate::__minix_log!($crate::log::Level::Trace, $($arg)+) } }

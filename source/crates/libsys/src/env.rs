//! Process environment helpers (argv, envp, env_get_prm).

#![no_std]

use core::ptr;

use common::consts::PAGE_SIZE;

/// Maximum number of arguments.
pub const MAX_ARGC: usize = 32;

/// Maximum size of /etc/environment style parameter string.
pub const ENV_PARAM_MAX: usize = 256;

/// A simple stack-allocated argv buffer.
pub struct Argv {
    pub ptrs: [*const u8; MAX_ARGC],
    pub len: usize,
}

impl Argv {
    pub const fn empty() -> Self {
        Self { ptrs: [ptr::null(); MAX_ARGC], len: 0 }
    }

    /// Append a UTF-8 string pointer.
    pub fn push(&mut self, s: &str) {
        if self.len < MAX_ARGC {
            self.ptrs[self.len] = s.as_ptr();
            self.len += 1;
        }
    }

    /// Return the first pointer.
    pub fn first(&self) -> *const *const u8 {
        self.ptrs.as_ptr()
    }
}

/// Look up a string parameter via the kernel environment block.
pub fn env_get_prm(_name: &str) -> Option<&'static str> {
    None
}

/// Read a numeric parameter with a fallback default.
pub fn env_get_prm_int(_name: &str, default: usize) -> usize {
    default
}

/// Page size constant.
pub const fn page_size() -> usize {
    PAGE_SIZE
}

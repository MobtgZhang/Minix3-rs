//! Seccomp implementation with enforcement.
//!
//! This module provides the seccomp filter with actual enforcement
//! capabilities integrated into the system call path.



use alloc::vec::Vec;
use spin::Mutex;
use common::error::Error;

// ─── Seccomp (System Call Filtering) ──────────────────────────────────────

/// Seccomp mode
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SeccompMode {
    Disabled,
    Strict,
    Filter,
}

/// Seccomp filter action
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SeccompAction {
    Kill,
    Trap,
    Errno(u32),
    Trace,
    Allow,
}

/// Seccomp filter rule
#[derive(Debug, Clone)]
pub struct SeccompRule {
    pub syscall_nr: i32,
    pub action: SeccompAction,
    pub args: Option<[SeccompArgConstraint; 6]>,
}

/// Seccomp argument constraint
#[derive(Debug, Clone, Copy)]
pub enum SeccompArgConstraint {
    Equal(u64),
    NotEqual(u64),
    LessThan(u64),
    GreaterThan(u64),
    MaskedEqual(u64, u64),
}

/// Seccomp filter with enforcement capability
pub struct SeccompFilter {
    rules: Vec<SeccompRule>,
    default_action: SeccompAction,
}

impl SeccompFilter {
    /// Create a new seccomp filter
    pub fn new(default_action: SeccompAction) -> Self {
        Self {
            rules: Vec::new(),
            default_action,
        }
    }

    /// Create a filter that kills on any non-allowed syscall
    pub fn strict() -> Self {
        Self::new(SeccompAction::Kill)
    }

    /// Create a filter that returns errno on non-allowed syscalls
    pub fn with_errno(errno: u32) -> Self {
        Self::new(SeccompAction::Errno(errno))
    }

    /// Add a rule to the filter
    pub fn add_rule(&mut self, rule: SeccompRule) {
        self.rules.push(rule);
    }

    /// Add a rule allowing a specific syscall
    pub fn allow_syscall(&mut self, syscall_nr: i32) {
        self.rules.push(SeccompRule {
            syscall_nr,
            action: SeccompAction::Allow,
            args: None,
        });
    }

    /// Add a rule denying a specific syscall
    pub fn deny_syscall(&mut self, syscall_nr: i32) {
        self.rules.push(SeccompRule {
            syscall_nr,
            action: SeccompAction::Errno(1),
            args: None,
        });
    }

    /// Check what action to take for a syscall
    pub fn check(&self, syscall_nr: i32, args: &[u64; 6]) -> SeccompAction {
        for rule in &self.rules {
            if rule.syscall_nr == syscall_nr {
                if let Some(ref constraints) = rule.args {
                    let mut matches = true;
                    for (i, constraint) in constraints.iter().enumerate() {
                        if !self.check_constraint(constraint, args[i]) {
                            matches = false;
                            break;
                        }
                    }
                    if matches {
                        return rule.action.clone();
                    }
                } else {
                    return rule.action.clone();
                }
            }
        }
        self.default_action.clone()
    }

    fn check_constraint(&self, constraint: &SeccompArgConstraint, arg: u64) -> bool {
        match *constraint {
            SeccompArgConstraint::Equal(val) => arg == val,
            SeccompArgConstraint::NotEqual(val) => arg != val,
            SeccompArgConstraint::LessThan(val) => arg < val,
            SeccompArgConstraint::GreaterThan(val) => arg > val,
            SeccompArgConstraint::MaskedEqual(mask, val) => (arg & mask) == val,
        }
    }

    /// Enforce the filter - call this from syscall path
    pub fn enforce(&self, syscall_nr: i32, args: &[u64; 6]) -> Result<bool, Error> {
        match self.check(syscall_nr, args) {
            SeccompAction::Allow => Ok(true),
            SeccompAction::Kill => {
                common::error!("seccomp: killing process for disallowed syscall {}", syscall_nr);
                Err(Error::Perm)
            }
            SeccompAction::Trap => {
                common::debug!("seccomp: trap for syscall {}", syscall_nr);
                Err(Error::Perm)
            }
            SeccompAction::Errno(_code) => {
                common::debug!("seccomp: returning errno for syscall {}", syscall_nr);
                Ok(false)
            }
            SeccompAction::Trace => {
                common::debug!("seccomp: trace for syscall {}", syscall_nr);
                Ok(true)
            }
        }
    }
}

impl Default for SeccompFilter {
    fn default() -> Self {
        Self::new(SeccompAction::Allow)
    }
}

impl core::fmt::Debug for SeccompFilter {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SeccompFilter")
            .field("rules_count", &self.rules.len())
            .field("default_action", &self.default_action)
            .finish()
    }
}

// ─── Seccomp Management ─────────────────────────────────────────────────────

static SECCOMP_FILTER: Mutex<Option<SeccompFilter>> = Mutex::new(None);

/// Initialize seccomp with default filter
pub fn init() {
    common::info!("seccomp: filter mechanism initialized");
}

/// Set the global seccomp filter
pub fn set_filter(filter: SeccompFilter) {
    let mut global = SECCOMP_FILTER.lock();
    *global = Some(filter);
    common::info!("seccomp: filter installed");
}

/// Get the current filter
pub fn get_filter() -> Option<spin::MutexGuard<'static, Option<SeccompFilter>>> {
    Some(SECCOMP_FILTER.lock())
}

/// Check a syscall against the filter
pub fn check_syscall(syscall_nr: i32, args: &[u64; 6]) -> Option<SeccompAction> {
    let guard = SECCOMP_FILTER.lock();
    guard.as_ref().map(|f| f.check(syscall_nr, args))
}

/// Enforce seccomp filter on a syscall
pub fn enforce_syscall(syscall_nr: i32, args: &[u64; 6]) -> Result<bool, Error> {
    let guard = SECCOMP_FILTER.lock();
    if let Some(ref filter) = *guard {
        filter.enforce(syscall_nr, args)
    } else {
        Ok(true)
    }
}

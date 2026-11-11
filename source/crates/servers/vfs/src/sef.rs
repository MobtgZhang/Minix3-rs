//! SEF (Self-Healing Framework) implementation for VFS.
//!
//! This module implements the SEF framework used in Minix3 for service lifecycle
//! management, including initialization, restart, and signal handling.

use common::error::Error;

/// SEF initialization type
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InitType {
    /// Fresh initialization
    Fresh,
    /// Restart from checkpoint
    Restart,
}

/// SEF callback trait for server implementations
pub trait SefCallbacks {
    /// Called during fresh initialization
    fn init_fresh(&mut self) -> Result<(), Error>;

    /// Called during restart from checkpoint
    fn init_restart(&mut self) -> Result<(), Error>;

    /// Called when a signal is received
    fn signal_handler(&mut self, _signo: u32) {
        // Default: ignore signals
    }
}

/// SEF server state
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SefState {
    /// Server is initializing
    Initializing,
    /// Server is running
    Running,
    /// Server is restarting
    Restarting,
    /// Server is shutting down
    ShuttingDown,
    /// Server has exited
    Exited,
}

/// SEF server instance
pub struct SefServer {
    /// Current state
    state: spin::Mutex<SefState>,
    /// Signal callback
    signal_callback: Option<fn(u32)>,
}

impl SefServer {
    /// Create a new SEF server
    pub const fn new() -> Self {
        Self {
            state: spin::Mutex::new(SefState::Initializing),
            signal_callback: None,
        }
    }

    /// Initialize the server
    pub fn init(&self) -> Result<(), Error> {
        let mut state = self.state.lock();
        if *state != SefState::Initializing {
            return Err(Error::Inval);
        }

        common::info!("vfs: SEF initializing...");
        
        *state = SefState::Running;
        
        common::info!("vfs: SEF initialized, state=Running");
        Ok(())
    }

    /// Handle a signal
    pub fn handle_signal(&self, signo: u32) {
        let state = *self.state.lock();
        
        match signo {
            // Termination signal
            15 => {
                // SIGTERM - graceful shutdown
                common::info!("vfs: received SIGTERM, shutting down...");
                *self.state.lock() = SefState::ShuttingDown;
            }
            // Other signals
            _ => {
                common::debug!("vfs: received signal {}", signo);
                if let Some(cb) = self.signal_callback {
                    cb(signo);
                }
            }
        }
    }

    /// Get current state
    pub fn state(&self) -> SefState {
        *self.state.lock()
    }

    /// Check if server is running
    pub fn is_running(&self) -> bool {
        *self.state.lock() == SefState::Running
    }

    /// Check if server should shutdown
    pub fn should_shutdown(&self) -> bool {
        let state = *self.state.lock();
        state == SefState::ShuttingDown || state == SefState::Exited
    }

    /// Shutdown the server
    pub fn shutdown(&self) {
        *self.state.lock() = SefState::ShuttingDown;
        common::info!("vfs: SEF shutdown initiated");
    }

    /// Mark server as exited
    pub fn exit(&self) {
        *self.state.lock() = SefState::Exited;
        common::info!("vfs: SEF exited");
    }
}

impl Default for SefServer {
    fn default() -> Self {
        Self::new()
    }
}

/// Global SEF server instance
static SEF_SERVER: SefServer = SefServer::new();

/// Initialize SEF
pub fn init() {
    common::info!("vfs: SEF framework initialized");
}

/// Get the global SEF server
pub fn server() -> &'static SefServer {
    &SEF_SERVER
}

/// Check if server should shutdown
pub fn should_shutdown() -> bool {
    SEF_SERVER.should_shutdown()
}

/// Handle a signal
pub fn handle_signal(signo: u32) {
    SEF_SERVER.handle_signal(signo)
}

/// Shutdown the server
pub fn shutdown() {
    SEF_SERVER.shutdown()
}

// ============================================================================
// SEF-style server loop helpers
// ============================================================================

/// Process a message using SEF callbacks
pub fn process_message(msg_type: u32) -> bool {
    match msg_type {
        // SIGTERM = 15
        15 => {
            SEF_SERVER.handle_signal(15);
            true
        }
        _ => false,
    }
}

/// Run the main server loop
pub fn run_server() {
    common::info!("vfs: starting main server loop");

    // Initialize
    if let Err(e) = SEF_SERVER.init() {
        common::error!("vfs: failed to initialize: {:?}", e);
        return;
    }

    // Main loop
    loop {
        if SEF_SERVER.should_shutdown() {
            common::info!("vfs: shutting down");
            break;
        }

        // In a full implementation, this would:
        // 1. Receive a message using IPC
        // 2. Dispatch to appropriate handler
        // 3. Send reply
        
        // For now, just yield to prevent busy spinning
        #[cfg(feature = "std")]
        {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }

    SEF_SERVER.exit();
    common::info!("vfs: server loop ended");
}

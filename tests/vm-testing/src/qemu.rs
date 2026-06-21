//! QEMU interaction helpers for VM testing
//!
//! Provides utilities for launching and interacting with QEMU
//! during integration testing.

use crate::{VmError, VmResult};

/// QEMU configuration for kernel testing
#[derive(Debug, Clone)]
pub struct QemuConfig {
    /// Path to QEMU binary
    pub qemu_path: String,
    /// Path to kernel binary
    pub kernel_path: String,
    /// Additional QEMU arguments
    pub extra_args: Vec<String>,
    /// Enable serial console
    pub serial: bool,
    /// Serial output file (for capturing)
    pub serial_output: Option<String>,
    /// Enable display (none for headless)
    pub display: DisplayMode,
    /// Memory size in MB
    pub memory_mb: u32,
    /// Number of CPUs
    pub cpus: u32,
    /// Enable KVM acceleration
    pub kvm: bool,
    /// GDB port (None to disable)
    pub gdb_port: Option<u16>,
}

impl Default for QemuConfig {
    fn default() -> Self {
        Self {
            qemu_path: "qemu-system-x86_64".to_string(),
            kernel_path: String::new(),
            extra_args: Vec::new(),
            serial: true,
            serial_output: None,
            display: DisplayMode::None,
            memory_mb: 256,
            cpus: 1,
            kvm: true,
            gdb_port: None,
        }
    }
}

/// Display mode for QEMU
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayMode {
    /// No display (headless)
    None,
    /// SDL window
    Sdl,
    /// GTK window
    Gtk,
    /// VNC display
    Vnc,
}

impl DisplayMode {
    fn to_arg(&self) -> &'static str {
        match self {
            DisplayMode::None => "none",
            DisplayMode::Sdl => "sdl",
            DisplayMode::Gtk => "gtk",
            DisplayMode::Vnc => "vnc",
        }
    }
}

/// QEMU process handle
pub struct QemuProcess {
    /// Process ID
    pub pid: u32,
    /// Serial output (if captured)
    pub serial_output: Vec<u8>,
}

impl QemuProcess {
    /// Check if the process is still running
    pub fn is_running(&self) -> bool {
        // In actual implementation, this would check the process state
        // For now, we return true as a placeholder
        true
    }

    /// Get the serial output as a string
    pub fn serial_string(&self) -> &str {
        // This would need proper UTF-8 handling
        unsafe {
            core::str::from_utf8_unchecked(&self.serial_output)
        }
    }

    /// Check if serial output contains a substring
    pub fn serial_contains(&self, needle: &str) -> bool {
        self.serial_string().contains(needle)
    }
}

/// QEMU launcher
pub struct QemuLauncher {
    config: QemuConfig,
}

impl QemuLauncher {
    /// Create a new QEMU launcher with default config
    pub fn new() -> Self {
        Self {
            config: QemuConfig::default(),
        }
    }

    /// Create a new launcher with the given config
    pub fn with_config(config: QemuConfig) -> Self {
        Self { config }
    }

    /// Set the kernel path
    pub fn kernel(mut self, path: &str) -> Self {
        self.config.kernel_path = path.to_string();
        self
    }

    /// Set QEMU binary path
    pub fn qemu_path(mut self, path: &str) -> Self {
        self.config.qemu_path = path.to_string();
        self
    }

    /// Enable KVM
    pub fn with_kvm(mut self, enable: bool) -> Self {
        self.config.kvm = enable;
        self
    }

    /// Set memory size
    pub fn memory(mut self, mb: u32) -> Self {
        self.config.memory_mb = mb;
        self
    }

    /// Set number of CPUs
    pub fn cpus(mut self, num: u32) -> Self {
        self.config.cpus = num;
        self
    }

    /// Enable GDB stub on the given port
    pub fn with_gdb(mut self, port: u16) -> Self {
        self.config.gdb_port = Some(port);
        self
    }

    /// Set display mode
    pub fn display(mut self, mode: DisplayMode) -> Self {
        self.config.display = mode;
        self
    }

    /// Add extra arguments
    pub fn arg(mut self, arg: &str) -> Self {
        self.config.extra_args.push(arg.to_string());
        self
    }

    /// Build the QEMU command line
    pub fn build_command(&self) -> Vec<String> {
        let mut cmd = Vec::new();

        cmd.push(self.config.qemu_path.clone());
        cmd.push("-kernel".to_string());
        cmd.push(self.config.kernel_path.clone());
        cmd.push("-m".to_string());
        cmd.push(format!("{}", self.config.memory_mb));
        cmd.push("-smp".to_string());
        cmd.push(format!("{}", self.config.cpus));

        // Display mode
        cmd.push("-display".to_string());
        cmd.push(self.config.display.to_arg().to_string());

        // Serial configuration
        if self.config.serial {
            cmd.push("-serial".to_string());
            if let Some(ref output) = self.config.serial_output {
                cmd.push(format!("file:{}", output));
            } else {
                cmd.push("stdio".to_string());
            }
        }

        // KVM
        if self.config.kvm {
            cmd.push("-enable-kvm".to_string());
        }

        // GDB stub
        if let Some(port) = self.config.gdb_port {
            cmd.push("-gdb".to_string());
            cmd.push(format!("tcp::{}", port));
            cmd.push("-S".to_string()); // Wait for GDB
        }

        // Extra arguments
        cmd.extend(self.config.extra_args.clone());

        cmd
    }

    /// Launch QEMU and return a handle to the process
    pub fn launch(&self) -> VmResult<QemuProcess> {
        if self.config.kernel_path.is_empty() {
            return Err(VmError::QemuError);
        }

        // In a full implementation, this would spawn the process
        // For now, we return a placeholder
        Ok(QemuProcess {
            pid: 0,
            serial_output: Vec::new(),
        })
    }
}

impl Default for QemuLauncher {
    fn default() -> Self {
        Self::new()
    }
}

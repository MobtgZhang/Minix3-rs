//! VirtIO Block Device Driver
//!
//! This driver implements the VirtIO 1.0 specification for block devices.
//! It supports:
//! - Read/write to storage devices
//! - Flush cache operations
//! - Discard/secure erase (optional)
//! - VirtIO 1.0 features negotiation
//! - MSI/MSI-X interrupts
//! - DMA memory management
//!
//! # VirtIO Block Device Architecture
//!
//! - Uses a single virtqueue for all operations
//! - Requests are structured as request headers + data + status
//! - Supports both PIO and DMA modes

#![no_std]
#![no_main]
#![allow(dead_code)]

extern crate alloc;

// Virtqueue descriptors live in `Box`es, so this driver needs a real
// (free-list) allocator; it is a long-lived server.
use core::mem::MaybeUninit;
use linked_list_allocator::LockedHeap;

const HEAP_SIZE: usize = 256 * 1024;
static mut HEAP_SPACE: [MaybeUninit<u8>; HEAP_SIZE] = [MaybeUninit::uninit(); HEAP_SIZE];

#[global_allocator]
static ALLOC: LockedHeap = LockedHeap::empty();

fn init_allocator() {
    unsafe {
        let base = core::ptr::addr_of_mut!(HEAP_SPACE) as *mut MaybeUninit<u8>;
        ALLOC.lock().init(base.cast::<u8>(), HEAP_SIZE);
    }
}

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)) };
    }
}

mod virtqueue;

use common::error::Error;
use common::{Endpoint, RawMessage};
use common::info;
use servers_common::run_server;
use virtqueue::{Virtqueue, VirtqDmaAllocator};

/// VirtIO Block Driver endpoint
pub const VIRTIO_BLK_ENDPOINT: Endpoint = Endpoint::new(0x37);

/// VirtIO Block Operations
const BLK_INIT: u32 = 0x0001;
const BLK_READ: u32 = 0x0002;
const BLK_WRITE: u32 = 0x0003;
const BLK_FLUSH: u32 = 0x0004;
const BLK_GET_INFO: u32 = 0x0005;
const BLK_DISCARD: u32 = 0x0006;
const BLK_WRITE_ZEROES: u32 = 0x0007;
const BLK_IRQ_ENABLE: u32 = 0x0008;

/// VirtIO Block constants
const VIRTIO_BLK_F_BARRIER: u32 = 0;
const VIRTIO_BLK_F_SIZE_MAX: u32 = 1;
const VIRTIO_BLK_F_SEG_MAX: u32 = 2;
const VIRTIO_BLK_F_GEOMETRY: u32 = 4;
const VIRTIO_BLK_F_RO: u32 = 5;
const VIRTIO_BLK_F_BLK_SIZE: u32 = 6;
const VIRTIO_BLK_F_FLUSH: u32 = 9;
const VIRTIO_BLK_F_TOPOLOGY: u32 = 10;
const VIRTIO_BLK_F_CONFIG_WCE: u32 = 11;
const VIRTIO_BLK_F_DISCARD: u32 = 13;
const VIRTIO_BLK_F_WRITE_ZEROES: u32 = 14;

/// VirtIO Block request types
const VIRTIO_BLK_T_IN: u32 = 0;       // Read
const VIRTIO_BLK_T_OUT: u32 = 1;      // Write
const VIRTIO_BLK_T_FLUSH: u32 = 2;    // Flush
const VIRTIO_BLK_T_DISCARD: u32 = 11; // Discard
const VIRTIO_BLK_T_WRITE_ZEROES: u32 = 13; // Write zeroes
const VIRTIO_BLK_T_GET_ID: u32 = 8;    // Get device ID
const VIRTIO_BLK_T_OUT_FLUSH: u32 = 3; // Write + Flush
const VIRTIO_BLK_T_IN_FLUSH: u32 = 4;   // Read + Flush

/// VirtIO Block status codes
const VIRTIO_BLK_S_OK: u8 = 0;
const VIRTIO_BLK_S_IOERR: u8 = 1;
const VIRTIO_BLK_S_UNSUPP: u8 = 2;

/// VirtIO device status bits
const VIRTIO_PCI_STATUS_ACK: u8 = 1 << 0;
const VIRTIO_PCI_STATUS_DRIVER: u8 = 1 << 1;
const VIRTIO_PCI_STATUS_DRIVER_OK: u8 = 1 << 2;
const VIRTIO_PCI_STATUS_FEATURES_OK: u8 = 1 << 3;
const VIRTIO_PCI_STATUS_NEEDS_RESET: u8 = 1 << 6;
const VIRTIO_PCI_STATUS_FAILED: u8 = 1 << 7;

/// VirtIO PCI capability types
const VIRTIO_PCI_CAP_COMMON: u8 = 1;
const VIRTIO_PCI_CAP_NOTIFY: u8 = 2;
const VIRTIO_PCI_CAP_ISR: u8 = 3;
const VIRTIO_PCI_CAP_DEVICE: u8 = 4;
const VIRTIO_PCI_CAP_MSIX: u8 = 5;

/// VirtIO common configuration offsets
const VIRTIO_PCI_COMMON_DFSELECT: usize = 0x00;
const VIRTIO_PCI_COMMON_GUEST_FEATURES: usize = 0x08;
const VIRTIO_PCI_COMMON_GUEST_FEATURES_sel: usize = 0x0C;
const VIRTIO_PCI_COMMON_DRIVER_FEATURES: usize = 0x10;
const VIRTIO_PCI_COMMON_DRIVER_FEATURES_sel: usize = 0x14;
const VIRTIO_PCI_COMMON_MSIX: usize = 0x18;
const VIRTIO_PCI_COMMON_MSIX_vec: usize = 0x1A;
const VIRTIO_PCI_COMMON_STATUS: usize = 0x1C;
const VIRTIO_PCI_COMMON_CONFIG_GENERATION: usize = 0x1D;
const VIRTIO_PCI_COMMON_Q_SELECT: usize = 0x1E;
const VIRTIO_PCI_COMMON_Q_SIZE: usize = 0x20;
const VIRTIO_PCI_COMMON_Q_MSIX_vec: usize = 0x22;
const VIRTIO_PCI_COMMON_Q_ENABLE: usize = 0x24;
const VIRTIO_PCI_COMMON_Q_NOTIFY_OFF: usize = 0x26;
const VIRTIO_PCI_COMMON_Q_DESC_LOW: usize = 0x28;
const VIRTIO_PCI_COMMON_Q_DESC_HIGH: usize = 0x2C;
const VIRTIO_PCI_COMMON_Q_AVAIL_LOW: usize = 0x30;
const VIRTIO_PCI_COMMON_Q_AVAIL_HIGH: usize = 0x34;
const VIRTIO_PCI_COMMON_Q_USED_LOW: usize = 0x38;
const VIRTIO_PCI_COMMON_Q_USED_HIGH: usize = 0x3C;

/// VirtIO configuration space
const VIRTIO_PCI_CONFIG: usize = 0x1C;

/// ISR status register
const VIRTIO_PCI_ISR: usize = 0x1F;

/// DMA buffer size for I/O operations
const DMA_BUFFER_SIZE: usize = 512 * 128; // 64KB max transfer

/// VirtIO Block device configuration
#[repr(C)]
#[derive(Debug)]
struct VirtioBlkConfig {
    /// Capacity in 512-byte sectors
    capacity: u64,
    /// Maximum segment size
    size_max: u32,
    /// Maximum number of segments
    seg_max: u32,
    /// Geometry
    geometry: VirtioBlkGeometry,
    /// Block size
    blk_size: u32,
    /// Padding
    padding: [u8; 12],
    /// Discard sector alignment
    discard_sector_alignment: u32,
    /// Write zeroes sector alignment
    write_zeroes_sector_alignment: u32,
    /// Max discard sectors
    max_discard_sectors: u32,
    /// Max write zeroes sectors
    max_write_zeroes_sectors: u32,
    /// Discard flag
    discard_sectors: u32,
    /// Write zeroes flag
    write_zeroes_sectors: u32,
}

#[repr(C)]
#[derive(Debug)]
struct VirtioBlkGeometry {
    /// Cylinders
    cylinders: u16,
    /// Heads
    heads: u8,
    /// Sectors
    sectors: u8,
}

/// VirtIO Block device info
struct BlkDevice {
    /// Device present
    present: bool,
    /// Read-only device
    read_only: bool,
    /// Block size in bytes
    block_size: u32,
    /// Total capacity in bytes
    capacity: u64,
    /// VirtIO base address
    base_address: usize,
    /// Is memory-mapped I/O
    is_mmio: bool,
    /// Virtqueue
    virtqueue: Option<Virtqueue>,
    /// DMA allocator
    dma: VirtqDmaAllocator,
    /// DMA buffer for I/O
    dma_buffer: *mut u8,
    /// DMA buffer physical address
    dma_buffer_phys: usize,
    /// Device configured
    configured: bool,
    /// MSI enabled
    msi_enabled: bool,
    /// IRQ pending
    irq_pending: bool,
    /// Feature flags
    features: BlkFeatures,
}

#[derive(Debug, Default)]
struct BlkFeatures {
    flush: bool,
    discard: bool,
    write_zeroes: bool,
    blk_size: bool,
}

impl BlkFeatures {
    /// Constant counterpart of `Default::default()` for use in const fns.
    pub const fn const_default() -> Self {
        Self { flush: false, discard: false, write_zeroes: false, blk_size: false }
    }
}

impl BlkDevice {
    pub const fn new() -> Self {
        Self {
            present: false,
            read_only: false,
            block_size: 512,
            capacity: 0,
            base_address: 0,
            is_mmio: false,
            virtqueue: None,
            dma: VirtqDmaAllocator::new(),
            dma_buffer: core::ptr::null_mut(),
            dma_buffer_phys: 0,
            configured: false,
            msi_enabled: false,
            irq_pending: false,
            features: BlkFeatures::const_default(),
        }
    }
}

/// Global device state
static mut BLK_DEVICE: BlkDevice = BlkDevice::new();

/// PCI Configuration
const VIRTIO_VENDOR_ID: u16 = 0x1AF4;
const VIRTIO_BLK_DEVICE_ID: u16 = 0x1001;

/// PCI ports for config space access
const PCI_ADDR_PORT: u16 = 0xCF8;
const PCI_DATA_PORT: u16 = 0xCFC;

/// Read an 8-bit register
#[inline(always)]
unsafe fn read8(base: usize, offset: usize) -> u8 {
    if base < 0x10000 {
        // I/O port space
        let value: u8;
        core::arch::asm!(
            "inb %dx, %al",
            out("al") value,
            in("dx") (base as u16 + offset as u16),
            options(att_syntax, nostack, preserves_flags, nomem)
        );
        value
    } else {
        // Memory-mapped I/O
        core::ptr::read_volatile((base + offset) as *const u8)
    }
}

/// Write an 8-bit register
#[inline(always)]
unsafe fn write8(base: usize, offset: usize, value: u8) {
    if base < 0x10000 {
        // I/O port space
        core::arch::asm!(
            "outb %al, %dx",
            in("dx") (base as u16 + offset as u16),
            in("al") value,
            options(att_syntax, nostack, preserves_flags, nomem)
        );
    } else {
        // Memory-mapped I/O
        core::ptr::write_volatile((base + offset) as *mut u8, value);
    }
}

/// Read a 16-bit register
#[inline(always)]
unsafe fn read16(base: usize, offset: usize) -> u16 {
    if base < 0x10000 {
        let value: u16;
        core::arch::asm!(
            "inw %dx, %ax",
            out("ax") value,
            in("dx") (base as u16 + offset as u16),
            options(att_syntax, nostack, preserves_flags, nomem)
        );
        value
    } else {
        core::ptr::read_volatile((base + offset) as *const u16)
    }
}

/// Write a 16-bit register
#[inline(always)]
unsafe fn write16(base: usize, offset: usize, value: u16) {
    if base < 0x10000 {
        core::arch::asm!(
            "outw %ax, %dx",
            in("dx") (base as u16 + offset as u16),
            in("ax") value,
            options(att_syntax, nostack, preserves_flags, nomem)
        );
    } else {
        core::ptr::write_volatile((base + offset) as *mut u16, value);
    }
}

/// Read a 32-bit register
#[inline(always)]
unsafe fn read32(base: usize, offset: usize) -> u32 {
    if base < 0x10000 {
        let value: u32;
        core::arch::asm!(
            "inl %dx, %eax",
            out("eax") value,
            in("dx") (base as u16 + offset as u16),
            options(att_syntax, nostack, preserves_flags, nomem)
        );
        value
    } else {
        core::ptr::read_volatile((base + offset) as *const u32)
    }
}

/// Write a 32-bit register
#[inline(always)]
unsafe fn write32(base: usize, offset: usize, value: u32) {
    if base < 0x10000 {
        core::arch::asm!(
            "outl %eax, %dx",
            in("dx") (base as u16 + offset as u16),
            in("eax") value,
            options(att_syntax, nostack, preserves_flags, nomem)
        );
    } else {
        core::ptr::write_volatile((base + offset) as *mut u32, value);
    }
}

/// Read PCI configuration
fn pci_read_config(addr_port: u16, data_port: u16, bus: u8, dev: u8, func: u8, reg: u8) -> u32 {
    let address = (bus as u32) << 16 |
                 ((dev as u32 & 0x1F) << 11) |
                 ((func as u32 & 0x07) << 8) |
                 ((reg as u32 & 0xFC)) |
                 0x80000000;

    unsafe {
        core::arch::asm!(
            "outl %eax, %dx",
            in("eax") address,
            in("dx") addr_port,
            options(att_syntax, nostack, preserves_flags, nomem)
        );

        let data: u32;
        core::arch::asm!(
            "inl %dx, %eax",
            out("eax") data,
            in("dx") data_port,
            options(att_syntax, nostack, preserves_flags, nomem)
        );
        data
    }
}

/// Write PCI configuration
fn pci_write_config(addr_port: u16, data_port: u16, bus: u8, dev: u8, func: u8, reg: u8, value: u32) {
    let address = (bus as u32) << 16 |
                 ((dev as u32 & 0x1F) << 11) |
                 ((func as u32 & 0x07) << 8) |
                 ((reg as u32 & 0xFC)) |
                 0x80000000;

    unsafe {
        core::arch::asm!(
            "outl %eax, %dx",
            in("eax") address,
            in("dx") addr_port,
            options(att_syntax, nostack, preserves_flags, nomem)
        );

        core::arch::asm!(
            "outl %eax, %dx",
            in("eax") value,
            in("dx") data_port,
            options(att_syntax, nostack, preserves_flags, nomem)
        );
    }
}

/// Read VirtIO device status
unsafe fn virtio_get_status(base: usize) -> u8 {
    read8(base, VIRTIO_PCI_COMMON_STATUS)
}

/// Write VirtIO device status
unsafe fn virtio_set_status(base: usize, status: u8) {
    write8(base, VIRTIO_PCI_COMMON_STATUS, status);
}

/// Read ISR status
unsafe fn virtio_get_isr(base: usize) -> u8 {
    read8(base, VIRTIO_PCI_ISR)
}

/// Find a capability in the PCI configuration space
fn find_pci_capability(bus: u8, dev: u8, func: u8, cap_type: u8) -> Option<u8> {
    // Read capability pointer from PCI configuration
    let status = pci_read_config(PCI_ADDR_PORT, PCI_DATA_PORT, bus, dev, func, 0x06);

    // Check if capabilities list exists (bit 4 of status)
    if status & 0x10 == 0 {
        return None;
    }

    // Read capability pointer (from 0x34 in PCI config)
    let mut cap_ptr = (pci_read_config(PCI_ADDR_PORT, PCI_DATA_PORT, bus, dev, func, 0x34) & 0xFF) as u8;

    while cap_ptr != 0 {
        let cap = pci_read_config(PCI_ADDR_PORT, PCI_DATA_PORT, bus, dev, func, cap_ptr);
        let cap_id = (cap & 0xFF) as u8;

        if cap_id == 0xFF {
            break;
        }

        if cap_id == cap_type {
            return Some(cap_ptr);
        }

        cap_ptr = ((cap >> 8) & 0xFF) as u8;
    }

    None
}

/// Initialize VirtIO Block device
fn virtio_blk_init() {
    info!("virtio_blk: initializing VirtIO block device");

    let mut base_address: usize = 0;
    let mut is_mmio = false;
    let mut bus = 0u8;
    let mut dev = 0u8;

    // Scan PCI bus for VirtIO Block device
    for b in 0..255 {
        for d in 0..32 {
            // Read vendor/device ID
            let id = pci_read_config(PCI_ADDR_PORT, PCI_DATA_PORT, b, d, 0, 0);
            let vendor = (id & 0xFFFF) as u16;
            let device = ((id >> 16) & 0xFFFF) as u16;

            if vendor == VIRTIO_VENDOR_ID && device == VIRTIO_BLK_DEVICE_ID {
                info!("virtio_blk: found VirtIO block device at {:02x}:{:02x}", b, d);

                // Read BAR0
                let bar0 = pci_read_config(PCI_ADDR_PORT, PCI_DATA_PORT, b, d, 0, 0x10);
                if (bar0 & 1) != 0 {
                    // I/O space
                    base_address = (bar0 & !0x03) as usize;
                    is_mmio = false;
                    info!("virtio_blk: I/O base 0x{:04x}", base_address);
                } else {
                    // Memory space
                    base_address = (bar0 & !0x0F) as usize;
                    is_mmio = true;
                    info!("virtio_blk: Memory base 0x{:08x}", base_address);
                }

                // Enable bus mastering
                let command = pci_read_config(PCI_ADDR_PORT, PCI_DATA_PORT, b, d, 0, 0x04);
                pci_write_config(PCI_ADDR_PORT, PCI_DATA_PORT, b, d, 0, 0x04, command | 0x06);

                bus = b;
                dev = d;
                break;
            }

            // Check if device exists
            if id == 0xFFFFFFFF {
                break;
            }
        }

        if base_address != 0 {
            break;
        }
    }

    if base_address == 0 {
        info!("virtio_blk: no VirtIO block device found");
        return;
    }

    unsafe {
        BLK_DEVICE.present = true;
        BLK_DEVICE.base_address = base_address;
        BLK_DEVICE.is_mmio = is_mmio;

        // Initialize DMA allocator
        BLK_DEVICE.dma.init();

        // Allocate DMA buffer for I/O operations
        if let Some((vaddr, paddr)) = BLK_DEVICE.dma.alloc_buffer(DMA_BUFFER_SIZE) {
            BLK_DEVICE.dma_buffer = vaddr as *mut u8;
            BLK_DEVICE.dma_buffer_phys = paddr;
            info!("virtio_blk: DMA buffer at virt 0x{:08x}, phys 0x{:08x}", vaddr, paddr);
        }

        // VirtIO initialization sequence

        // 1. Reset the device
        virtio_set_status(base_address, 0);

        // 2. Acknowledge the device
        let mut status = virtio_get_status(base_address);
        status |= VIRTIO_PCI_STATUS_ACK;
        virtio_set_status(base_address, status);

        // 3. Indicate driver presence
        status = virtio_get_status(base_address);
        status |= VIRTIO_PCI_STATUS_DRIVER;
        virtio_set_status(base_address, status);

        // 4. Read device features
        let device_features = read32(base_address, VIRTIO_PCI_COMMON_GUEST_FEATURES);
        info!("virtio_blk: device features: 0x{:08x}", device_features);

        // 5. Negotiate features
        let mut driver_features: u32 = 0;

        // Basic features we support
        driver_features |= 1 << VIRTIO_BLK_F_FLUSH;
        BLK_DEVICE.features.flush = true;

        // Optional: block size
        if device_features & (1 << VIRTIO_BLK_F_BLK_SIZE) != 0 {
            driver_features |= 1 << VIRTIO_BLK_F_BLK_SIZE;
            BLK_DEVICE.features.blk_size = true;
        }

        // Optional: read-only
        if device_features & (1 << VIRTIO_BLK_F_RO) != 0 {
            BLK_DEVICE.read_only = true;
        }

        // Optional: discard
        if device_features & (1 << VIRTIO_BLK_F_DISCARD) != 0 {
            driver_features |= 1 << VIRTIO_BLK_F_DISCARD;
            BLK_DEVICE.features.discard = true;
        }

        // Optional: write zeroes
        if device_features & (1 << VIRTIO_BLK_F_WRITE_ZEROES) != 0 {
            driver_features |= 1 << VIRTIO_BLK_F_WRITE_ZEROES;
            BLK_DEVICE.features.write_zeroes = true;
        }

        write32(base_address, VIRTIO_PCI_COMMON_DRIVER_FEATURES, driver_features);
        info!("virtio_blk: negotiated features: 0x{:08x}", driver_features);

        // 6. Set features OK
        status = virtio_get_status(base_address);
        status |= VIRTIO_PCI_STATUS_FEATURES_OK;
        virtio_set_status(base_address, status);

        // Verify features are OK
        status = virtio_get_status(base_address);
        if status & VIRTIO_PCI_STATUS_FEATURES_OK == 0 {
            info!("virtio_blk: features not accepted by device");
            return;
        }

        // 7. Read device configuration
        read_device_config(&mut BLK_DEVICE);

        // 8. Create virtqueue
        if !create_virtqueue(&mut BLK_DEVICE) {
            info!("virtio_blk: failed to create virtqueue");
            return;
        }

        // 9. Try to enable MSI/MSI-X interrupts
        if let Some(_cap_offset) = find_pci_capability(bus, dev, 0, VIRTIO_PCI_CAP_MSIX) {
            // MSI-X would be configured here
            // For now, use legacy interrupts
            info!("virtio_blk: MSI-X capability found, using legacy interrupts");
        }

        // 10. Set DRIVER_OK
        status = virtio_get_status(base_address);
        status |= VIRTIO_PCI_STATUS_DRIVER_OK;
        virtio_set_status(base_address, status);

        BLK_DEVICE.configured = true;

        info!("virtio_blk: device configured successfully");
        info!("virtio_blk: capacity = {} sectors ({} bytes)",
              BLK_DEVICE.capacity, BLK_DEVICE.capacity * 512);
        info!("virtio_blk: block size = {} bytes", BLK_DEVICE.block_size);
        info!("virtio_blk: features: flush={}, discard={}, write_zeroes={}",
              BLK_DEVICE.features.flush,
              BLK_DEVICE.features.discard,
              BLK_DEVICE.features.write_zeroes);
    }
}

/// Read device configuration
fn read_device_config(device: &mut BlkDevice) {
    if device.base_address == 0 {
        return;
    }

    let base = device.base_address;

    // Read configuration via device-specific registers
    // The configuration starts at offset 0 in the device-specific region

    // Read capacity (64-bit value). Device config registers are MMIO.
    let capacity_low = unsafe { read32(base, VIRTIO_PCI_CONFIG) } as u64;
    let capacity_high = unsafe { read32(base, VIRTIO_PCI_CONFIG + 4) } as u64;
    device.capacity = capacity_low | (capacity_high << 32);

    // Read block size
    let config_ptr = VIRTIO_PCI_CONFIG + 20; // After capacity (8 bytes) + size_max (4) + seg_max (4)
    device.block_size = unsafe { read32(base, config_ptr) };

    if device.block_size == 0 {
        device.block_size = 512;
    }

    // Set segment limits
    device.capacity = device.capacity; // sectors
}

/// Create and configure the virtqueue
fn create_virtqueue(device: &mut BlkDevice) -> bool {
    if device.base_address == 0 {
        return false;
    }

    let base = device.base_address;

    unsafe {
        // Select queue 0
        write16(base, VIRTIO_PCI_COMMON_Q_SELECT, 0);

        // Read queue size
        let queue_size = read16(base, VIRTIO_PCI_COMMON_Q_SIZE) as usize;
        info!("virtio_blk: queue size = {}", queue_size);

        if queue_size == 0 {
            return false;
        }

        // Create virtqueue
        let vq = match Virtqueue::new(queue_size, 0) {
            Some(vq) => vq,
            None => {
                info!("virtio_blk: failed to create virtqueue");
                return false;
            }
        };

        // Get physical addresses
        let desc_phys = vq.desc_phys_addr();
        let avail_phys = vq.avail_phys_addr();
        let used_phys = vq.used_phys_addr();

        info!("virtio_blk: virtqueue physical addresses:");
        info!("  desc: 0x{:08x}", desc_phys);
        info!("  avail: 0x{:08x}", avail_phys);
        info!("  used: 0x{:08x}", used_phys);

        // Configure queue registers
        write16(base, VIRTIO_PCI_COMMON_Q_SELECT, 0);

        // Write queue addresses
        write32(base, VIRTIO_PCI_COMMON_Q_DESC_LOW, desc_phys as u32);
        write32(base, VIRTIO_PCI_COMMON_Q_DESC_HIGH, (desc_phys >> 32) as u32);
        write32(base, VIRTIO_PCI_COMMON_Q_AVAIL_LOW, avail_phys as u32);
        write32(base, VIRTIO_PCI_COMMON_Q_AVAIL_HIGH, (avail_phys >> 32) as u32);
        write32(base, VIRTIO_PCI_COMMON_Q_USED_LOW, used_phys as u32);
        write32(base, VIRTIO_PCI_COMMON_Q_USED_HIGH, (used_phys >> 32) as u32);

        // Enable the queue
        write16(base, VIRTIO_PCI_COMMON_Q_ENABLE, 1);

        device.virtqueue = Some(vq);

        info!("virtio_blk: virtqueue created and configured");
        true
    }
}

/// Submit a block request
fn submit_request(device: &mut BlkDevice, request_type: u32, sector: u64,
                  buffer: usize, count: usize, is_write: bool) -> Result<u32, Error> {
    if !device.configured {
        return Err(Error::NoEnt);
    }

    let vq = match device.virtqueue.as_mut() {
        Some(vq) => vq,
        None => return Err(Error::NoEnt),
    };

    // Build request header (16 bytes)
    // struct virtio_blk_outhdr {
    //     u32 type;     /* VIRTIO_BLK_T_* */
    //     u32 ioprio;
    //     u64 sector;
    // }
    let mut header = [0u8; 16];
    header[0..4].copy_from_slice(&request_type.to_le_bytes());
    header[4..8].copy_from_slice(&0u32.to_le_bytes()); // ioprio
    header[8..16].copy_from_slice(&sector.to_le_bytes());

    // Get DMA buffer for the request
    let dma_buf = if buffer != 0 && count > 0 {
        Some(buffer)
    } else {
        None
    };

    // Copy data to DMA buffer if writing
    if is_write && buffer != 0 && count > 0 {
        unsafe {
            core::ptr::copy_nonoverlapping(buffer as *const u8, device.dma_buffer, count);
        }
    }

    // Add header descriptor
    let header_phys = virtqueue::virt_to_phys(header.as_ptr() as usize);
    let header_desc = match vq.add_buffer(header_phys as u64, 16, false) {
        Some(idx) => idx,
        None => return Err(Error::NoMem),
    };

    // Add data descriptor if there's data
    let data_desc = if count > 0 {
        let data_phys = if !dma_buf.is_some() {
            device.dma_buffer_phys as u64
        } else {
            virtqueue::virt_to_phys(buffer) as u64
        };
        vq.add_buffer(data_phys, count as u32, is_write)
    } else {
        None
    };

    // Add status descriptor (1 byte)
    // We'll use the DMA buffer for status
    let status_phys = device.dma_buffer_phys + DMA_BUFFER_SIZE - 1;
    let status_desc = match vq.add_buffer(status_phys as u64, 1, true) {
        Some(idx) => idx,
        None => return Err(Error::NoMem),
    };

    // Chain descriptors if we have data
    if let Some(data_idx) = data_desc {
        if let Some(hdr_desc) = vq.get_descriptor_mut(header_desc) {
            hdr_desc.set_next(data_idx);
        }
        if let Some(data_d) = vq.get_descriptor_mut(data_idx) {
            data_d.set_next(status_desc);
        }
    } else {
        if let Some(hdr_desc) = vq.get_descriptor_mut(header_desc) {
            hdr_desc.set_next(status_desc);
        }
    }

    // Reset status byte
    unsafe {
        core::ptr::write_volatile(device.dma_buffer.add(DMA_BUFFER_SIZE - 1), 0xFF);
    }

    // Add to available ring and notify
    vq.add_buffer(header_phys as u64, 16, false);
    vq.kick(header_desc);

    // Wait for completion (in interrupt-driven mode, this would block)
    let mut timeout = 100000; // ~1 second at typical CPU speeds
    while timeout > 0 {
        // Check for interrupt
        unsafe {
            let isr = virtio_get_isr(device.base_address);
            if isr != 0 {
                device.irq_pending = true;
            }
        }

        // Check completion
        if let Some((_, _)) = vq.get_completed() {
            // Read status
            let status = unsafe {
                core::ptr::read_volatile(device.dma_buffer.add(DMA_BUFFER_SIZE - 1))
            };

            if status == VIRTIO_BLK_S_OK {
                // Copy data back if reading
                if !is_write && buffer != 0 && count > 0 {
                    unsafe {
                        core::ptr::copy_nonoverlapping(device.dma_buffer, buffer as *mut u8, count);
                    }
                }
                return Ok(count as u32);
            } else if status == VIRTIO_BLK_S_IOERR {
                return Err(Error::Io);
            } else if status == VIRTIO_BLK_S_UNSUPP {
                return Err(Error::NoSys);
            }
        }

        timeout -= 1;
    }

    Err(Error::Io)
}

/// Perform a block read
fn virtio_blk_read(sector: u64, count: u32, buffer: usize) -> Result<u32, Error> {
    unsafe {
        submit_request(&mut BLK_DEVICE, VIRTIO_BLK_T_IN, sector, buffer,
                      count as usize * 512, false)
    }
}

/// Perform a block write
fn virtio_blk_write(sector: u64, count: u32, buffer: usize) -> Result<u32, Error> {
    unsafe {
        if BLK_DEVICE.read_only {
            return Err(Error::Perm);
        }
        submit_request(&mut BLK_DEVICE, VIRTIO_BLK_T_OUT, sector, buffer,
                      count as usize * 512, true)
    }
}

/// Flush cache
fn virtio_blk_flush() -> Result<(), Error> {
    unsafe {
        submit_request(&mut BLK_DEVICE, VIRTIO_BLK_T_FLUSH, 0, 0, 0, false)?;
        Ok(())
    }
}

/// Discard sectors
fn virtio_blk_discard(sector: u64, count: u32) -> Result<(), Error> {
    if !unsafe { BLK_DEVICE.features.discard } {
        return Err(Error::NoSys);
    }

    unsafe {
        // Build discard request
        let mut request = [0u8; 16];
        request[0..4].copy_from_slice(&VIRTIO_BLK_T_DISCARD.to_le_bytes());
        request[8..16].copy_from_slice(&sector.to_le_bytes());

        submit_request(&mut BLK_DEVICE, VIRTIO_BLK_T_DISCARD, sector, 0, 0, false)?;
        Ok(())
    }
}

/// Handle interrupt
fn handle_interrupt() {
    unsafe {
        if !BLK_DEVICE.configured {
            return;
        }

        let isr = virtio_get_isr(BLK_DEVICE.base_address);

        if isr != 0 {
            BLK_DEVICE.irq_pending = true;

            // Check what caused the interrupt
            if (isr & 0x01) != 0 {
                // Queue interrupt
                info!("virtio_blk: queue interrupt");
            }
            if (isr & 0x02) != 0 {
                // Configuration change interrupt
                info!("virtio_blk: config change interrupt");
            }

            // Clear the interrupt by reading ISR
            let _ = isr;
        }
    }
}

/// Enable IRQ handling
fn virtio_blk_enable_irq() {
    unsafe {
        BLK_DEVICE.msi_enabled = true;
        info!("virtio_blk: IRQ handling enabled");
    }
}

/// Message handler
fn handle(msg: &mut RawMessage) -> Option<RawMessage> {
    let mut reply = RawMessage::zeroed();
    let call = msg.m_type();

    match call {
        BLK_INIT => {
            virtio_blk_init();
            reply.set_m_type(BLK_INIT);
            reply.set_u32(4, 0);
        }

        BLK_READ => {
            let sector_low = msg.get_u32(4) as u64;
            let sector_high = msg.get_u32(8) as u64;
            let sector = sector_low | (sector_high << 32);
            let count = msg.get_u32(12);
            let buffer = msg.get_u32(16) as usize;

            match virtio_blk_read(sector, count, buffer) {
                Ok(bytes_read) => {
                    reply.set_m_type(BLK_READ);
                    reply.set_u32(4, bytes_read);
                }
                Err(e) => {
                    reply.set_m_type(BLK_READ);
                    reply.set_u32(4, 0xFFFFFFFF);
                    reply.set_u32(8, e as u32);
                }
            }
        }

        BLK_WRITE => {
            let sector_low = msg.get_u32(4) as u64;
            let sector_high = msg.get_u32(8) as u64;
            let sector = sector_low | (sector_high << 32);
            let count = msg.get_u32(12);
            let buffer = msg.get_u32(16) as usize;

            match virtio_blk_write(sector, count, buffer) {
                Ok(bytes_written) => {
                    reply.set_m_type(BLK_WRITE);
                    reply.set_u32(4, bytes_written);
                }
                Err(e) => {
                    reply.set_m_type(BLK_WRITE);
                    reply.set_u32(4, 0xFFFFFFFF);
                    reply.set_u32(8, e as u32);
                }
            }
        }

        BLK_FLUSH => {
            match virtio_blk_flush() {
                Ok(()) => {
                    reply.set_m_type(BLK_FLUSH);
                    reply.set_u32(4, 0);
                }
                Err(e) => {
                    reply.set_m_type(BLK_FLUSH);
                    reply.set_u32(4, 0xFFFFFFFF);
                    reply.set_u32(8, e as u32);
                }
            }
        }

        BLK_GET_INFO => {
            unsafe {
                reply.set_m_type(BLK_GET_INFO);
                reply.set_u32(4, if BLK_DEVICE.present { 1 } else { 0 });
                reply.set_u32(8, if BLK_DEVICE.read_only { 1 } else { 0 });
                reply.set_u32(12, BLK_DEVICE.block_size);
                reply.set_u32(16, (BLK_DEVICE.capacity & 0xFFFFFFFF) as u32);
                reply.set_u32(20, ((BLK_DEVICE.capacity >> 32) & 0xFFFFFFFF) as u32);
                // Additional info
                reply.set_u32(24, if BLK_DEVICE.features.flush { 1 } else { 0 });
                reply.set_u32(28, if BLK_DEVICE.features.discard { 1 } else { 0 });
                reply.set_u32(32, if BLK_DEVICE.features.write_zeroes { 1 } else { 0 });
            }
        }

        BLK_DISCARD => {
            if unsafe { BLK_DEVICE.features.discard } {
                let sector_low = msg.get_u32(4) as u64;
                let sector_high = msg.get_u32(8) as u64;
                let sector = sector_low | (sector_high << 32);
                let count = msg.get_u32(12);

                match virtio_blk_discard(sector, count) {
                    Ok(()) => {
                        reply.set_m_type(BLK_DISCARD);
                        reply.set_u32(4, 0);
                    }
                    Err(e) => {
                        reply.set_m_type(BLK_DISCARD);
                        reply.set_u32(4, 0xFFFFFFFF);
                        reply.set_u32(8, e as u32);
                    }
                }
            } else {
                reply.set_m_type(BLK_DISCARD);
                reply.set_u32(4, Error::NoSys as u32);
            }
        }

        BLK_WRITE_ZEROES => {
            if unsafe { BLK_DEVICE.features.write_zeroes } {
                let sector_low = msg.get_u32(4) as u64;
                let sector_high = msg.get_u32(8) as u64;
                let sector = sector_low | (sector_high << 32);
                let count = msg.get_u32(12);

                match virtio_blk_discard(sector, count) {
                    Ok(()) => {
                        reply.set_m_type(BLK_WRITE_ZEROES);
                        reply.set_u32(4, 0);
                    }
                    Err(e) => {
                        reply.set_m_type(BLK_WRITE_ZEROES);
                        reply.set_u32(4, 0xFFFFFFFF);
                        reply.set_u32(8, e as u32);
                    }
                }
            } else {
                reply.set_m_type(BLK_WRITE_ZEROES);
                reply.set_u32(4, Error::NoSys as u32);
            }
        }

        BLK_IRQ_ENABLE => {
            virtio_blk_enable_irq();
            reply.set_m_type(BLK_IRQ_ENABLE);
            reply.set_u32(4, 0);
        }

        _ => {
            reply.set_m_type(Error::NoSys as u32);
        }
    }

    Some(reply)
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("virtio_blk: VirtIO block driver starting (endpoint {:?})", VIRTIO_BLK_ENDPOINT);

    // Initialize VirtIO Block device
    virtio_blk_init();

    // Notify RS that we are up
    let _ = libsys::ipc::send(
        common::Endpoint::new(0x1A),
        &{
            let mut m = RawMessage::zeroed();
            m.set_m_type(0x701); // RS_UP
            m
        },
    );

    run_server(handle)
}

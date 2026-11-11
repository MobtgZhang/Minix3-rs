//! Audio Driver Framework
//!
//! This module provides audio driver support for:
//! - AC97 (Audio Codec '97)
//! - HDA (High Definition Audio)
//! - OPL (Yamaha FM synthesizer)
//!
//! # Audio Architecture
//!
//! Audio uses DMA to transfer data between system memory and the codec.
//! The audio subsystem consists of:
//! - Host Controller Interface (HCI)
//! - Audio Codec
//! - DMA Controller
//! - Mixer/Volume Controls

#![no_std]
#![no_main]
#![allow(dead_code)]

extern crate alloc;

// HD-Audio node lists use `Vec`; long-lived server needs a free-list heap.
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
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)); }
    }
}

mod ac97_hda;

use alloc::vec::Vec;

use common::error::Error;
use common::{Endpoint, RawMessage};
use common::info;
use servers_common::run_server;

const AUDIO_ENDPOINT: Endpoint = Endpoint::new(0x37);

// Audio format constants
const AUDIO_FMT_U8: u32 = 0;
const AUDIO_FMT_S8: u32 = 1;
const AUDIO_FMT_U16_LE: u32 = 2;
const AUDIO_FMT_S16_LE: u32 = 3;
const AUDIO_FMT_U16_BE: u32 = 4;
const AUDIO_FMT_S16_BE: u32 = 5;
const AUDIO_FMT_S32_LE: u32 = 6;
const AUDIO_FMT_S32_BE: u32 = 7;

// Audio channel constants
const AUDIO_CH_MONO: u32 = 1;
const AUDIO_CH_STEREO: u32 = 2;

// Audio mixer controls
const MIXER_MASTER_VOLUME: u8 = 0;
const MIXER_PCM_VOLUME: u8 = 1;
const MIXER_LINE_IN_VOLUME: u8 = 2;
const MIXER_MIC_VOLUME: u8 = 3;
const MIXER_CD_VOLUME: u8 = 4;
const MIXER_PC_SPEAKER_VOLUME: u8 = 5;

// Audio IOCTL requests
const AUDIO_MIXER_READ: u32 = 0;
const AUDIO_MIXER_WRITE: u32 = 1;
const AUDIO_SET_FORMAT: u32 = 2;
const AUDIO_SET_CHANNELS: u32 = 3;
const AUDIO_SET_SAMPLE_RATE: u32 = 4;
const AUDIO_GET_CAPABILITIES: u32 = 5;
const AUDIO_START: u32 = 6;
const AUDIO_STOP: u32 = 7;
const AUDIO_PAUSE: u32 = 8;
const AUDIO_RESUME: u32 = 9;

// PCI IDs for audio controllers
const PCI_CLASS_MULTIMEDIA: u8 = 0x04;
const PCI_SUBCLASS_AUDIO: u8 = 0x03;
const PCI_PROG_IF_AC97: u8 = 0x00;
const PCI_PROG_IF_HDA: u8 = 0x03;

// AC97 I/O registers
const AC97_RESET: u16 = 0x00;
const AC97_MASTER_VOLUME: u16 = 0x02;
const AC97_HEADPHONE_VOLUME: u16 = 0x04;
const AC97_MASTER_VOLUME_MONO: u16 = 0x06;
const AC97_PCM_OUT_VOLUME: u16 = 0x18;
const AC97_LINE_IN_VOLUME: u16 = 0x10;
const AC97_MONO_IN_VOLUME: u16 = 0x12;
const AC97_CD_VOLUME: u16 = 0x16;
const AC97_MIC_VOLUME: u16 = 0x1E;
const AC97_GENERAL_PURPOSE: u16 = 0x20;
const AC97_POWERDOWN: u16 = 0x26;
const AC97_EXTENDED_AUDIO_ID: u16 = 0x28;
const AC97_EXTENDED_AUDIO_STATUS: u16 = 0x2A;
const AC97_PCM_FRONT_DAC_RATE: u16 = 0x2C;
const AC97_PCM_SURR_DAC_RATE: u16 = 0x2E;
const AC97_PCM_LFE_DAC_RATE: u16 = 0x30;
const AC97_PCM_LR_ADC_RATE: u16 = 0x32;
const AC97_MIC_ADC_RATE: u16 = 0x34;

// HDA registers (simplified)
const HDA_GCAP: u32 = 0x00;
const HDA_VMIN: u32 = 0x04;
const HDA_VMAJ: u32 = 0x05;
const HDA_OUT_PAYLOAD: u32 = 0x06;
const HDA_IN_PAYLOAD: u32 = 0x08;
const HDA_CORB_BASE: u32 = 0x40;
const HDA_CORBWP: u32 = 0x60;
const HDA_CORBRP: u32 = 0x64;
const HDA_CORBCTL: u32 = 0x68;
const HDA_RIRB_BASE: u32 = 0x70;
const HDA_RIRBWP: u32 = 0x78;
const HDA_RIRBCTL: u32 = 0x7C;
const HDA_WAKEEN: u32 = 0x58;
const HDA_STATESTS: u32 = 0x5E;
const HDA_GCTL: u32 = 0x08;
const HDA_WALCLK: u32 = 0x0C;
const HDA_CLOCK: u32 = 0x08;
const HDA_CORB_SIZE: u32 = 0x6C;

// ─── Audio Structures ─────────────────────────────────────────────────────

/// Audio device capabilities
#[derive(Debug, Clone, Copy)]
pub struct AudioCaps {
    pub formats: u32,
    pub channels: u32,
    pub min_sample_rate: u32,
    pub max_sample_rate: u32,
    pub min_bits_per_sample: u8,
    pub max_bits_per_sample: u8,
}

impl Default for AudioCaps {
    fn default() -> Self {
        Self {
            formats: (1 << AUDIO_FMT_U8) | (1 << AUDIO_FMT_S8) |
                     (1 << AUDIO_FMT_S16_LE) | (1 << AUDIO_FMT_S16_BE),
            channels: (1 << AUDIO_CH_MONO) | (1 << AUDIO_CH_STEREO),
            min_sample_rate: 8000,
            max_sample_rate: 48000,
            min_bits_per_sample: 8,
            max_bits_per_sample: 16,
        }
    }
}

/// Audio device state
#[derive(Debug)]
pub struct AudioDevice {
    pub device_type: AudioDeviceType,
    pub base_io: u16,
    pub irq: u8,
    pub sample_rate: u32,
    pub channels: u8,
    pub bits_per_sample: u8,
    pub format: u8,
    pub playing: bool,
    pub paused: bool,
    pub caps: AudioCaps,
}

impl AudioDevice {
    pub fn new(device_type: AudioDeviceType, base_io: u16) -> Self {
        Self {
            device_type,
            base_io,
            irq: 0,
            sample_rate: 44100,
            channels: AUDIO_CH_STEREO as u8,
            bits_per_sample: 16,
            format: AUDIO_FMT_S16_LE as u8,
            playing: false,
            paused: false,
            caps: AudioCaps::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AudioDeviceType {
    None,
    Ac97,
    Hda,
}

/// AC97 codec state
#[derive(Debug)]
pub struct Ac97Codec {
    pub base_io: u16,
    pub vendor_id: u32,
    pub device_id: u32,
    pub supports_vra: bool,
    pub supports_dra: bool,
    pub supports_spdif: bool,
}

impl Ac97Codec {
    pub fn new(base_io: u16) -> Self {
        Self {
            base_io,
            vendor_id: 0,
            device_id: 0,
            supports_vra: false,
            supports_dra: false,
            supports_spdif: false,
        }
    }

    /// Read AC97 register via mixer I/O
    pub fn read(&self, reg: u16) -> u16 {
        let base = self.base_io;
        let mut timeout = 100;
        
        // Wait for ready (slot valid)
        unsafe {
            while timeout > 0 {
                let status = inw(base);
                if (status & 0x8000) != 0 {
                    break;
                }
                timeout -= 1;
            }
            
            if timeout == 0 {
                return 0xFFFF;
            }
            
            // Write register index
            outw(base, reg | 0x8000);
            
            // Read data (ready bit must be set)
            timeout = 100;
            while timeout > 0 {
                let status = inw(base);
                if (status & 0x8000) != 0 {
                    return inw(base + 2);
                }
                timeout -= 1;
            }
        }
        0xFFFF
    }

    /// Write AC97 register via mixer I/O
    pub fn write(&mut self, reg: u16, value: u16) {
        let base = self.base_io;
        let mut timeout = 100;
        
        unsafe {
            // Wait for ready
            while timeout > 0 {
                let status = inw(base);
                if (status & 0x8000) != 0 {
                    break;
                }
                timeout -= 1;
            }
            
            if timeout == 0 {
                return;
            }
            
            // Write register index
            outw(base, reg);
            
            // Wait again
            timeout = 100;
            while timeout > 0 {
                let status = inw(base);
                if (status & 0x8000) != 0 {
                    break;
                }
                timeout -= 1;
            }
            
            // Write data
            outw(base + 2, value);
        }
    }

    /// Detect AC97 codec and initialize
    pub fn detect(&mut self) -> bool {
        // Read vendor ID from register 0x7C
        let id = self.read(AC97_EXTENDED_AUDIO_ID);
        self.vendor_id = id as u32;
        
        // Check for valid codec (vendor ID shouldn't be 0xFFFF or 0x0000)
        if id == 0xFFFF || id == 0x0000 {
            return false;
        }
        
        // Read device ID from register 0x7E
        let dev_id = self.read(0x7E);
        self.device_id = dev_id as u32;
        
        info!("audio: AC97 codec detected (vendor=0x{:04x}, device=0x{:04x})",
              self.vendor_id & 0xFFFF, self.device_id & 0xFFFF);
        
        // Initialize audio
        self.init();
        
        true
    }
    
    /// Initialize AC97 codec audio settings
    fn init(&mut self) {
        // Enable DACs and ADCs
        let global_ctrl = self.read(0x3C);
        self.write(0x3C, global_ctrl | 0x0002); // Enable DACs
        
        // Set master volume (0 = max, 0x8000 = mute)
        self.write(AC97_MASTER_VOLUME, 0x0000);
        
        // Set PCM out volume
        self.write(AC97_PCM_OUT_VOLUME, 0x0808);
        
        // Set sample rate to 48kHz if VRA is supported
        if self.supports_vra {
            self.write(AC97_PCM_FRONT_DAC_RATE, 48000);
            self.write(AC97_PCM_LR_ADC_RATE, 48000);
        }
        
        info!("audio: AC97 codec initialized");
    }
}

/// HDA codec state
#[derive(Debug)]
pub struct HdaCodec {
    pub base_mem: usize,
    pub codec_id: u8,
    pub vendor_id: u32,
    pub device_id: u32,
    pub nodes: Vec<HdaWidget>,
}

impl HdaCodec {
    pub fn new(base_mem: usize) -> Self {
        Self {
            base_mem,
            codec_id: 0,
            vendor_id: 0,
            device_id: 0,
            nodes: Vec::new(),
        }
    }
}

/// HDA widget (audio node)
#[derive(Debug)]
pub struct HdaWidget {
    pub nid: u8,
    pub widget_type: HdaWidgetType,
    pub capabilities: u32,
    pub connections: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HdaWidgetType {
    Output,
    Input,
    Mixer,
    Selector,
    Pin,
    Power,
}

/// Audio buffer descriptor
#[derive(Debug)]
pub struct AudioBuffer {
    pub addr: u32,
    pub length: u32,
    pub period_size: u32,
    pub period_count: u32,
    pub filled: bool,
}

impl AudioBuffer {
    pub fn new(addr: u32, length: u32, period_size: u32) -> Self {
        let period_count = length / period_size;
        Self {
            addr,
            length,
            period_size,
            period_count,
            filled: false,
        }
    }
}

/// Audio state
struct AudioState {
    device_type: AudioDeviceType,
    base_io: u16,
    present: bool,
    ac97: Option<Ac97Codec>,
    hda: Option<HdaCodec>,
    buffers: [Option<AudioBuffer>; 16],
}

/// Global audio state
static STATE: spin::Mutex<AudioState> = spin::Mutex::new(AudioState::new());

impl AudioState {
    pub const fn new() -> Self {
        Self {
            device_type: AudioDeviceType::None,
            base_io: 0,
            present: false,
            ac97: None,
            hda: None,
            buffers: [const { None }; 16],
        }
    }

    /// Initialize audio subsystem - probe for audio controllers
    fn init(&mut self) {
        // PCI configuration ports
        const PCI_ADDR: u16 = 0xCF8;
        const PCI_DATA: u16 = 0xCFC;

        // Scan for audio controllers
        for bus in 0..=255 {
            for dev in 0..31 {
                for func in 0..7 {
                    // Read PCI device ID
                    let id = pci_read_config_default(PCI_ADDR, PCI_DATA, bus, dev, func);
                    let vendor = (id & 0xFFFF) as u16;
                    let device = ((id >> 16) & 0xFFFF) as u16;

                    if vendor == 0xFFFF {
                        continue;
                    }

                    // Read class code
                    let class = pci_read_config(PCI_ADDR, PCI_DATA, bus, dev, func, 0x08);
                    let class_code = ((class >> 16) & 0xFF) as u8;
                    let subclass = ((class >> 8) & 0xFF) as u8;
                    let prog_if = (class & 0xFF) as u8;

                    // Check for audio controller (class 0x04, subclass 0x03)
                    if class_code == PCI_CLASS_MULTIMEDIA && subclass == PCI_SUBCLASS_AUDIO {
                        info!("audio: found controller at {:02x}:{:02x}.{:x} - {:04x}:{:04x}",
                              bus, dev, func, vendor, device);

                        match prog_if {
                            PCI_PROG_IF_AC97 => {
                                info!("audio:   AC97 controller detected");
                                // Read BAR0 for mixer base
                                let bar0 = pci_read_config(PCI_ADDR, PCI_DATA, bus, dev, func, 0x10);
                                if bar0 != 0xFFFF_FFFF && (bar0 & 1) != 0 {
                                    let io_base = (bar0 & !0x03) as u16;
                                    info!("audio:     mixer I/O base: 0x{:04x}", io_base);
                                    self.detect_ac97(io_base);
                                }
                            }
                            PCI_PROG_IF_HDA => {
                                info!("audio:   HDA controller detected");
                                let bar0 = pci_read_config(PCI_ADDR, PCI_DATA, bus, dev, func, 0x10);
                                if bar0 != 0xFFFF_FFFF && (bar0 & 1) == 0 {
                                    let mem_base = (bar0 & !0x0F) as usize;
                                    info!("audio:     memory base: 0x{:08x}", mem_base);
                                    self.detect_hda(mem_base);
                                }
                            }
                            _ => {
                                info!("audio:   Unknown audio type: 0x{:02x}", prog_if);
                            }
                        }
                    }
                }
            }
        }
    }

    fn detect_ac97(&mut self, base_io: u16) -> bool {
        let mut codec = Ac97Codec::new(base_io);
        if codec.detect() {
            self.ac97 = Some(codec);
            self.device_type = AudioDeviceType::Ac97;
            self.base_io = base_io;
            self.present = true;
            info!("audio: AC97 initialized (vendor=0x{:04X}, device=0x{:04X})",
                  self.ac97.as_ref().unwrap().vendor_id & 0xFFFF,
                  self.ac97.as_ref().unwrap().device_id);
            true
        } else {
            false
        }
    }

    fn detect_hda(&mut self, mem_base: usize) -> bool {
        let mut codec = HdaCodec::new(mem_base);
        
        // Read HDA capabilities
        let gcap = hda_read(mem_base, HDA_GCAP);
        let num_codecs = (gcap >> 8) & 0x0F;
        let num_streams = (gcap >> 8) & 0x0F;
        
        info!("audio: HDA - {} codecs, {} streams", num_codecs, num_streams);
        
        // Scan for codecs
        for i in 0..num_codecs {
            let codec_id = hda_read_codec(mem_base, i as u8);
            if codec_id != 0xFFFFFFFF && codec_id != 0 {
                let vendor_id = (codec_id >> 16) & 0xFFFF;
                let device_id = codec_id & 0xFFFF;
                info!("audio:   codec {}: vendor=0x{:04x}, device=0x{:04x}", 
                      i, vendor_id, device_id);
                
                // Only use first codec
                if self.hda.is_none() {
                    let mut codec = HdaCodec::new(mem_base);
                    codec.codec_id = i as u8;
                    codec.vendor_id = vendor_id as u32;
                    codec.device_id = device_id as u32;
                    self.hda = Some(codec);
                    self.device_type = AudioDeviceType::Hda;
                    self.present = true;
                }
            }
        }
        
        self.hda.is_some()
    }
}

// ─── HDA helper functions ─────────────────────────────────────────────────

fn hda_read(base: usize, offset: u32) -> u32 {
    unsafe {
        core::ptr::read_volatile((base + offset as usize) as *const u32)
    }
}

fn hda_write(base: usize, offset: u32, value: u32) {
    unsafe {
        core::ptr::write_volatile((base + offset as usize) as *mut u32, value);
    }
}

fn hda_read_codec(base: usize, codec: u8) -> u32 {
    // Use second command
    let cmd: u32 = (codec as u32 & 0x0F) << 20;
    hda_write(base, 0x60, cmd);
    // Wait for response
    let mut timeout = 100;
    while timeout > 0 {
        let sts = hda_read(base, 0x68);
        if (sts & (1 << 31)) != 0 {
            return hda_read(base, 0x64);
        }
        timeout -= 1;
    }
    0xFFFFFFFF
}

// ─── PCI helper functions ─────────────────────────────────────────────────

fn pci_read_config_default(addr_port: u16, data_port: u16, bus: u8, dev: u8, func: u8) -> u32 {
    pci_read_config_reg(addr_port, data_port, bus, dev, func, 0)
}

fn pci_read_config(addr_port: u16, data_port: u16, bus: u8, dev: u8, func: u8, reg: u8) -> u32 {
    pci_read_config_reg(addr_port, data_port, bus, dev, func, reg)
}

fn pci_read_config_reg(addr_port: u16, data_port: u16, bus: u8, dev: u8, func: u8, reg: u8) -> u32 {
    let address = 0x80000000u32
        | ((bus as u32) << 16)
        | ((dev as u32 & 0x1F) << 11)
        | ((func as u32 & 0x07) << 8)
        | ((reg as u32 & 0xFC));
    
    unsafe {
        outl(addr_port, address);
        inl(data_port)
    }
}

// ─── I/O Port Operations ─────────────────────────────────────────────────

#[inline(always)]
unsafe fn inb(port: u16) -> u8 {
    let value: u8;
    unsafe {
    core::arch::asm!(
        "inb %dx, %al",
        out("al") value,
        in("dx") port,
        options(att_syntax, nomem, nostack, preserves_flags)
    );
    }
    value
}

#[inline(always)]
unsafe fn inw(port: u16) -> u16 {
    let value: u16;
    unsafe {
    core::arch::asm!(
        "inw %dx, %ax",
        out("ax") value,
        in("dx") port,
        options(att_syntax, nomem, nostack, preserves_flags)
    );
    }
    value
}

#[inline(always)]
unsafe fn outb(port: u16, value: u8) {
    unsafe {
    core::arch::asm!(
        "outb %al, %dx",
        in("dx") port,
        in("al") value,
        options(att_syntax, nomem, nostack, preserves_flags)
    );
    }
}

#[inline(always)]
unsafe fn outw(port: u16, value: u16) {
    unsafe {
    core::arch::asm!(
        "outw %ax, %dx",
        in("dx") port,
        in("ax") value,
        options(att_syntax, nomem, nostack, preserves_flags)
    );
    }
}

#[inline(always)]
unsafe fn outl(port: u16, value: u32) {
    unsafe {
    core::arch::asm!(
        "outl %eax, %dx",
        in("dx") port,
        in("eax") value,
        options(att_syntax, nomem, nostack, preserves_flags)
    );
    }
}

#[inline(always)]
unsafe fn inl(port: u16) -> u32 {
    let value: u32;
    unsafe {
    core::arch::asm!(
        "inl %dx, %eax",
        out("eax") value,
        in("dx") port,
        options(att_syntax, nomem, nostack, preserves_flags)
    );
    }
    value
}

// ─── Audio Operations ────────────────────────────────────────────────────

fn audio_open() -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(0x0001);
    reply.set_u32(4, 0);
    reply
}

fn audio_close() -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(0x0002);
    reply.set_u32(4, 0);
    reply
}

fn audio_read(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(0x0003);
    let count = msg.get_u32(8);
    reply.set_u32(4, 0);
    reply.set_u32(8, 0);
    let _ = count;
    reply
}

fn audio_write(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(0x0004);
    let count = msg.get_u32(8);
    reply.set_u32(4, 0);
    reply.set_u32(8, count);
    reply
}

fn audio_ioctl(msg: &RawMessage) -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(0x0005);
    
    let request = msg.get_u32(4);
    let _arg = msg.get_u32(8);
    
    match request {
        AUDIO_MIXER_READ => {
            // Return mixer values
            reply.set_u32(8, 0xFFFF_FFFF); // All max
        }
        AUDIO_MIXER_WRITE => {
            // Set mixer values
            reply.set_u32(4, 0);
        }
        AUDIO_SET_FORMAT => {
            // Set sample format
            reply.set_u32(4, 0);
        }
        AUDIO_SET_CHANNELS => {
            // Set mono/stereo
            reply.set_u32(4, 0);
        }
        AUDIO_SET_SAMPLE_RATE => {
            // Set sample rate
            reply.set_u32(4, 0);
        }
        AUDIO_GET_CAPABILITIES => {
            // Return capabilities
            reply.set_u32(8, AudioCaps::default().formats as u32);
            reply.set_u32(12, AudioCaps::default().channels as u32);
            reply.set_u32(16, AudioCaps::default().min_sample_rate);
            reply.set_u32(20, AudioCaps::default().max_sample_rate);
        }
        AUDIO_START => {
            // Start playback
            reply.set_u32(4, 0);
        }
        AUDIO_STOP => {
            // Stop playback
            reply.set_u32(4, 0);
        }
        AUDIO_PAUSE => {
            // Pause playback
            reply.set_u32(4, 0);
        }
        AUDIO_RESUME => {
            // Resume playback
            reply.set_u32(4, 0);
        }
        _ => {
            reply.set_u32(4, Error::Inval.errno() as u32);
        }
    }
    
    reply
}

fn audio_getstat() -> RawMessage {
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(0x0006);
    reply.set_u32(4, 0);
    reply
}

// ─── Main Entry Point ─────────────────────────────────────────────────────

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("audio: audio driver starting (endpoint {:?})", AUDIO_ENDPOINT);
    
    // Probe for audio controllers
    let mut state = STATE.lock();
    state.init();
    
    if state.present {
        match state.device_type {
            AudioDeviceType::Ac97 => {
                info!("audio: AC97 audio ready");
            }
            AudioDeviceType::Hda => {
                info!("audio: HDA audio ready");
            }
            AudioDeviceType::None => {
                info!("audio: no audio controller found");
            }
        }
    } else {
        info!("audio: no audio controller detected");
    }
    
    run_server(handle)
}

fn handle(msg: &mut RawMessage) -> Option<RawMessage> {
    let call = msg.m_type();
    let mut reply = RawMessage::zeroed();
    reply.set_m_type(call);

    match call {
        0x0001 => {
            reply = audio_open();
        }
        0x0002 => {
            reply = audio_close();
        }
        0x0003 => {
            reply = audio_read(msg);
        }
        0x0004 => {
            reply = audio_write(msg);
        }
        0x0005 => {
            reply = audio_ioctl(msg);
        }
        0x0006 => {
            reply = audio_getstat();
        }
        _ => {
            reply.set_u32(4, Error::NoSys.errno() as u32);
        }
    }
    
    Some(reply)
}

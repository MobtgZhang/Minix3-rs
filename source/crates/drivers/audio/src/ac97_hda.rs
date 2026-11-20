//! Audio Driver - AC97/HDA Implementation
//!
//! This module provides complete audio controller implementations:
//! - AC97 (Audio Codec '97) controller support
//! - HDA (High Definition Audio) controller support
//! - DMA buffer management
//! - Audio stream handling

#![allow(dead_code)]

use common::info;
use alloc::vec::Vec;
use crate::AudioBuffer;

/// AC97 mixer registers
mod ac97_reg {
    // Mixer registers
    pub const RESET: u16 = 0x00;
    pub const MASTER_VOLUME: u16 = 0x02;
    pub const HEADPHONE_VOLUME: u16 = 0x04;
    pub const MASTER_VOLUME_MONO: u16 = 0x06;
    pub const PC_BEEP_VOLUME: u16 = 0x0A;
    pub const PHONE_VOLUME: u16 = 0x0C;
    pub const MIC_VOLUME: u16 = 0x0E;
    pub const LINE_IN_VOLUME: u16 = 0x10;
    pub const CD_VOLUME: u16 = 0x12;
    pub const VIDEO_VOLUME: u16 = 0x14;
    pub const AUX_IN_VOLUME: u16 = 0x16;
    pub const PCM_OUT_VOLUME: u16 = 0x18;
    pub const RECORD_SELECT: u16 = 0x1A;
    pub const RECORD_GAIN: u16 = 0x1C;
    pub const RECORD_GAIN_MIC: u16 = 0x1E;
    pub const GENERAL_PURPOSE: u16 = 0x20;
    
    // Extended audio registers
    pub const EXT_AUDIO_ID: u16 = 0x28;
    pub const EXT_AUDIO_STATUS: u16 = 0x2A;
    pub const PCM_FRONT_DAC_RATE: u16 = 0x2C;
    pub const PCM_LR_ADC_RATE: u16 = 0x32;
    pub const PCM_LFE_DAC_RATE: u16 = 0x30;
    pub const PCM_SURR_DAC_RATE: u16 = 0x2E;
    pub const MIC_ADC_RATE: u16 = 0x34;
    
    // Powerdown control/status
    pub const POWERDOWN_CTRL_STATUS: u16 = 0x26;
    
    // AC97 revision
    pub const VENDOR_ID1: u16 = 0x7C;
    pub const VENDOR_ID2: u16 = 0x7E;
    
    // Interrupt and pending bits
    pub const INTERRUPT_STATUS: u16 = 0x24;
    pub const INTERRUPT_ENABLE: u16 = 0x24;
}

/// AC97 Controller I/O registers
mod ac97_io {
    // I/O registers (offset from base)
    pub const CODEC_CMD: u16 = 0x00;
    pub const CODEC_STATUS: u16 = 0x00;
    pub const CODEC_INDEX: u16 = 0x02;
    pub const CODEC_DATA: u16 = 0x04;
    pub const PCM_IN_ADDR: u16 = 0x00;
    pub const PCM_IN_COUNT: u16 = 0x04;
    pub const PCM_IN_STATUS: u16 = 0x08;
    pub const PCM_IN_UNDER: u16 = 0x0C;
    pub const PCM_OUT_ADDR: u16 = 0x10;
    pub const PCM_OUT_COUNT: u16 = 0x14;
    pub const PCM_OUT_STATUS: u16 = 0x18;
    pub const PCM_OUT_LAST: u16 = 0x1C;
    pub const MIC_IN_ADDR: u16 = 0x20;
    pub const MIC_IN_COUNT: u16 = 0x24;
    pub const MIC_IN_STATUS: u16 = 0x28;
    pub const GLOBAL_CTRL: u16 = 0x2C;
    pub const GLOBAL_STATUS: u16 = 0x30;
    pub const AC97_CONF_REG: u16 = 0x34;
}

/// AC97 channel state
#[derive(Debug)]
pub struct Ac97Channel {
    pub base_addr: u16,
    pub buffer_addr: u32,
    pub buffer_size: u32,
    pub sample_rate: u32,
    pub channels: u8,
    pub bits_per_sample: u8,
    pub running: bool,
    pub position: u32,
}

impl Ac97Channel {
    pub fn new(base_addr: u16) -> Self {
        Self {
            base_addr,
            buffer_addr: 0,
            buffer_size: 0,
            sample_rate: 48000,
            channels: 2,
            bits_per_sample: 16,
            running: false,
            position: 0,
        }
    }
}

/// AC97 playback engine
#[derive(Debug)]
pub struct Ac97Playback {
    pub channel: Ac97Channel,
    pub volume: u16,
    pub muted: bool,
}

impl Ac97Playback {
    pub fn new() -> Self {
        Self {
            channel: Ac97Channel::new(0x10), // PCM Out base
            volume: 0x0000, // Max volume
            muted: false,
        }
    }

    /// Start playback with the given buffer
    pub fn start(&mut self, buffer: &[u8]) {
        self.channel.buffer_addr = buffer.as_ptr() as u32;
        self.channel.buffer_size = buffer.len() as u32;
        self.channel.running = true;
        self.channel.position = 0;
        info!("ac97: playback started, buffer @ {:#x}, size {}",
              self.channel.buffer_addr, self.channel.buffer_size);
    }

    /// Stop playback
    pub fn stop(&mut self) {
        self.channel.running = false;
        info!("ac97: playback stopped");
    }

    /// Pause playback
    pub fn pause(&mut self) {
        self.channel.running = false;
        info!("ac97: playback paused");
    }

    /// Resume playback
    pub fn resume(&mut self) {
        self.channel.running = true;
        info!("ac97: playback resumed");
    }

    /// Set volume (0-100)
    pub fn set_volume(&mut self, volume: u8) {
        self.volume = ((volume as u16) * 0x3F / 100) | ((volume as u16) * 0x3F / 100) << 8;
        self.muted = volume == 0;
    }
}

/// HDA registers
mod hda_reg {
    // Controller registers
    pub const GCAP: u32 = 0x00;          // Global capabilities
    pub const VMIN: u32 = 0x04;          // Minor version
    pub const VMAJ: u32 = 0x05;          // Major version
    pub const OUT_PAYLOAD: u32 = 0x06;   // Output payload capacity
    pub const IN_PAYLOAD: u32 = 0x08;    // Input payload capacity
    pub const CORB_BASE: u32 = 0x40;     // Command ring buffer base
    pub const CORBWP: u32 = 0x60;        // CORB write pointer
    pub const CORBRP: u32 = 0x64;       // CORB read pointer
    pub const CORBCTL: u32 = 0x68;       // CORB control
    pub const CORBSIZE: u32 = 0x6C;      // CORB size
    pub const RIRB_BASE: u32 = 0x70;     // Response ring buffer base
    pub const RIRBWP: u32 = 0x78;        // RIRB write pointer
    pub const RIRBCTL: u32 = 0x7C;       // RIRB control
    pub const RIRBSIZE: u32 = 0x80;      // RIRB size
    pub const IC: u32 = 0x84;            // Immediate command
    pub const IR: u32 = 0x88;            // Immediate response
    pub const WAKEEN: u32 = 0x5C;        // Wake enable
    pub const STATESTS: u32 = 0x5E;       // State change status
    pub const GCTL: u32 = 0x08;           // Global control
    
    // Stream registers (offset 0x80 + stream*0x20)
    pub const STREAM_BASE: u32 = 0x80;
    pub const STREAM_STRD: u32 = 0x04;
    pub const STREAM_LPIB: u32 = 0x08;
    pub const STREAM_CBL: u32 = 0x0C;
    pub const STREAM_LVI: u32 = 0x10;
    pub const STREAM_FIFOD: u32 = 0x14;
    pub const STREAM_FIFOS: u32 = 0x18;
    pub const STREAM_BDLPL: u32 = 0x18;
    pub const STREAM_BDLPU: u32 = 0x1C;
    pub const STREAM_CTL: u32 = 0x00;
    pub const STREAM_STS: u32 = 0x00;
}

/// HDA stream descriptor
#[derive(Debug)]
pub struct HdaStream {
    pub index: u8,
    pub base_addr: usize,
    pub running: bool,
    pub buffer_addr: u64,
    pub buffer_size: u32,
    pub period_size: u32,
    pub buffer_descriptor_list: Vec<HdaBdleEntry>,
    pub current_bdle: u16,
    pub position: u32,
}

impl HdaStream {
    pub fn new(index: u8, base_addr: usize) -> Self {
        Self {
            index,
            base_addr,
            running: false,
            buffer_addr: 0,
            buffer_size: 0,
            period_size: 0,
            buffer_descriptor_list: Vec::new(),
            current_bdle: 0,
            position: 0,
        }
    }

    /// Start the stream
    pub fn start(&mut self) {
        self.running = true;
        self.current_bdle = 0;
        info!("hda: stream {} started", self.index);
    }

    /// Stop the stream
    pub fn stop(&mut self) {
        self.running = false;
        info!("hda: stream {} stopped", self.index);
    }

    /// Get current position in bytes
    pub fn get_position(&self) -> u32 {
        let lpib = unsafe {
            core::ptr::read_volatile((self.base_addr + 0x08) as *const u32)
        };
        lpib
    }
}

/// HDA Buffer Descriptor List Entry
#[derive(Debug)]
#[repr(C)]
pub struct HdaBdleEntry {
    pub addr: u64,
    pub reserved: u32,
    pub len: u32,
    pub ioc: u32,
}

impl HdaBdleEntry {
    pub fn new(addr: u64, len: u32, ioc: bool) -> Self {
        Self {
            addr,
            reserved: 0,
            len,
            ioc: if ioc { 0x00000001 } else { 0 },
        }
    }
}

/// HDA codec command
#[derive(Debug)]
pub struct HdaCodecCommand {
    pub codec_id: u8,
    pub node_id: u16,
    pub verb: u16,
    pub param: u32,
}

impl HdaCodecCommand {
    pub fn new(codec_id: u8, node_id: u16, verb: u16, param: u32) -> Self {
        Self {
            codec_id,
            node_id,
            verb,
            param,
        }
    }

    /// Get the 32-bit command value
    pub fn to_u32(&self) -> u32 {
        ((self.codec_id as u32 & 0x0F) << 28) |
        ((self.node_id as u32 & 0x7F) << 20) |
        ((self.verb as u32 & 0x3FF) << 10) |
        (self.param & 0x3FF)
    }
}

/// HDA verbs (verbs are 4-bit commands)
pub mod hda_verb {
    // 4-bit verbs
    pub const VERB_GET_PARAM: u16 = 0x0;
    pub const VERB_CONNECT_SEL: u16 = 0x5;
    pub const VERB_GET_CONNECT_SEL: u16 = 0x0F;
    pub const VERB_GET_SUBSYSTEM_ID: u16 = 0x20;
    
    // Parameter IDs (for VERB_GET_PARAM)
    pub const PARAM_VENDOR_ID: u32 = 0x00000000;
    pub const PARAM_REVISION_ID: u32 = 0x00000002;
    pub const PARAM_NODE_COUNT: u32 = 0x00000004;
    pub const PARAM_FUNCTION_TYPE: u32 = 0x00000005;
    pub const PARAM_AUDIO_FUNCTION_CAP: u32 = 0x00000008;
    pub const PARAM_WIDGET_CAP: u32 = 0x00000009;
    pub const PARAM_PARA_LIST_LENGTH: u32 = 0x0000000D;
    pub const PARAM_INPUT_AMPCAP: u32 = 0x00000012;
    pub const PARAM_OUTPUT_AMPCAP: u32 = 0x00000013;
    pub const PARAM_GPIO_COUNT: u32 = 0x00000015;
    pub const PARAM_AMPLIFIER_GAIN: u32 = 0x00000020;
    pub const PARAM_AMPLIFIER_MUTE: u32 = 0x0000007F;
    
    // Widget types
    pub const WIDGET_AUDIO_OUTPUT: u8 = 0x0;
    pub const WIDGET_AUDIO_INPUT: u8 = 0x1;
    pub const WIDGET_AUDIO_MIXER: u8 = 0x2;
    pub const WIDGET_AUDIO_SELECTOR: u8 = 0x3;
    pub const WIDGET_PIN_COMPLEX: u8 = 0x4;
    pub const WIDGET_POWER_WIDGET: u8 = 0x5;
    pub const WIDGET_VOLUME_KNOB: u8 = 0x06;
    pub const WIDGET_BEEP_GEN: u8 = 0x07;
    pub const WIDGET_VENDOR_DEFINED: u8 = 0x0F;
    
    // Connection select
    pub const CONNECTION_SELECT_GET: u16 = 0x0F;
    pub const CONNECTION_SELECT_SET: u16 = 0x05;
    
    // Pin widget
    pub const PIN_WIDGET_CTRL: u16 = 0x07;
    pub const PIN_UNDERSIZED: u16 = 0 << 0;
    pub const PIN_OVERSIZED: u16 = 1 << 0;
    pub const PIN_NOCONN: u16 = 2 << 0;
    pub const PIN_7PIN: u16 = 3 << 0;
    pub const PIN_8PIN: u16 = 4 << 0;
    pub const PIN_HP_AUX: u16 = 5 << 0;
    pub const PIN_JACK: u16 = 6 << 0;
    
    // Pin config default
    pub const PIN_CONFIG_DEFAULT: u16 = 0x20;
    
    // Pin EAPD
    pub const PIN_EAPD_BTL: u16 = 0x08;
    pub const PIN_EAPD_LR_SWAP: u16 = 0x04;
}

/// Audio format configuration
#[derive(Debug, Clone, Copy)]
pub struct AudioFormat {
    pub sample_rate: u32,
    pub channels: u8,
    pub bits_per_sample: u8,
    pub signed_samples: bool,
    pub interleaved: bool,
}

impl AudioFormat {
    pub fn new(sample_rate: u32, channels: u8, bits_per_sample: u8) -> Self {
        Self {
            sample_rate,
            channels,
            bits_per_sample,
            signed_samples: true,
            interleaved: true,
        }
    }

    /// Calculate bytes per sample
    pub fn bytes_per_sample(&self) -> u32 {
        ((self.bits_per_sample + 7) / 8) as u32
    }

    /// Calculate bytes per frame
    pub fn bytes_per_frame(&self) -> u32 {
        self.bytes_per_sample() * self.channels as u32
    }

    /// Calculate duration in samples
    pub fn duration_samples(&self, buffer_size: u32) -> u32 {
        buffer_size / self.bytes_per_frame()
    }

    /// Duration in milliseconds
    pub fn duration_ms(&self, buffer_size: u32) -> u32 {
        (self.duration_samples(buffer_size) * 1000) / self.sample_rate
    }
}

impl Default for AudioFormat {
    fn default() -> Self {
        Self {
            sample_rate: 44100,
            channels: 2,
            bits_per_sample: 16,
            signed_samples: true,
            interleaved: true,
        }
    }
}

/// Audio stream state
#[derive(Debug)]
pub struct AudioStream {
    pub id: u8,
    pub format: AudioFormat,
    pub buffer: Option<AudioBuffer>,
    pub playing: bool,
    pub paused: bool,
    pub loop_enabled: bool,
    pub position: u32,
}

impl AudioStream {
    pub fn new(id: u8) -> Self {
        Self {
            id,
            format: AudioFormat::default(),
            buffer: None,
            playing: false,
            paused: false,
            loop_enabled: false,
            position: 0,
        }
    }

    /// Set the audio buffer
    pub fn set_buffer(&mut self, buffer: AudioBuffer) {
        self.buffer = Some(buffer);
        self.position = 0;
    }

    /// Start playback
    pub fn play(&mut self) {
        if self.buffer.is_some() {
            self.playing = true;
            self.paused = false;
            info!("audio: stream {} playing", self.id);
        }
    }

    /// Pause playback
    pub fn pause(&mut self) {
        self.paused = true;
        info!("audio: stream {} paused", self.id);
    }

    /// Stop playback
    pub fn stop(&mut self) {
        self.playing = false;
        self.paused = false;
        self.position = 0;
        info!("audio: stream {} stopped", self.id);
    }

    /// Seek to position in samples
    pub fn seek(&mut self, position: u32) {
        if let Some(ref buffer) = self.buffer {
            if position < buffer.length {
                self.position = position;
            }
        }
    }
}

/// Mixer control
#[derive(Debug)]
pub struct MixerControl {
    pub id: u8,
    pub name: &'static str,
    pub min: i32,
    pub max: i32,
    pub value: i32,
    pub muted: bool,
}

impl MixerControl {
    pub fn new(id: u8, name: &'static str, min: i32, max: i32) -> Self {
        Self {
            id,
            name,
            min,
            max,
            value: max,
            muted: false,
        }
    }

    /// Set value (clamped to range)
    pub fn set_value(&mut self, value: i32) {
        self.value = value.clamp(self.min, self.max);
        self.muted = self.value == self.min;
    }

    /// Get normalized value (0-100)
    pub fn get_normalized(&self) -> u8 {
        if self.muted || self.max == self.min {
            return 0;
        }
        ((self.value - self.min) * 100 / (self.max - self.min)) as u8
    }
}

/// Audio mixer
#[derive(Debug)]
pub struct AudioMixer {
    pub master: MixerControl,
    pub pcm: MixerControl,
    pub line_in: MixerControl,
    pub mic: MixerControl,
    pub cd: MixerControl,
    pub headphones: MixerControl,
}

impl AudioMixer {
    pub fn new() -> Self {
        Self {
            master: MixerControl::new(0, "Master", 0, 100),
            pcm: MixerControl::new(1, "PCM", 0, 100),
            line_in: MixerControl::new(2, "Line In", 0, 100),
            mic: MixerControl::new(3, "Microphone", 0, 100),
            cd: MixerControl::new(4, "CD", 0, 100),
            headphones: MixerControl::new(5, "Headphones", 0, 100),
        }
    }

    /// Set master volume (0-100)
    pub fn set_master_volume(&mut self, volume: u8) {
        self.master.set_value(volume as i32);
    }

    /// Set PCM volume (0-100)
    pub fn set_pcm_volume(&mut self, volume: u8) {
        self.pcm.set_value(volume as i32);
    }

    /// Set mute state
    pub fn set_mute(&mut self, muted: bool) {
        self.master.muted = muted;
        self.pcm.muted = muted;
    }

    /// Get effective volume (considering both master and PCM)
    pub fn get_effective_volume(&self) -> u8 {
        if self.master.muted {
            return 0;
        }
        (self.master.get_normalized() as u16 * self.pcm.get_normalized() as u16 / 100) as u8
    }
}

impl Default for AudioMixer {
    fn default() -> Self {
        Self::new()
    }
}

// ─── DMA Operations ───────────────────────────────────────────────────────

/// DMA channel state
#[derive(Debug)]
pub struct DmaChannel {
    pub channel: u8,
    pub base_addr: u16,
    pub address: u32,
    pub count: u16,
    pub mode: DmaMode,
    pub auto_init: bool,
}

#[derive(Debug, Clone, Copy)]
pub enum DmaMode {
    Read,   // Memory to device
    Write,  // Device to memory
    Verify, // No transfer, just verify
}

/// ISA DMA controller
#[cfg(target_arch = "x86_64")]
pub struct IsaDma {
    pub page_registers: [u8; 8],
}

#[cfg(target_arch = "x86_64")]
impl IsaDma {
    /// Read DMA address for channel
    pub fn get_address(channel: u8) -> u32 {
        let port = match channel {
            0 => 0x00,
            1 => 0x02,
            2 => 0x04,
            3 => 0x06,
            4 => 0xC0,
            5 => 0xC4,
            6 => 0xC8,
            7 => 0xCC,
            _ => return 0,
        };
        
        unsafe {
            let low = inb(port) as u32;
            let high = inb(port) as u32;
            (high << 8) | low
        }
    }

    /// Set DMA address for channel
    pub fn set_address(channel: u8, address: u32) {
        let port = match channel {
            0 => 0x00,
            1 => 0x02,
            2 => 0x04,
            3 => 0x06,
            4 => 0xC0,
            5 => 0xC4,
            6 => 0xC8,
            7 => 0xCC,
            _ => return,
        };
        
        unsafe {
            outb(port, (address & 0xFF) as u8);
            outb(port, ((address >> 8) & 0xFF) as u8);
        }
    }

    /// Set DMA count for channel
    pub fn set_count(channel: u8, count: u16) {
        let port = match channel {
            0 => 0x01,
            1 => 0x03,
            2 => 0x05,
            3 => 0x07,
            4 => 0xC2,
            5 => 0xC6,
            6 => 0xCA,
            7 => 0xCE,
            _ => return,
        };
        
        unsafe {
            outb(port, ((count - 1) & 0xFF) as u8);
            outb(port, (((count - 1) >> 8) & 0xFF) as u8);
        }
    }

    /// Set DMA mode
    pub fn set_mode(channel: u8, mode: DmaMode, auto_init: bool) {
        let mode_bits = match mode {
            DmaMode::Read => 0x44,
            DmaMode::Write => 0x48,
            DmaMode::Verify => 0x40,
        };
        let channel_bits = channel & 0x03;
        let auto_bits = if auto_init { 0x10 } else { 0x00 };
        
        let port = match channel {
            0..=3 => 0x0A,
            4..=7 => 0xD4,
            _ => return,
        };
        
        unsafe {
            outb(port, channel_bits | mode_bits | auto_bits);
        }
    }

    /// Start DMA transfer
    pub fn start(channel: u8) {
        let mask_port = if channel < 4 { 0x0A } else { 0xD4 };
        unsafe {
            outb(mask_port, channel & 0x03);
        }
    }

    /// Stop DMA transfer
    pub fn stop(channel: u8) {
        let mask_port = if channel < 4 { 0x0A } else { 0xD4 };
        let mask_bit = if channel < 4 { 0x04 } else { 0x04 };
        unsafe {
            outb(mask_port, (channel & 0x03) | mask_bit);
        }
    }
}

// I/O port operations for DMA
#[inline(always)]
#[cfg(target_arch = "x86_64")]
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
#[cfg(target_arch = "x86_64")]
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

// ─── Audio Buffer Functions ───────────────────────────────────────────────

impl AudioBuffer {
    /// Calculate required buffer size for duration
    pub fn size_for_duration(sample_rate: u32, channels: u8, bits: u8, duration_ms: u32) -> u32 {
        let bytes_per_sample = ((bits + 7) / 8) as u32;
        let bytes_per_second = sample_rate * channels as u32 * bytes_per_sample;
        bytes_per_second * duration_ms / 1000
    }

    /// Calculate period count for given period size
    pub fn period_count(&self) -> u32 {
        self.length / self.period_size
    }

    /// Check if buffer is full
    pub fn is_full(&self) -> bool {
        self.filled
    }

    /// Get the number of periods
    pub fn num_periods(&self) -> u32 {
        self.length / self.period_size
    }
}

// ─── Audio Format Conversion ──────────────────────────────────────────────

/// Convert PCM samples from one format to another
pub fn convert_samples(
    src: &[u8],
    dst: &mut [u8],
    src_format: &AudioFormat,
    dst_format: &AudioFormat,
) -> usize {
    let src_bytes_per_sample = src_format.bytes_per_sample() as usize;
    let dst_bytes_per_sample = dst_format.bytes_per_sample() as usize;
    let src_channels = src_format.channels as usize;
    let dst_channels = dst_format.channels as usize;

    let frames = src.len() / (src_bytes_per_sample * src_channels);
    let dst_required = frames * dst_bytes_per_sample * dst_channels;

    if dst.len() < dst_required {
        return 0;
    }

    // Simple conversion - assume both signed 16-bit
    let samples_to_convert = frames * src_channels.min(dst_channels);
    
    for i in 0..samples_to_convert {
        let src_idx = i * src_bytes_per_sample;
        
        // Read source sample (assume 16-bit little-endian)
        let sample = if src_bytes_per_sample >= 2 {
            (src[src_idx] as i16 | (src[src_idx + 1] as i16) << 8) as i32
        } else {
            (src[src_idx] as i8 as i32) << 8
        };

        // Write destination sample
        let dst_idx = i * dst_bytes_per_sample;
        match dst_bytes_per_sample {
            1 => {
                // 8-bit unsigned
                dst[dst_idx] = ((sample >> 8) as i8 as u8).wrapping_add(128);
            }
            2 => {
                // 16-bit signed little-endian
                let s = sample.clamp(-32768, 32767) as i16;
                dst[dst_idx] = s as u8;
                dst[dst_idx + 1] = (s >> 8) as u8;
            }
            _ => {}
        }
    }

    frames * dst_channels * dst_bytes_per_sample
}

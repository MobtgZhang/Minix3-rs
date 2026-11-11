//! MMC/SD Card Driver
//!
//! This module implements a driver for MMC and SD cards.
//! It supports SD, SDHC, SDXC cards via SPI or SDIO interface.
//!
//! # Features
//!
//! - Card initialization (MMC, SDSC, SDHC, SDXC)
//! - Read/Write operations (single block and multi-block)
//! - Card identification (CID, CSD)
//! - Bus width configuration (1-bit, 4-bit)
//! - High-speed mode support

#![no_std]
#![no_main]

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

mod card;
mod mmc_cmd;
mod host;

use common::error::Error;
use common::{Endpoint, RawMessage};
use common::info;
use servers_common::run_server;
use card::MmcCard;
use host::MmcHost;

/// MMC endpoint
pub const MMC_ENDPOINT: Endpoint = Endpoint::new(0x61);

/// MMC operations
const MMC_OP_INIT: u32 = 0x0001;
const MMC_OP_READ: u32 = 0x0002;
const MMC_OP_WRITE: u32 = 0x0003;
const MMC_OP_ERASE: u32 = 0x0004;
const MMC_OP_STATUS: u32 = 0x0005;
const MMC_OP_INFO: u32 = 0x0006;
const MMC_OP_SET_BUS_WIDTH: u32 = 0x0007;
const MMC_OP_SWITCH: u32 = 0x0008;

/// Maximum number of cards
const MAX_MMC_CARDS: usize = 4;

/// Card type
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CardType {
    /// No card
    None,
    /// MMC card
    Mmc,
    /// Standard capacity SD card
    Sd,
    /// High capacity SD card
    Sdhc,
    /// Extended capacity SD card
    Sdxc,
}

impl CardType {
    pub fn to_str(&self) -> &'static str {
        match self {
            CardType::None => "none",
            CardType::Mmc => "MMC",
            CardType::Sd => "SD",
            CardType::Sdhc => "SDHC",
            CardType::Sdxc => "SDXC",
        }
    }
}

/// MMC state
struct MmcState {
    /// Host controller
    host: Option<MmcHost>,
    /// Inserted cards
    cards: [Option<MmcCard>; MAX_MMC_CARDS],
    /// Number of cards
    card_count: usize,
    /// Is initialized
    initialized: bool,
}

impl MmcState {
    pub const fn new() -> Self {
        Self {
            host: None,
            cards: [const { None }; MAX_MMC_CARDS],
            card_count: 0,
            initialized: false,
        }
    }
    
    /// Add a card
    fn add_card(&mut self, card: MmcCard) -> Option<usize> {
        for i in 0..MAX_MMC_CARDS {
            if self.cards[i].is_none() {
                self.cards[i] = Some(card);
                self.card_count += 1;
                return Some(i);
            }
        }
        None
    }
    
    /// Remove a card
    fn remove_card(&mut self, slot: usize) -> bool {
        if slot >= MAX_MMC_CARDS {
            return false;
        }
        if self.cards[slot].is_some() {
            self.cards[slot] = None;
            self.card_count -= 1;
            return true;
        }
        false
    }
}

static mut MMC_STATE: MmcState = MmcState::new();

/// Initialize MMC/SD subsystem
fn mmc_init() {
    info!("mmc: MMC/SD subsystem initializing");
    
    unsafe {
        MMC_STATE = MmcState::new();
        
        // Initialize host controller
        let mut host = MmcHost::new();
        
        if host.probe().is_ok() {
            MMC_STATE.host = Some(host);
            
            // Try to detect and initialize cards
            let count = detect_cards();
            info!("mmc: detected {} cards", count);
            
            MMC_STATE.initialized = true;
        } else {
            info!("mmc: no MMC/SD host controller found");
        }
    }
}

/// Detect and initialize cards
fn detect_cards() -> usize {
    unsafe {
        if let Some(ref mut host) = MMC_STATE.host {
            // Try card detection
            if host.detect_card() {
                info!("mmc: card detected");
                
                // Try different initialization sequences
                if let Some(card) = MmcCard::init(host) {
                    if let Some(slot) = MMC_STATE.add_card(card) {
                        info!("mmc: card initialized in slot {}", slot);
                        return 1;
                    }
                }
            }
        }
    }
    0
}

/// Message handler
fn handle(msg: &mut RawMessage) -> Option<RawMessage> {
    let mut reply = RawMessage::zeroed();
    let call = msg.m_type();
    
    match call {
        MMC_OP_INIT => {
            mmc_init();
            reply.set_m_type(MMC_OP_INIT);
            reply.set_u32(4, if unsafe { MMC_STATE.initialized } { 1 } else { 0 });
        }
        
        MMC_OP_READ => {
            let card_idx = msg.get_u32(4) as usize;
            let lba = msg.get_u64(8);
            let count = msg.get_u32(16) as usize;
            let buf_ptr = msg.get_u32(20) as usize;
            
            if card_idx >= MAX_MMC_CARDS {
                reply.set_m_type(MMC_OP_READ);
                reply.set_u32(4, 0xFFFFFFFF);
                return Some(reply);
            }
            
            unsafe {
                if let Some(ref mut host) = MMC_STATE.host {
                    if let Some(ref mut card) = MMC_STATE.cards[card_idx] {
                        let buf = core::slice::from_raw_parts_mut(buf_ptr as *mut u8, count);
                        match card.read(host, lba, buf) {
                            Ok(n) => {
                                reply.set_m_type(MMC_OP_READ);
                                reply.set_u32(4, n as u32);
                            }
                            Err(e) => {
                                reply.set_m_type(MMC_OP_READ);
                                reply.set_u32(4, 0xFFFFFFFF);
                                reply.set_u32(8, e as u32);
                            }
                        }
                    } else {
                        reply.set_m_type(MMC_OP_READ);
                        reply.set_u32(4, 0xFFFFFFFF);
                        reply.set_u32(8, Error::NoEnt.errno() as u32);
                    }
                } else {
                    reply.set_m_type(MMC_OP_READ);
                    reply.set_u32(4, 0xFFFFFFFF);
                    reply.set_u32(8, Error::NoDev.errno() as u32);
                }
            }
        }
        
        MMC_OP_WRITE => {
            let card_idx = msg.get_u32(4) as usize;
            let lba = msg.get_u64(8);
            let count = msg.get_u32(16) as usize;
            let buf_ptr = msg.get_u32(20) as usize;
            
            if card_idx >= MAX_MMC_CARDS {
                reply.set_m_type(MMC_OP_WRITE);
                reply.set_u32(4, 0xFFFFFFFF);
                return Some(reply);
            }
            
            unsafe {
                if let Some(ref mut host) = MMC_STATE.host {
                    if let Some(ref mut card) = MMC_STATE.cards[card_idx] {
                        let buf = core::slice::from_raw_parts(buf_ptr as *const u8, count);
                        match card.write(host, lba, buf) {
                            Ok(n) => {
                                reply.set_m_type(MMC_OP_WRITE);
                                reply.set_u32(4, n as u32);
                            }
                            Err(e) => {
                                reply.set_m_type(MMC_OP_WRITE);
                                reply.set_u32(4, 0xFFFFFFFF);
                                reply.set_u32(8, e as u32);
                            }
                        }
                    } else {
                        reply.set_m_type(MMC_OP_WRITE);
                        reply.set_u32(4, 0xFFFFFFFF);
                        reply.set_u32(8, Error::NoEnt.errno() as u32);
                    }
                } else {
                    reply.set_m_type(MMC_OP_WRITE);
                    reply.set_u32(4, 0xFFFFFFFF);
                    reply.set_u32(8, Error::NoDev.errno() as u32);
                }
            }
        }
        
        MMC_OP_ERASE => {
            let card_idx = msg.get_u32(4) as usize;
            let start = msg.get_u64(8);
            let end = msg.get_u64(16);
            
            if card_idx >= MAX_MMC_CARDS {
                reply.set_m_type(MMC_OP_ERASE);
                reply.set_u32(4, 0xFFFFFFFF);
                return Some(reply);
            }
            
            unsafe {
                if let Some(ref mut host) = MMC_STATE.host {
                    if let Some(ref mut card) = MMC_STATE.cards[card_idx] {
                        match card.erase(host, start, end) {
                            Ok(_) => {
                                reply.set_m_type(MMC_OP_ERASE);
                                reply.set_u32(4, 0);
                            }
                            Err(e) => {
                                reply.set_m_type(MMC_OP_ERASE);
                                reply.set_u32(4, e as u32);
                            }
                        }
                    } else {
                        reply.set_m_type(MMC_OP_ERASE);
                        reply.set_u32(4, Error::NoEnt.errno() as u32);
                    }
                } else {
                    reply.set_m_type(MMC_OP_ERASE);
                    reply.set_u32(4, Error::NoDev.errno() as u32);
                }
            }
        }
        
        MMC_OP_STATUS => {
            let card_idx = msg.get_u32(4) as usize;
            
            if card_idx >= MAX_MMC_CARDS {
                reply.set_m_type(MMC_OP_STATUS);
                reply.set_u32(4, 0xFFFFFFFF);
                return Some(reply);
            }
            
            unsafe {
                if let Some(ref mut card) = MMC_STATE.cards[card_idx] {
                    let status = card.get_status();
                    reply.set_m_type(MMC_OP_STATUS);
                    reply.set_u32(4, status);
                } else {
                    reply.set_m_type(MMC_OP_STATUS);
                    reply.set_u32(4, 0xFFFFFFFF);
                }
            }
        }
        
        MMC_OP_INFO => {
            let card_idx = msg.get_u32(4) as usize;
            
            if card_idx >= MAX_MMC_CARDS {
                reply.set_m_type(MMC_OP_INFO);
                reply.set_u32(4, 0xFFFFFFFF);
                return Some(reply);
            }
            
            unsafe {
                if let Some(ref card) = MMC_STATE.cards[card_idx] {
                    reply.set_m_type(MMC_OP_INFO);
                    reply.set_u32(4, card.card_type() as u32);
                    reply.set_u64(8, card.block_count());
                    reply.set_u32(16, card.block_size());
                    reply.set_u64(24, card.capacity());
                } else {
                    reply.set_m_type(MMC_OP_INFO);
                    reply.set_u32(4, 0xFFFFFFFF);
                }
            }
        }
        
        MMC_OP_SET_BUS_WIDTH => {
            let card_idx = msg.get_u32(4) as usize;
            let width = msg.get_u32(8) as u8;
            
            if card_idx >= MAX_MMC_CARDS {
                reply.set_m_type(MMC_OP_SET_BUS_WIDTH);
                reply.set_u32(4, 0xFFFFFFFF);
                return Some(reply);
            }
            
            unsafe {
                if let Some(ref mut host) = MMC_STATE.host {
                    if let Some(ref mut card) = MMC_STATE.cards[card_idx] {
                        match card.set_bus_width(host, width) {
                            Ok(_) => {
                                reply.set_m_type(MMC_OP_SET_BUS_WIDTH);
                                reply.set_u32(4, 0);
                            }
                            Err(e) => {
                                reply.set_m_type(MMC_OP_SET_BUS_WIDTH);
                                reply.set_u32(4, e as u32);
                            }
                        }
                    } else {
                        reply.set_m_type(MMC_OP_SET_BUS_WIDTH);
                        reply.set_u32(4, Error::NoEnt.errno() as u32);
                    }
                } else {
                    reply.set_m_type(MMC_OP_SET_BUS_WIDTH);
                    reply.set_u32(4, Error::NoDev.errno() as u32);
                }
            }
        }
        
        _ => {
            reply.set_m_type(Error::NoSys as u32);
        }
    }
    
    Some(reply)
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("mmc: MMC/SD driver starting (endpoint {:?})", MMC_ENDPOINT);
    mmc_init();
    run_server(handle)
}

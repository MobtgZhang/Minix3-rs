//! Kernel-side interrupt/trap hooks called from the arch stubs.
//!
//! * `page_fault_dispatch` — resolves ring-3 page faults: COW, demand-zero
//!   for the stack and the brk region; kills the process on anything else.
//! * `timer_irq_hook`     — kernel tick + preemption of ring-3 code.
//! * `keyboard_irq_hook`  — keyboard routing (kconsole vs. user mode).



use core::sync::atomic::{AtomicU64, Ordering};

use crate::mm::pmap::{self, PteFlags};
use crate::proc::pcb::State;
use crate::proc::schedule;
use crate::usys;

/// Kernel tick counter (100 Hz from the PIT).
static KTICKS: AtomicU64 = AtomicU64::new(0);

pub fn ticks() -> u64 {
    KTICKS.load(Ordering::Relaxed)
}

// ---------------------------------------------------------------------------
// Page faults (vector 14)
// ---------------------------------------------------------------------------

#[no_mangle]
pub extern "C" fn page_fault_dispatch(cr2: u64, err: u64) -> u64 {
    let present = err & 0x1 != 0;
    let write = err & 0x2 != 0;
    let user = err & 0x4 != 0;

    let slot = schedule::current_idx();
    let pt = pmap::pt_of(slot);
    if pt == 0 {
        common::warn!("fault: slot {} has no address space (addr={:#x})", slot, cr2);
        kill_current(slot);
    }

    // Kernel-mode faults at USER addresses are legitimate: syscall
    // handlers (read/stat/getdents/psinfo...) write user buffers through
    // kernel mode, and after a fork those pages are COW-marked read-only.
    // Detect a genuine user page via the PML4 USER bit (the kernel's own
    // low-VA identity map has no USER bit) and resolve COW / demand-zero
    // exactly like a user fault. Anything else is a real kernel bug.
    if !user && !is_user_page(pt, cr2) {
        panic!("page fault in kernel mode at {:#x} (err={:#x})", cr2, err);
    }

    // 1. Present but not writable → COW.
    if present && write {
        match pmap::handle_cow_fault(cr2 as usize & !0xFFF, pt as usize) {
            Ok(true) => return 0,
            _ => {}
        }
    }

    // 2. Demand-zero regions: user stack, brk heap, and the NULL page.
    //    Mapping the first page read-only lets null-pointer dereferences
    //    yield 0 instead of killing the whole shell.
    let vaddr_page = (cr2 & !0xFFF) as usize;
    if !present || vaddr_page < 0x1000 {
        let target = if vaddr_page < 0x1000 { 0usize } else { vaddr_page };
        let stack_bot = crate::exec::USER_STACK_TOP as usize - 0x4_0000; // 256 KiB stack
        if target >= stack_bot && target < crate::exec::USER_STACK_TOP as usize {
            if map_zero_page(pt, target as u64).is_ok() {
                return 0;
            }
        } else if target < 0x1000 {
            // NULL-page guard: map a single read-only zero page.
            if map_zero_page(pt, 0).is_ok() {
                return 0;
            }
        }
        let brk = usys::brk_of(slot) as usize;
        let brk_base = usys::brk_base_of(slot) as usize;
        if brk_base != 0 && target >= brk_base && target < brk {
            if map_zero_page(pt, target as u64).is_ok() {
                return 0;
            }
        }
    }

    common::warn!(
        "fault: unhandled user fault slot={} addr={:#x} present={} write={}",
        slot,
        cr2,
        present as u8,
        write as u8
    );
    kill_current(slot);
}

/// True when `vaddr` lives in a user page of the address space `pt`:
/// the top-level PML4 entry must carry the USER bit. Used to let
/// kernel-mode faults at user addresses take the COW / demand-zero path.
fn is_user_page(pt: u64, vaddr: u64) -> bool {
    if pt == 0 {
        return false;
    }
    let pml4_idx = ((vaddr >> 39) & 0x1FF) as usize;
    let entry = unsafe { *((pt as *const u64).add(pml4_idx)) };
    entry & pmap::PteFlags::USER != 0
}

fn map_zero_page(pt: u64, addr: u64) -> Result<(), ()> {
    let frame = match crate::mm::alloc_frame() {
        Some(f) => f,
        None => return Err(()),
    };
    unsafe {
        core::ptr::write_bytes(frame as *mut u8, 0, 4096);
    }
    let mut flags = PteFlags::new().with_present().with_writable();
    flags.bits |= PteFlags::USER;
    pmap::map_single_page(pt as usize, addr as usize, frame, flags)
}

/// Kill the current process (SIGSEGV equivalent) and switch away.
/// Never returns to the faulting context.
fn kill_current(slot: usize) -> ! {
    {
        let mut table = crate::proc::procs_lock();
        if let Some(p) = &mut table[slot] {
            p.state = State::Dead;
            p.ticks_used = 139; // 128 + SIGSEGV
        }
        let _ = usys::note_death(slot);
    }
    common::info!("fault: killed slot {}", slot);
    loop {
        schedule::schedule_force();
    }
}

// ---------------------------------------------------------------------------
// Timer (IRQ0)
// ---------------------------------------------------------------------------

/// Called from the irq0 stub with (frame, cs). May preempt ring-3 code by
/// scheduling; returns 0 (the stub always restores and iretqs).
#[no_mangle]
pub extern "C" fn timer_irq_hook(_frame: *const u64, cs: u64) -> u64 {
    let _n = KTICKS.fetch_add(1, Ordering::Relaxed);
    // COM1 input shares the keyboard queue. Polling here wakes a blocked
    // reader even while only the idle task runs; UART IRQ4 is not installed.
    #[cfg(target_arch = "x86_64")]
    usys::poll_serial_input();
    // Preempt user code (RPL3) always; in kernel mode (RPL0) also when a
    // console waiter is pending, so keypresses wake a blocked shell even
    // when only the idle task is runnable.
    if cs & 3 == 3 || crate::usys::console_pending() {
        schedule::schedule();
    }
    0
}

// ---------------------------------------------------------------------------
// Keyboard (IRQ1)
// ---------------------------------------------------------------------------

/// Called from the irq1 stub. Routes scancodes to the kernel console or the
/// user-mode input queue. Must not take the process-table lock.
#[no_mangle]
pub extern "C" fn keyboard_irq_hook(_frame: *const u64) {
    if let Some(sc) = crate::kconsole::read_scancode() {
        if usys::console_user_mode() {
            if let Some(ch) = crate::kconsole::translate_char(sc) {
                usys::console_input(ch);
            }
        } else {
            crate::kconsole::key(sc);
        }
    }
}

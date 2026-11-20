//! Kernel-side interrupt/trap hooks called from the arch stubs.
//!
//! * `page_fault_dispatch` — resolves ring-3 page faults: COW, demand-zero
//!   for the stack and the brk region; kills the process on anything else.
//! * `timer_irq_hook`     — kernel tick + preemption of ring-3 code.
//! * `keyboard_irq_hook`  — keyboard routing (kconsole vs. user mode).



use core::sync::atomic::{AtomicU64, Ordering};

use crate::mm::pmap::{self, PteFlags};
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
    let slot = schedule::current_idx();
    let pt = pmap::pt_of(slot);
    if pt == 0 {
        common::warn!("fault: slot {} has no address space (addr={:#x})", slot, cr2);
        kill_current(slot);
    }

    // Derive (present, write, user). x86 error codes carry them directly;
    // riscv64 passes `scause`, which must be decoded per the privilege
    // spec — and "present" cannot come from the cause at all: it has to
    // be discovered by walking the actual page table.
    #[cfg(target_arch = "riscv64")]
    let (present, write, user) = {
        // Page-fault causes: 0xc = instruction, 0xd = load, 0xf = store
        // (interrupts have bit 63 set and never reach this dispatcher).
        let write = err == 0xF;
        // Interrupted privilege from sstatus.SPP (bit 8): 1 = S-mode
        // trap, 0 = U-mode trap. The handler runs with SPP untouched.
        let spp: u64;
        unsafe {
            core::arch::asm!(
                "csrr {v}, sstatus",
                v = out(reg) spp,
                options(nomem, nostack, preserves_flags)
            );
        }
        let user = spp & (1 << 8) == 0;
        // A valid leaf PTE (any level) means the page is present.
        let present = pmap::walk_leaf(pt, cr2) != 0;
        (present, write, user)
    };
    #[cfg(target_arch = "aarch64")]
    let (present, write, user) = {
        // ESR_EL1 layout: EC = [31:26]; for data aborts ISS bit 6 = WnR
        // (1 = write). "Present" cannot come from the syndrome at all —
        // it has to be discovered by walking the actual page table, like
        // riscv64 above.
        let ec = (err >> 26) & 0x3F;
        let write = matches!(ec, 0x24 | 0x25) && err & (1 << 6) != 0;
        let user = matches!(ec, 0x20 | 0x24);
        let present = pmap::walk_leaf(pt, cr2) != 0;
        (present, write, user)
    };
    #[cfg(not(any(target_arch = "riscv64", target_arch = "aarch64")))]
    let (present, write, user) = (err & 0x1 != 0, err & 0x2 != 0, err & 0x4 != 0);

    // Kernel-mode faults at USER addresses are legitimate: syscall
    // handlers (read/stat/getdents/psinfo...) write user buffers through
    // kernel mode, and after a fork those pages are COW-marked read-only.
    // Detect a genuine user page via the PML4 USER bit (the kernel's own
    // low-VA identity map has no USER bit) and resolve COW / demand-zero
    // exactly like a user fault. Anything else is a real kernel bug.
    if !user && !is_user_page(pt, cr2) {
        // The panic! message below uses format args, which the crash
        // dump cannot recover (`message().as_str()` is None). Print the
        // coordinates directly first — warn! reaches serial before any
        // console work.
        #[cfg(target_arch = "aarch64")]
        {
            let elr: u64;
            let sp: u64;
            unsafe {
                core::arch::asm!("mrs {v}, elr_el1", v = out(reg) elr,
                                 options(nomem, nostack));
                core::arch::asm!("mov {v}, sp", v = out(reg) sp,
                                 options(nomem, nostack));
            }
            common::warn!(
                "fault: kernel-mode abort addr={:#x} err={:#x} elr={:#x} sp={:#x}",
                cr2, err, elr, sp
            );
            // Print every live process context: if the bad PC came from a
            // context-switch `ret` through a seeded context, the poisoned
            // pc/lr shows up here directly.
            {
                let table = crate::proc::procs_lock();
                for (i, p) in table.iter().enumerate() {
                    if let Some(p) = p {
                        let c = &p.context;
                        common::warn!(
                            "fault: slot {} ctx pc={:#x} lr={:#x} sp={:#x} elr={:#x}",
                            i, c.pc, c.lr, c.sp, c.elr
                        );
                    }
                }
            }
            // Dump the raw kernel stack: the saved LR chain names the
            // caller that jumped to the bad address. 64 qwords reach
            // page_fault_entry's 11-slot volatile frame (base ≈ [sp+336]
            // observed live), whose last slot [base+152] holds the
            // faulted context's x30 — the return address of whoever
            // jumped to the bad PC.
            let mut st = [0u64; 64];
            let sp_base = sp as *const u64;
            for (i, s) in st.iter_mut().enumerate() {
                unsafe {
                    *s = core::ptr::read_volatile(sp_base.add(i));
                }
            }
            common::warn!(
                "fault: stack @{:#x}: {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x}",
                sp, st[0], st[1], st[2], st[3], st[4], st[5], st[6], st[7],
                st[8], st[9], st[10], st[11], st[12], st[13], st[14], st[15],
                st[16], st[17], st[18], st[19], st[20], st[21], st[22], st[23],
                st[24], st[25], st[26], st[27], st[28], st[29], st[30], st[31]
            );
            common::warn!(
                "fault: stack2 @{:#x}: {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x} {:x}",
                sp, st[32], st[33], st[34], st[35], st[36], st[37], st[38],
                st[39], st[40], st[41], st[42], st[43], st[44], st[45], st[46],
                st[47], st[48], st[49], st[50], st[51], st[52], st[53], st[54],
                st[55], st[56], st[57], st[58], st[59], st[60], st[61], st[62],
                st[63]
            );
        }
        #[cfg(not(target_arch = "aarch64"))]
        common::warn!(
            "fault: kernel-mode abort addr={:#x} err={:#x}",
            cr2, err
        );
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

/// True when `vaddr` lives in a user page of the address space `pt`.
/// Used to let kernel-mode faults at user addresses take the COW /
/// demand-zero path.
///
/// x86_64: the top-level PML4 entry must carry the USER bit (the kernel's
/// own low-VA identity map has none).
///
/// riscv64: non-leaf (table-pointer) entries carry NO U bit — only leaves
/// do — so a root-level check would always answer "no" and panic on every
/// legitimate kernel-mode access to user memory (syscall write/read
/// buffers, demand-zero brk faults taken in S-mode). Walk to the leaf and
/// check ITS U bit; for not-yet-mapped addresses fall back to the VA
/// range: user images live at 0x24000000 and the user stack just below
/// 0x30000000, while the kernel identity map sits everywhere else.
fn is_user_page(pt: u64, vaddr: u64) -> bool {
    if pt == 0 {
        return false;
    }
    #[cfg(target_arch = "riscv64")]
    {
        let leaf = pmap::walk_leaf(pt, vaddr);
        if leaf != 0 {
            return (leaf & (1 << 4)) != 0; // PTE_U on the leaf
        }
        // Unmapped: plausible user VA? (images at 0x24000000, stack just
        // below 0x30000000 — the only VA hole free of kernel identity
        // mappings; RAM starts at 0x80000000).
        (0x2400_0000..0x3000_0000).contains(&vaddr)
    }
    #[cfg(target_arch = "aarch64")]
    {
        // The LEAF decides, not the root entry: a level-0 entry is a
        // *table descriptor* (`OA | 0b11`) whose bits carry no user
        // information — only the leaf's AP[1] (bit 6) says whether EL0
        // may touch the page. Reading the root entry (x86 PML4 style)
        // would classify every user page as supervisor-only.
        let leaf = pmap::walk_leaf(pt, vaddr);
        if leaf != 0 {
            return pmap::pte_is_user(leaf);
        }
        // Unmapped: plausible user VA? The kernel image and its identity
        // map live at and above 0x4000_0000; user images and stacks live
        // below it (same rationale as the riscv64 heuristic above).
        vaddr < 0x4000_0000
    }
    #[cfg(all(
        not(target_arch = "riscv64"),
        not(target_arch = "aarch64")
    ))]
    {
        let pml4_idx = ((vaddr >> 39) & 0x1FF) as usize;
        let entry = unsafe { *((pt as *const u64).add(pml4_idx)) };
        pmap::pte_is_user(entry)
    }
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
    usys::mark_dead(&mut crate::proc::procs_lock()[..], slot, 128 + 11);
    common::info!("fault: killed slot {}", slot);
    loop {
        schedule::schedule_force();
    }
}

/// A synchronous exception that is NOT a page fault (e.g. an illegal
/// instruction) reached the trap dispatcher. Retrying the faulting
/// instruction would loop forever, so the only sane outcomes are: kill
/// the offending process (user mode) or halt with a crash dump (kernel
/// mode). `pc` is the trapping program counter, `cause` the raw trap
/// cause (`scause` on riscv64).
#[no_mangle]
pub extern "C" fn illegal_exception_dispatch(pc: u64, cause: u64, from_user: bool) -> u64 {
    if from_user {
        let slot = schedule::current_idx();
        common::warn!(
            "fault: slot {} illegal exception cause={} pc={:#x}",
            slot, cause, pc
        );
        kill_current(slot);
    }
    panic!("illegal exception in kernel mode cause={} pc={:#x}", cause, pc);
}

// ---------------------------------------------------------------------------
// Timer (IRQ0)
// ---------------------------------------------------------------------------

/// Called from the irq0 stub with (frame, cs). May preempt ring-3 code by
/// scheduling; returns 0 (the stub always restores and iretqs).
#[no_mangle]
pub extern "C" fn timer_irq_hook(_frame: *const u64, cs: u64) -> u64 {
    KTICKS.fetch_add(1, Ordering::Relaxed);
    usys::poll_serial_input();
    // Non-x86: the virtio-keyboard is polled on the timer tick (the GIC/
    // PLIC lines are not routed; the poll drains the eventq used ring).
    #[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
    crate::virtinput::poll();
    if cs & 3 == 3 || (schedule::current_idx() == 0 && usys::console_pending()) {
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
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
pub extern "C" fn keyboard_irq_hook(_frame: *const u64) {
    if let Some(sc) = crate::kconsole::read_scancode() {
        crate::keyboard::ps2(sc);
    }
}

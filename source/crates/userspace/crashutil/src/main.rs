//! Crash Dump Analysis Utility
//!
//! This utility reads and analyzes kernel crash dumps from:
//! 1. A file (dump file or /dev/crashdump)
//! 2. Memory at a fixed physical address
//!
//! # Usage
//!
//! ```bash
//! # Analyze a crash dump file
//! crashutil /var/crash/kernel.dump
//!
//! # Read from device
//! crashutil -d /dev/crashdump
//!
//! # Show raw dump
//! crashutil -r /var/crash/kernel.dump
//!
//! # Export as JSON
//! crashutil --json /var/crash/kernel.dump
//! ```

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Crash dump magic number
const CRASHDUMP_MAGIC: u64 = 0xDEADBEEF_DEADC0DE;

/// Crash dump version
const CRASHDUMP_VERSION: u32 = 2;

/// Maximum stack frames
const MAX_STACK_FRAMES: usize = 32;

/// Maximum memory regions
const MAX_MEMORY_REGIONS: usize = 32;

/// Crash dump header (must match kernel definition)
#[repr(C)]
struct CrashDumpHeader {
    magic: u64,
    version: u32,
    panic_message: [u8; 256],
    file: [u8; 128],
    line: u32,
    timestamp: u64,
    registers: CrashRegisters,
    stack_frames: [u64; MAX_STACK_FRAMES],
    num_frames: usize,
    kernel_info: KernelInfo,
    memory_map: MemoryMap,
    cr0: u64,
    cr2: u64,
    cr3: u64,
    cr4: u64,
    build_info_offset: u32,
    reserved: [u32; 15],
}

#[repr(C)]
struct CrashRegisters {
    rax: u64, rbx: u64, rcx: u64, rdx: u64,
    rsi: u64, rdi: u64, rbp: u64, rsp: u64,
    r8: u64, r9: u64, r10: u64, r11: u64,
    r12: u64, r13: u64, r14: u64, r15: u64,
    rip: u64, rflags: u64,
    cs: u64, ss: u64, ds: u64, es: u64, fs: u64, gs: u64,
}

#[repr(C)]
struct KernelInfo {
    version: [u8; 32],
    build_date: [u8; 32],
    build_time: [u8; 32],
    compiler: [u8; 32],
    git_hash: [u8; 16],
    arch: [u8; 16],
    num_cpus: u32,
    phys_mem_size: u64,
    kernel_start: u64,
    kernel_end: u64,
}

#[repr(C)]
struct MemoryRegion {
    start: u64,
    size: u64,
    mem_type: u32,
    flags: u32,
}

#[repr(C)]
struct MemoryMap {
    regions: [MemoryRegion; MAX_MEMORY_REGIONS],
    num_regions: usize,
}

/// Memory type names
fn mem_type_name(t: u32) -> &'static str {
    match t {
        0 => "Reserved",
        1 => "Usable RAM",
        2 => "ACPI Reclaimable",
        3 => "ACPI NVS",
        4 => "Bad Memory",
        _ => "Unknown",
    }
}

/// Read crash dump from file
fn read_crash_dump(path: &Path) -> Result<CrashDumpHeader, String> {
    let mut file = File::open(path).map_err(|e| format!("Failed to open {}: {}", path.display(), e))?;

    let mut header = CrashDumpHeader {
        magic: 0,
        version: 0,
        panic_message: [0; 256],
        file: [0; 128],
        line: 0,
        timestamp: 0,
        registers: CrashRegisters {
            rax: 0, rbx: 0, rcx: 0, rdx: 0,
            rsi: 0, rdi: 0, rbp: 0, rsp: 0,
            r8: 0, r9: 0, r10: 0, r11: 0,
            r12: 0, r13: 0, r14: 0, r15: 0,
            rip: 0, rflags: 0,
            cs: 0, ss: 0, ds: 0, es: 0, fs: 0, gs: 0,
        },
        stack_frames: [0; MAX_STACK_FRAMES],
        num_frames: 0,
        kernel_info: KernelInfo {
            version: [0; 32],
            build_date: [0; 32],
            build_time: [0; 32],
            compiler: [0; 32],
            git_hash: [0; 16],
            arch: [0; 16],
            num_cpus: 0,
            phys_mem_size: 0,
            kernel_start: 0,
            kernel_end: 0,
        },
        memory_map: MemoryMap {
            regions: [MemoryRegion { start: 0, size: 0, mem_type: 0, flags: 0 }; MAX_MEMORY_REGIONS],
            num_regions: 0,
        },
        cr0: 0,
        cr2: 0,
        cr3: 0,
        cr4: 0,
        build_info_offset: 0,
        reserved: [0; 15],
    };

    // Read header
    let size = std::mem::size_of::<CrashDumpHeader>();
    let buffer = unsafe {
        let ptr = &mut header as *mut CrashDumpHeader as *mut u8;
        std::slice::from_raw_parts_mut(ptr, size)
    };

    file.read_exact(buffer).map_err(|e| format!("Failed to read crash dump: {}", e))?;

    Ok(header)
}

/// Print crash dump analysis
fn print_analysis(header: &CrashDumpHeader) {
    // Check magic
    if header.magic != CRASHDUMP_MAGIC {
        eprintln!("ERROR: Invalid crash dump magic: {:#018x}", header.magic);
        return;
    }

    println!("================================================================================");
    println!("                         KERNEL CRASH DUMP ANALYSIS");
    println!("================================================================================");
    println!();

    // Kernel info
    println!("--- KERNEL INFORMATION ---");
    let version = String::from_utf8_lossy(&header.kernel_info.version);
    let arch = String::from_utf8_lossy(&header.kernel_info.arch);
    let build_date = String::from_utf8_lossy(&header.kernel_info.build_date);
    let build_time = String::from_utf8_lossy(&header.kernel_info.build_time);
    let compiler = String::from_utf8_lossy(&header.kernel_info.compiler);

    println!("Kernel Version: {}", version.trim());
    println!("Architecture:   {}", arch.trim());
    println!("Build Date:     {} {}", build_date.trim(), build_time.trim());
    println!("Compiler:       {}", compiler.trim());
    println!("CPUs:           {}", header.kernel_info.num_cpus);
    println!("Memory:         {} bytes ({} GB)",
        header.kernel_info.phys_mem_size,
        header.kernel_info.phys_mem_size / (1024 * 1024 * 1024));
    println!("Kernel Start:   {:#018x}", header.kernel_info.kernel_start);
    println!("Kernel End:     {:#018x}", header.kernel_info.kernel_end);
    println!();

    // Crash info
    println!("--- CRASH INFORMATION ---");
    let panic_msg = String::from_utf8_lossy(&header.panic_message);
    let file = String::from_utf8_lossy(&header.file);
    let timestamp = format_timestamp(header.timestamp);

    println!("Panic Message:  {}", panic_msg.trim());
    println!("Location:       {}:{}", file.trim(), header.line);
    println!("Timestamp:      {}", timestamp);
    println!();

    // CPU registers
    println!("--- CPU REGISTERS ---");
    let r = &header.registers;
    println!("General Purpose:");
    println!("  RAX = {:#018x}  RBX = {:#018x}  RCX = {:#018x}  RDX = {:#018x}",
        r.rax, r.rbx, r.rcx, r.rdx);
    println!("  RSI = {:#018x}  RDI = {:#018x}  RBP = {:#018x}  RSP = {:#018x}",
        r.rsi, r.rdi, r.rbp, r.rsp);
    println!("  R8  = {:#018x}  R9  = {:#018x}  R10 = {:#018x}  R11 = {:#018x}",
        r.r8, r.r9, r.r10, r.r11);
    println!("  R12 = {:#018x}  R13 = {:#018x}  R14 = {:#018x}  R15 = {:#018x}",
        r.r12, r.r13, r.r14, r.r15);
    println!();
    println!("Instruction Pointer:");
    println!("  RIP    = {:#018x}", r.rip);
    println!("  RFLAGS = {:#018x}  (", r.rflags);
    if r.rflags & 0x0001 != 0 { print!("CF "); }
    if r.rflags & 0x0004 != 0 { print!("PF "); }
    if r.rflags & 0x0040 != 0 { print!("ZF "); }
    if r.rflags & 0x0080 != 0 { print!("SF "); }
    if r.rflags & 0x0100 != 0 { print!("TF "); }
    if r.rflags & 0x0200 != 0 { print!("IF "); }
    if r.rflags & 0x0400 != 0 { print!("DF "); }
    if r.rflags & 0x0800 != 0 { print!("OF "); }
    println!(")");
    println!();
    println!("Segment Registers:");
    println!("  CS = {:#06x}  SS = {:#06x}  DS = {:#06x}  ES = {:#06x}  FS = {:#06x}  GS = {:#06x}",
        r.cs, r.ss, r.ds, r.es, r.fs, r.gs);
    println!();
    println!("Control Registers:");
    println!("  CR0 = {:#018x}", header.cr0);
    println!("  CR2 = {:#018x}  (Page Fault Address)", header.cr2);
    println!("  CR3 = {:#018x}  (Page Table Root)", header.cr3);
    println!("  CR4 = {:#018x}", header.cr4);
    println!();

    // Stack trace
    println!("--- STACK TRACE ---");
    if header.num_frames == 0 {
        println!("  (No stack trace available)");
    } else {
        for i in 0..header.num_frames.min(MAX_STACK_FRAMES) {
            println!("  #{:02$}  {:#018x}", i, header.stack_frames[i], i);
        }
    }
    println!();

    // Memory map
    println!("--- MEMORY MAP ---");
    for i in 0..header.memory_map.num_regions.min(MAX_MEMORY_REGIONS) {
        let region = &header.memory_map.regions[i];
        println!("  Region {}: {:#018x} - {:#018x} ({} bytes, {})",
            i,
            region.start,
            region.start + region.size,
            region.size,
            mem_type_name(region.mem_type));
    }
    println!();

    println!("================================================================================");
    println!("                              END OF ANALYSIS");
    println!("================================================================================");
}

/// Format timestamp
fn format_timestamp(ts: u64) -> String {
    // Assume timestamp is in seconds since boot (or epoch)
    // For now, just print as hex
    format!("{} (boot time or epoch)", ts)
}

/// Print raw dump
fn print_raw_dump(header: &CrashDumpHeader) {
    println!("CRASH DUMP RAW DATA");
    println!("===================");
    println!();
    println!("Magic:     {:#018x}", header.magic);
    println!("Version:   {}", header.version);
    println!("Timestamp: {}", header.timestamp);
    println!();
    println!("Panic message: {:?}", String::from_utf8_lossy(&header.panic_message));
    println!("Location file: {:?}", String::from_utf8_lossy(&header.file));
    println!("Location line: {}", header.line);
    println!();
    println!("Registers: {:?}", header.registers);
    println!();
    println!("CR0: {:#018x}", header.cr0);
    println!("CR2: {:#018x}", header.cr2);
    println!("CR3: {:#018x}", header.cr3);
    println!("CR4: {:#018x}", header.cr4);
}

/// Print usage
fn print_usage() {
    println!("crashutil - Kernel crash dump analysis utility");
    println!();
    println!("Usage:");
    println!("  crashutil [options] <dump-file>");
    println!();
    println!("Options:");
    println!("  -r, --raw      Show raw dump data");
    println!("  -h, --help     Show this help");
    println!();
    println!("Examples:");
    println!("  crashutil /var/crash/kernel.dump");
    println!("  crashutil -r /var/crash/kernel.dump");
}

fn main() {
    let args: Vec<String> = std::env::args().collect();

    if args.len() < 2 {
        print_usage();
        std::process::exit(1);
    }

    let mut raw_mode = false;
    let mut dump_path = None;

    for arg in &args[1..] {
        match arg.as_str() {
            "-r" | "--raw" => raw_mode = true,
            "-h" | "--help" => {
                print_usage();
                std::process::exit(0);
            }
            _ => dump_path = Some(Path::new(arg)),
        }
    }

    let path = dump_path.expect("No dump file specified");

    match read_crash_dump(path) {
        Ok(header) => {
            if raw_mode {
                print_raw_dump(&header);
            } else {
                print_analysis(&header);
            }
        }
        Err(e) => {
            eprintln!("Error: {}", e);
            std::process::exit(1);
        }
    }
}

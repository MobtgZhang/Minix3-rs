//! Clock driver – user-mode time service with RTC support.
//!
//! Provides wall-clock time from the CMOS RTC and monotonic ticks since boot.
//!
//! * `CLOCK_GETTIME` – returns the wall-clock time in seconds since epoch.
//! * `CLOCK_GETUPTIME` – returns monotonic ticks since boot.
//! * `CLOCK_GETBOOTTIME` – returns boot time reference.
//! * `CLOCK_SETTIME` – adjusts the RTC clock.
//! * `CLOCK_TIMER_TICK` – increment the tick counter (called from IRQ handler).

#![no_std]
#![no_main]
#![allow(dead_code)]

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        unsafe { unsafe {
core::arch::asm!("hlt", options(nomem, nostack, preserves_flags))
    }; }
    #[cfg(target_arch = "aarch64")]
        unsafe { unsafe {
core::arch::asm!("wfi", options(nomem, nostack, preserves_flags))
    }; }
    #[cfg(target_arch = "riscv64")]
        unsafe { unsafe {
core::arch::asm!("wfi", options(nomem, nostack, preserves_flags))
    }; }
    #[cfg(target_arch = "loongarch64")]
        unsafe { unsafe {
core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags))
    }; }
    }
}

use common::error::Error;
use common::{Endpoint, RawMessage};
use common::info;
use servers_common::run_server;

const CLOCK_ENDPOINT: Endpoint = Endpoint::new(common::consts::CLOCK_ENDPOINT);

const CLOCK_GETTIME: u32 = 0x0001;
const CLOCK_GETUPTIME: u32 = 0x0002;
const CLOCK_GETBOOTTIME: u32 = 0x0003;
const CLOCK_SETTIME: u32 = 0x0004;
const CLOCK_SETALARM: u32 = 0x0005;
const CLOCK_TIMER_TICK: u32 = 0x0006;

// RTC I/O ports
const RTC_INDEX: u16 = 0x70;   // RTC address register
const RTC_DATA: u16 = 0x71;    // RTC data register

// RTC registers
const RTC_SECONDS: u8 = 0x00;
const RTC_MINUTES: u8 = 0x02;
const RTC_HOURS: u8 = 0x04;
const RTC_DAY_OF_MONTH: u8 = 0x07;
const RTC_MONTH: u8 = 0x08;
const RTC_YEAR: u8 = 0x09;
const RTC_CENTURY: u8 = 0x32;
const RTC_REG_A: u8 = 0x0A;
const RTC_REG_B: u8 = 0x0B;
const RTC_REG_C: u8 = 0x0C;
const RTC_REG_D: u8 = 0x0D;

// RTC register A bits
const RTC_UPDATE_IN_PROGRESS: u8 = 0x80;

// RTC register B bits
const RTC_24H: u8 = 0x02;
const RTC_BCD: u8 = 0x04;

// NTP epoch: January 1, 1970 00:00:00 UTC
// We need to compute seconds from RTC time to this epoch
const SECONDS_PER_MINUTE: u64 = 60;
const SECONDS_PER_HOUR: u64 = 3600;
const SECONDS_PER_DAY: u64 = 86400;
const DAYS_PER_YEAR: u64 = 365;
const DAYS_PER_LEAP_YEAR: u64 = 366;

// Days in each month (non-leap year)
const DAYS_IN_MONTH: [u32; 12] = [
    31, // January
    28, // February
    31, // March
    30, // April
    31, // May
    30, // June
    31, // July
    31, // August
    30, // September
    31, // October
    30, // November
    31, // December
];

/// Tick counter incremented by timer interrupt handler
static mut TICKS: u64 = 0;

/// Boot time reference (first observed kernel ticks value)
static mut BOOTTIME_TICKS: u64 = 0;

/// Read a byte from an I/O port.
#[inline(always)]
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
unsafe fn inb(port: u16) -> u8 {
    let value: u8;
    unsafe {
core::arch::asm!(
        "inb %dx, %al",
        out("al") value,
        in("dx") port,
        options(att_syntax, nomem, nostack, preserves_flags)
    )
    };
    value
}

/// Non-x86 builds have no port I/O; reads behave like an absent device.
#[inline(always)]
#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
unsafe fn inb(_port: u16) -> u8 {
    0xFF
}

/// Write a byte to an I/O port.
#[inline(always)]
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
unsafe fn outb(port: u16, value: u8) {
    unsafe {
core::arch::asm!(
        "outb %al, %dx",
        in("dx") port,
        in("al") value,
        options(att_syntax, nomem, nostack, preserves_flags)
    )
    };
}

/// Non-x86 builds have no port I/O; writes are dropped.
#[inline(always)]
#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
unsafe fn outb(_port: u16, _value: u8) {}

/// Read a CMOS/RTC register.
fn rtc_read(reg: u8) -> u8 {
    unsafe {
        outb(RTC_INDEX, reg);
        inb(RTC_DATA)
    }
}

/// Write a value to a CMOS/RTC register.
fn rtc_write(reg: u8, val: u8) {
    unsafe {
        outb(RTC_INDEX, reg);
        outb(RTC_DATA, val);
    }
}

/// Check if the RTC is in BCD mode.
fn rtc_is_bcd() -> bool {
    let reg_b = rtc_read(RTC_REG_B);
    (reg_b & RTC_BCD) != 0
}

/// Check if the RTC is in 24-hour mode.
fn rtc_is_24h() -> bool {
    let reg_b = rtc_read(RTC_REG_B);
    (reg_b & RTC_24H) != 0
}

/// Convert BCD to binary.
fn bcd_to_binary(bcd: u8) -> u8 {
    ((bcd >> 4) * 10) + (bcd & 0x0F)
}

/// Convert binary to BCD.
fn binary_to_bcd(bin: u8) -> u8 {
    ((bin / 10) << 4) | (bin % 10)
}

/// Check if a year is a leap year.
fn is_leap_year(year: u32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

/// Get the number of days in a month for a given year.
fn days_in_month(month: u32, year: u32) -> u32 {
    if month == 2 && is_leap_year(year) {
        29
    } else {
        DAYS_IN_MONTH[(month - 1) as usize]
    }
}

/// Calculate the number of days since January 1, 1970.
fn days_since_epoch(year: u32, month: u32, day: u32) -> u64 {
    let mut days = 0u64;

    // Add days for complete years since 1970
    for y in 1970..year {
        if is_leap_year(y) {
            days += DAYS_PER_LEAP_YEAR;
        } else {
            days += DAYS_PER_YEAR;
        }
    }

    // Add days for complete months in the current year
    for m in 1..month {
        days += days_in_month(m, year) as u64;
    }

    // Add days in the current month (day is 1-indexed)
    days += (day - 1) as u64;

    days
}

/// Calculate the number of seconds since the Unix epoch.
fn rtc_to_epoch() -> u64 {
    let bcd_mode = rtc_is_bcd();
    let hour_24 = rtc_is_24h();

    // Read RTC values
    let second = if bcd_mode { bcd_to_binary(rtc_read(RTC_SECONDS)) } else { rtc_read(RTC_SECONDS) };
    let minute = if bcd_mode { bcd_to_binary(rtc_read(RTC_MINUTES)) } else { rtc_read(RTC_MINUTES) };
    let hour = if bcd_mode { bcd_to_binary(rtc_read(RTC_HOURS)) } else { rtc_read(RTC_HOURS) };
    let day = if bcd_mode { bcd_to_binary(rtc_read(RTC_DAY_OF_MONTH)) } else { rtc_read(RTC_DAY_OF_MONTH) };
    let month = if bcd_mode { bcd_to_binary(rtc_read(RTC_MONTH)) } else { rtc_read(RTC_MONTH) };
    let year_bcd = if bcd_mode { bcd_to_binary(rtc_read(RTC_YEAR)) } else { rtc_read(RTC_YEAR) };

    // Read century (if available)
    let century = if bcd_mode {
        bcd_to_binary(rtc_read(RTC_CENTURY))
    } else {
        rtc_read(RTC_CENTURY)
    };

    // Combine to full year (century * 100 + year_in_century)
    let year = (century as u16 * 100) + (year_bcd as u16);

    // Validate date components
    if year < 1970 || year > 2099 || month < 1 || month > 12 {
        return 0;
    }

    // Convert hour to 24-hour format if necessary
    let hour_24_val = if hour_24 {
        hour
    } else {
        // 12-hour mode: bit 7 indicates PM
        if hour & 0x80 != 0 {
            ((hour & 0x7F) % 12) + 12
        } else {
            hour % 12
        }
    };

    // Calculate total days since epoch
    let days = days_since_epoch(year as u32, month as u32, day as u32);

    // Calculate total seconds
    days * SECONDS_PER_DAY
        + (hour_24_val as u64) * SECONDS_PER_HOUR
        + (minute as u64) * SECONDS_PER_MINUTE
        + second as u64
}

/// Write the current time back to RTC.
fn set_rtc_from_epoch(seconds: u64) {
    let bcd_mode = rtc_is_bcd();
    let _hour_24 = rtc_is_24h();

    // Convert epoch to date/time components
    let mut remaining = seconds;

    // Calculate hours, minutes, seconds
    let second = (remaining % 60) as u8;
    remaining /= 60;
    let minute = (remaining % 60) as u8;
    remaining /= 60;
    let hour = (remaining % 24) as u8;
    remaining /= 24;

    // Calculate year, month, day
    let mut year: u32 = 1970;
    let mut days_in_year;

    loop {
        if is_leap_year(year) {
            days_in_year = DAYS_PER_LEAP_YEAR as u64;
        } else {
            days_in_year = DAYS_PER_YEAR as u64;
        }

        if remaining >= days_in_year {
            remaining -= days_in_year;
            year += 1;
        } else {
            break;
        }
    }

    // Find month and day
    let mut month: u32 = 1;
    loop {
        let dim = days_in_month(month, year) as u64;
        if remaining >= dim {
            remaining -= dim;
            month += 1;
        } else {
            break;
        }
    }

    let day = (remaining + 1) as u8; // Day is 1-indexed

    // Convert to BCD if necessary
    let year_in_century = (year % 100) as u8;
    let century = (year / 100) as u8;

    // Write to RTC
    if bcd_mode {
        rtc_write(RTC_SECONDS, binary_to_bcd(second));
        rtc_write(RTC_MINUTES, binary_to_bcd(minute));
        rtc_write(RTC_HOURS, binary_to_bcd(hour));
        rtc_write(RTC_DAY_OF_MONTH, binary_to_bcd(day));
        rtc_write(RTC_MONTH, binary_to_bcd(month as u8));
        rtc_write(RTC_YEAR, binary_to_bcd(year_in_century));
        rtc_write(RTC_CENTURY, binary_to_bcd(century));
    } else {
        rtc_write(RTC_SECONDS, second);
        rtc_write(RTC_MINUTES, minute);
        rtc_write(RTC_HOURS, hour);
        rtc_write(RTC_DAY_OF_MONTH, day);
        rtc_write(RTC_MONTH, month as u8);
        rtc_write(RTC_YEAR, year_in_century);
        rtc_write(RTC_CENTURY, century);
    }
}

/// Get current kernel uptime (in ticks).
fn kernel_ticks() -> u64 {
    let mut msg = RawMessage::zeroed();
    msg.set_m_type(7); // SYS_GETINFO
    msg.set_u32(0, 1); // request = GET_UPTIME
    let _ = libsys::ipc::sendrec(common::Endpoint::new(common::consts::SYSTEM_ENDPOINT), &mut msg);
    msg.get_u32(0) as u64
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    info!("clock: time service starting (endpoint {:?})", CLOCK_ENDPOINT);
    let _ = libsys::ipc::notify(common::Endpoint::new(common::consts::SYSTEM_ENDPOINT));
    run_server(handle)
}

fn handle(msg: &mut RawMessage) -> Option<RawMessage> {
    let mut reply = RawMessage::zeroed();
    let call = msg.m_type();
    match call {
        CLOCK_GETTIME => {
            // Get wall-clock time from RTC
            let epoch = rtc_to_epoch();
            let hz = common::consts::HZ as u64;
            let ticks = unsafe { TICKS };
            let upticks = ticks.saturating_sub(unsafe { BOOTTIME_TICKS });

            // Calculate fractional part (microseconds)
            let frac = ((upticks % hz) * 1_000_000) / hz;

            reply.set_m_type(CLOCK_GETTIME);
            reply.set_u64(4, epoch);
            reply.set_u64(12, frac);
        }
        CLOCK_GETUPTIME => {
            // Get monotonic ticks since boot
            let ticks = unsafe { TICKS };
            reply.set_m_type(CLOCK_GETUPTIME);
            reply.set_u64(4, ticks);
        }
        CLOCK_GETBOOTTIME => {
            // Get boot time reference
            let boottime = unsafe { BOOTTIME_TICKS };
            reply.set_m_type(CLOCK_GETBOOTTIME);
            reply.set_u64(4, boottime);
        }
        CLOCK_SETTIME => {
            // Set the RTC from an epoch value
            let epoch = msg.get_u64(4);
            set_rtc_from_epoch(epoch);
            reply.set_m_type(CLOCK_SETTIME);
            reply.set_u32(4, 0);
        }
        CLOCK_SETALARM => {
            // Set RTC alarm
            let seconds = msg.get_u8(4);
            let minutes = msg.get_u8(5);
            let hours = msg.get_u8(6);

            let bcd_mode = rtc_is_bcd();
            if bcd_mode {
                rtc_write(0x01, binary_to_bcd(seconds));
                rtc_write(0x03, binary_to_bcd(minutes));
                rtc_write(0x05, binary_to_bcd(hours));
            } else {
                rtc_write(0x01, seconds);
                rtc_write(0x03, minutes);
                rtc_write(0x05, hours);
            }

            // Enable alarm interrupt in RTC
            let reg_b = rtc_read(RTC_REG_B);
            rtc_write(RTC_REG_B, reg_b | 0x20);

            reply.set_m_type(CLOCK_SETALARM);
            reply.set_u32(4, 0);
        }
        CLOCK_TIMER_TICK => {
            // Increment tick counter (called from timer interrupt)
            unsafe {
                TICKS += 1;
                if BOOTTIME_TICKS == 0 {
                    BOOTTIME_TICKS = TICKS;
                }
            }
            reply.set_m_type(CLOCK_TIMER_TICK);
            reply.set_u32(4, 0);
        }
        _ => {
            // Fallback: use kernel ticks
            let now = kernel_ticks();
            unsafe {
                if BOOTTIME_TICKS == 0 {
                    BOOTTIME_TICKS = now;
                }
            }
            match call {
                0x0001 => {
                    // CLOCK_GETTIME fallback
                    let hz = common::consts::HZ as u64;
                    let sec = now / hz;
                    let frac = ((now % hz) * 1_000_000) / hz;
                    reply.set_m_type(CLOCK_GETTIME);
                    reply.set_u64(4, sec);
                    reply.set_u64(12, frac);
                }
                0x0002 => {
                    // CLOCK_GETUPTIME fallback
                    reply.set_m_type(CLOCK_GETUPTIME);
                    reply.set_u64(4, now);
                }
                0x0003 => {
                    // CLOCK_GETBOOTTIME fallback
                    reply.set_m_type(CLOCK_GETBOOTTIME);
                    reply.set_u64(4, unsafe { BOOTTIME_TICKS });
                }
                0x0004 => {
                    // CLOCK_SETTIME fallback
                    reply.set_m_type(CLOCK_SETTIME);
                    reply.set_u32(4, 0);
                }
                _ => {
                    reply.set_m_type(Error::NoSys as u32);
                }
            }
        }
    }
    Some(reply)
}

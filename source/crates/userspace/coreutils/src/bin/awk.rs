//! `awk` command implementation
//!
//! Pattern scanning and processing language.

#![no_std]
#![no_main]

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)); }
#[cfg(target_arch = "aarch64")]
unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
#[cfg(target_arch = "riscv64")]
unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
#[cfg(target_arch = "loongarch64")]
unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)); }
    }
}

use core::ffi::CStr;
use log::{error, info};

extern crate alloc;
// Pull in the crate lib so its `#[global_allocator]` is linked into this bin.
extern crate ucoreutils;
use alloc::{vec, boxed::Box, vec::Vec, string::{String, ToString}, format};

// ─── no_std math helpers (libm is unavailable in freestanding userland) ───
fn math_trunc(x: f64) -> f64 {
    // f64 -> i64 casts truncate toward zero (saturating at the extremes).
    x as i64 as f64
}

fn math_sqrt(x: f64) -> f64 {
    if x < 0.0 {
        return f64::NAN;
    }
    if x == 0.0 || x.is_infinite() {
        return x;
    }
    // Newton-Raphson: y_{n+1} = (y_n + x/y_n) / 2
    let mut y = if x < 1.0 { 1.0 } else { x };
    let mut i = 0;
    while i < 40 {
        let next = (y + x / y) / 2.0;
        if (next - y).abs() < 1e-15 * y.abs() {
            return next;
        }
        y = next;
        i += 1;
    }
    y
}

const MATH_PI: f64 = 3.14159265358979323846;

/// Round half away from zero, built on truncation (no libm in no_std).
fn math_wrap(f: fn(f64) -> f64, x: f64) -> f64 {
    f(x)
}

/// Round half away from zero, built on truncation (no libm in no_std).
fn math_round(x: f64) -> f64 {
    let t = math_trunc(x);
    let frac = x - t;
    if frac > 0.5 {
        t + 1.0
    } else if frac < -0.5 {
        t - 1.0
    } else {
        t
    }
}

fn math_sin(mut x: f64) -> f64 {
    // Range-reduce into [-PI, PI] then Taylor series.
    let two_pi = 2.0 * MATH_PI;
    x -= two_pi * math_round(x / two_pi);
    let mut term = x;
    let mut sum = x;
    let x2 = x * x;
    let mut n = 1;
    while n < 15 {
        term *= -x2 / ((2 * n + 1) as f64 * (2 * n) as f64);
        sum += term;
        n += 1;
    }
    sum
}

fn math_cos(x: f64) -> f64 {
    math_sin(x + MATH_PI / 2.0)
}

use common::message::callnr;
use common::{Endpoint, RawMessage};

const VFS: Endpoint = Endpoint::new(0x14);
const TTY: Endpoint = Endpoint::new(0x32);

const O_RDONLY: u32 = 0;

fn write_byte(b: u8) {
    let mut m = RawMessage::zeroed();
    m.set_m_type(0x0004);
    m.set_u32(4, 1);
    m.set_u32(8, 1);
    m.set_u32(12, 0);
    m.write_bytes(16, &[b]);
    let _ = libsys::ipc::sendrec(TTY, &mut m);
}

fn write_str(s: &str) {
    for byte in s.bytes() {
        write_byte(byte);
    }
}

fn write_line(s: &str) {
    write_str(s);
    write_byte(b'\n');
}

fn write_dec(mut n: u64) {
    if n == 0 {
        write_byte(b'0');
        return;
    }
    let mut buf = [0u8; 24];
    let mut i = 0;
    while n > 0 {
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        i += 1;
    }
    while i > 0 {
        i -= 1;
        write_byte(buf[i]);
    }
}

/// Open a file via VFS_OPEN. Path is copied into the message payload
/// (first 47 bytes); flags at slot 48, mode at slot 52.
fn vfs_open(path: &[u8], flags: u32, mode: u32) -> Result<i32, i32> {
    let mut m = RawMessage::zeroed();
    m.set_m_type(callnr::VFS_OPEN);
    let mut buf = [0u8; 48];
    let n = path.len().min(47);
    buf[..n].copy_from_slice(&path[..n]);
    m.write_bytes(0, &buf);
    m.set_u32(48, flags);
    m.set_u32(52, mode);
    if libsys::ipc::sendrec(VFS, &mut m).is_err() {
        return Err(-5);
    }
    let r = m.get_u32(4) as i32;
    if r < 0 { Err(r) } else { Ok(r) }
}

fn vfs_close(fd: i32) -> Result<(), i32> {
    let mut m = RawMessage::zeroed();
    m.set_m_type(callnr::VFS_CLOSE);
    m.set_u32(4, fd as u32);
    if libsys::ipc::sendrec(VFS, &mut m).is_err() {
        return Err(-5);
    }
    Ok(())
}

/// Read from a file via VFS_READ. The data buffer itself is not copied
/// across IPC in this stub; the reply carries the byte count at slot 4.
fn vfs_read(fd: i32, buf: &mut [u8]) -> Result<usize, i32> {
    let mut m = RawMessage::zeroed();
    m.set_m_type(callnr::VFS_READ);
    m.set_u32(4, fd as u32);
    m.set_u32(8, buf.len() as u32);
    if libsys::ipc::sendrec(VFS, &mut m).is_err() {
        return Err(-5);
    }
    let n = m.get_u32(4) as i32;
    if n < 0 { Err(n) } else { Ok(n as usize) }
}

fn exit(code: i32) -> ! {
    // Freestanding runtime: report the status best-effort to PM, then halt.
    let mut m = RawMessage::zeroed();
    m.set_m_type(callnr::PM_EXIT);
    m.set_u32(4, code as u32);
    let _ = libsys::ipc::sendrec(Endpoint::new(0x12), &mut m);
    loop {
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        unsafe { core::arch::asm!("hlt", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "aarch64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "riscv64")]
        unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
    #[cfg(target_arch = "loongarch64")]
        unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)); }
#[cfg(target_arch = "aarch64")]
unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
#[cfg(target_arch = "riscv64")]
unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)); }
#[cfg(target_arch = "loongarch64")]
unsafe { core::arch::asm!("idle 0", options(nomem, nostack, preserves_flags)); }
    }
}

const MAX_FIELDS: usize = 100;
const MAX_LINE: usize = 8192;

/// AWK value
#[derive(Debug, Clone)]
enum AwkValue {
    /// String value
    String(String),
    /// Numeric value
    Number(f64),
    /// Undefined
    Undefined,
}

impl AwkValue {
    pub fn as_str(&self) -> String {
        match self {
            AwkValue::String(s) => s.clone(),
            AwkValue::Number(n) => format!("{}", n),
            AwkValue::Undefined => String::new(),
        }
    }
    
    pub fn as_num(&self) -> f64 {
        match self {
            AwkValue::String(s) => s.parse().unwrap_or(0.0),
            AwkValue::Number(n) => *n,
            AwkValue::Undefined => 0.0,
        }
    }
}

/// AWK field
#[derive(Debug)]
struct AwkField {
    /// Field value
    value: AwkValue,
}

impl AwkField {
    pub fn new(value: AwkValue) -> Self {
        Self { value }
    }
    
    pub fn get(&self) -> AwkValue {
        self.value.clone()
    }
    
    pub fn set(&mut self, value: AwkValue) {
        self.value = value;
    }
}

/// AWK record
#[derive(Debug)]
struct AwkRecord {
    /// Fields
    fields: Vec<AwkField>,
    /// Raw line
    line: Vec<u8>,
    /// Number of fields
    nf: usize,
    /// Record number
    nr: usize,
    /// Field separator
    fs: String,
    /// Output field separator
    ofs: String,
}

impl AwkRecord {
    pub fn new() -> Self {
        Self {
            fields: Vec::new(),
            line: Vec::new(),
            nf: 0,
            nr: 0,
            fs: String::from(" "),
            ofs: String::from(" "),
        }
    }
    
    /// Parse line into fields
    fn parse(&mut self, line: &[u8], fs: &str) {
        self.line = line.to_vec();
        self.fields.clear();
        
        let line_str = unsafe { core::str::from_utf8_unchecked(line) };
        
        if fs.len() == 1 && !fs.chars().next().unwrap().is_ascii_alphanumeric() {
            // Single character separator (not alphanumeric)
            let sep = fs.chars().next().unwrap();
            for field_str in line_str.split(sep) {
                self.fields.push(AwkField::new(AwkValue::String(field_str.to_string())));
            }
        } else {
            // Default whitespace separation
            let mut in_field = false;
            let mut field_start = 0;
            let mut chars = line_str.char_indices().peekable();
            
            while let Some((i, c)) = chars.next() {
                let is_space = c.is_whitespace();
                
                if is_space {
                    if in_field {
                        let field_str = &line_str[field_start..i];
                        self.fields.push(AwkField::new(AwkValue::String(field_str.to_string())));
                        in_field = false;
                    }
                } else {
                    if !in_field {
                        field_start = i;
                        in_field = true;
                    }
                }
            }
            
            if in_field {
                let field_str = &line_str[field_start..];
                self.fields.push(AwkField::new(AwkValue::String(field_str.to_string())));
            }
        }
        
        self.nf = self.fields.len();
    }
    
    /// Get field by index
    fn get_field(&self, index: usize) -> AwkValue {
        if index == 0 {
            AwkValue::String(unsafe { core::str::from_utf8_unchecked(&self.line).to_string() })
        } else if index > 0 && index <= self.nf {
            self.fields[index - 1].get()
        } else {
            AwkValue::Undefined
        }
    }
    
    /// Format record
    fn format(&self) -> String {
        let mut result = String::new();
        
        for (i, field) in self.fields.iter().enumerate() {
            if i > 0 {
                result.push_str(&self.ofs);
            }
            result.push_str(&field.get().as_str());
        }
        
        result
    }
}

/// AWK expression types
#[derive(Debug)]
enum AwkExpr {
    /// String literal
    String(String),
    /// Number literal
    Number(f64),
    /// Variable reference
    Variable(String),
    /// Field reference
    Field(usize),
    /// Binary operation
    Binary(Box<AwkExpr>, AwkOp, Box<AwkExpr>),
    /// Function call
    FuncCall(String, Vec<AwkExpr>),
}

/// AWK operators
#[derive(Debug, Clone, Copy)]
enum AwkOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Equals,
    NotEquals,
    Less,
    Greater,
    LessEq,
    GreaterEq,
    Match,
    NotMatch,
    And,
    Or,
    Not,
    Concat,
}

/// AWK pattern types
#[derive(Debug)]
enum AwkPattern {
    /// Match all
    All,
    /// Begin pattern
    Begin,
    /// End pattern
    End,
    /// Expression pattern
    Expr(AwkExpr),
    /// Regex match
    Regex(String, bool),
}

/// AWK action
#[derive(Debug)]
struct AwkAction {
    /// Print expressions
    print_exprs: Vec<Vec<AwkExpr>>,
    /// Is printf
    is_printf: bool,
    /// Assignment statements
    assignments: Vec<(String, AwkExpr)>,
}

impl AwkAction {
    pub fn new() -> Self {
        Self {
            print_exprs: Vec::new(),
            is_printf: false,
            assignments: Vec::new(),
        }
    }
}

/// AWK rule
#[derive(Debug)]
struct AwkRule {
    /// Pattern
    pattern: AwkPattern,
    /// Action
    action: AwkAction,
}

impl AwkRule {
    pub fn new(pattern: AwkPattern, action: AwkAction) -> Self {
        Self { pattern, action }
    }
}

/// AWK program
#[derive(Debug)]
struct AwkProgram {
    /// Rules
    rules: Vec<AwkRule>,
    /// Variables
    variables: Vec<(String, AwkValue)>,
    /// Field separator
    fs: String,
    /// Output field separator
    ofs: String,
    /// Output record separator
    ors: String,
}

impl AwkProgram {
    pub fn new() -> Self {
        let mut program = Self {
            rules: Vec::new(),
            variables: Vec::new(),
            fs: String::from(" "),
            ofs: String::from(" "),
            ors: String::from("\n"),
        };
        
        // Initialize built-in variables
        program.variables.push((String::from("FS"), AwkValue::String(String::from(" "))));
        program.variables.push((String::from("OFS"), AwkValue::String(String::from(" "))));
        program.variables.push((String::from("ORS"), AwkValue::String(String::from("\n"))));
        program.variables.push((String::from("RS"), AwkValue::String(String::from("\n"))));
        program.variables.push((String::from("NF"), AwkValue::Number(0.0)));
        program.variables.push((String::from("NR"), AwkValue::Number(0.0)));
        program.variables.push((String::from("FNR"), AwkValue::Number(0.0)));
        program.variables.push((String::from("FILENAME"), AwkValue::Undefined));
        
        program
    }
    
    /// Evaluate expression
    fn eval_expr(&self, expr: &AwkExpr, record: &AwkRecord) -> AwkValue {
        match expr {
            AwkExpr::String(s) => AwkValue::String(s.clone()),
            AwkExpr::Number(n) => AwkValue::Number(*n),
            AwkExpr::Variable(name) => {
                // Check built-in variables first
                match name.as_str() {
                    "$0" => AwkValue::String(unsafe { 
                        core::str::from_utf8_unchecked(&record.line).to_string() 
                    }),
                    "$NF" => record.get_field(record.nf),
                    "NF" => AwkValue::Number(record.nf as f64),
                    "NR" => self.get_var("NR"),
                    "FNR" => self.get_var("FNR"),
                    "FS" => self.get_var("FS"),
                    "OFS" => self.get_var("OFS"),
                    "ORS" => self.get_var("ORS"),
                    "RS" => self.get_var("RS"),
                    "FILENAME" => self.get_var("FILENAME"),
                    _ => self.get_var(name),
                }
            }
            AwkExpr::Field(n) => record.get_field(*n),
            AwkExpr::Binary(left, op, right) => {
                let l = self.eval_expr(left, record);
                let r = self.eval_expr(right, record);
                self.eval_binary(&l, *op, &r)
            }
            AwkExpr::FuncCall(name, args) => self.eval_func(name, args, record),
        }
    }
    
    /// Evaluate binary operation
    fn eval_binary(&self, left: &AwkValue, op: AwkOp, right: &AwkValue) -> AwkValue {
        let l = left.as_num();
        let r = right.as_num();
        let ls = left.as_str();
        let rs = right.as_str();
        
        match op {
            AwkOp::Add => AwkValue::Number(l + r),
            AwkOp::Sub => AwkValue::Number(l - r),
            AwkOp::Mul => AwkValue::Number(l * r),
            AwkOp::Div => AwkValue::Number(if r != 0.0 { l / r } else { 0.0 }),
            AwkOp::Mod => AwkValue::Number(if r != 0.0 { l % r } else { 0.0 }),
            AwkOp::Equals => AwkValue::Number(if ls == rs { 1.0 } else { 0.0 }),
            AwkOp::NotEquals => AwkValue::Number(if ls != rs { 1.0 } else { 0.0 }),
            AwkOp::Less => AwkValue::Number(if ls < rs { 1.0 } else { 0.0 }),
            AwkOp::Greater => AwkValue::Number(if ls > rs { 1.0 } else { 0.0 }),
            AwkOp::LessEq => AwkValue::Number(if ls <= rs { 1.0 } else { 0.0 }),
            AwkOp::GreaterEq => AwkValue::Number(if ls >= rs { 1.0 } else { 0.0 }),
            AwkOp::Concat => AwkValue::String(format!("{}{}", ls, rs)),
            _ => AwkValue::Number(0.0),
        }
    }
    
    /// Evaluate function call
    fn eval_func(&self, name: &str, args: &[AwkExpr], record: &AwkRecord) -> AwkValue {
        match name {
            "length" => {
                if args.is_empty() {
                    AwkValue::Number(record.line.len() as f64)
                } else {
                    AwkValue::Number(self.eval_expr(&args[0], record).as_str().len() as f64)
                }
            }
            "substr" => {
                if args.len() >= 2 {
                    let s = self.eval_expr(&args[0], record).as_str();
                    let start = self.eval_expr(&args[1], record).as_num() as usize;
                    if args.len() >= 3 {
                        let len = self.eval_expr(&args[2], record).as_num() as usize;
                        let end = (start + len).min(s.len());
                        AwkValue::String(s.get(start - 1..end.min(s.len())).unwrap_or("").to_string())
                    } else {
                        AwkValue::String(s.get(start - 1..).unwrap_or("").to_string())
                    }
                } else {
                    AwkValue::String(String::new())
                }
            }
            "index" => {
                if args.len() >= 2 {
                    let s = self.eval_expr(&args[0], record).as_str();
                    let sub = self.eval_expr(&args[1], record).as_str();
                    if let Some(pos) = s.find(&sub) {
                        AwkValue::Number((pos + 1) as f64)
                    } else {
                        AwkValue::Number(0.0)
                    }
                } else {
                    AwkValue::Number(0.0)
                }
            }
            "match" => {
                if args.len() >= 2 {
                    let s = self.eval_expr(&args[0], record).as_str();
                    let pattern = self.eval_expr(&args[1], record).as_str();
                    if let Some(pos) = s.find(&pattern) {
                        AwkValue::Number((pos + 1) as f64)
                    } else {
                        AwkValue::Number(0.0)
                    }
                } else {
                    AwkValue::Number(0.0)
                }
            }
            "split" => {
                if args.len() >= 2 {
                    let s = self.eval_expr(&args[0], record).as_str();
                    let sep = if args.len() >= 3 {
                        self.eval_expr(&args[2], record).as_str()
                    } else {
                        String::from(" ")
                    };
                    let count = s.split(&sep).count();
                    AwkValue::Number(count as f64)
                } else {
                    AwkValue::Number(0.0)
                }
            }
            "tolower" => {
                if !args.is_empty() {
                    AwkValue::String(self.eval_expr(&args[0], record).as_str().to_lowercase())
                } else {
                    AwkValue::String(String::new())
                }
            }
            "toupper" => {
                if !args.is_empty() {
                    AwkValue::String(self.eval_expr(&args[0], record).as_str().to_uppercase())
                } else {
                    AwkValue::String(String::new())
                }
            }
            "int" => {
                if !args.is_empty() {
                    AwkValue::Number(math_wrap(math_trunc, self.eval_expr(&args[0], record).as_num()))
                } else {
                    AwkValue::Number(0.0)
                }
            }
            "sin" => {
                if !args.is_empty() {
                    AwkValue::Number(math_wrap(math_sin, self.eval_expr(&args[0], record).as_num()))
                } else {
                    AwkValue::Number(0.0)
                }
            }
            "cos" => {
                if !args.is_empty() {
                    AwkValue::Number(math_wrap(math_cos, self.eval_expr(&args[0], record).as_num()))
                } else {
                    AwkValue::Number(0.0)
                }
            }
            "sqrt" => {
                if !args.is_empty() {
                    AwkValue::Number(math_wrap(math_sqrt, self.eval_expr(&args[0], record).as_num()))
                } else {
                    AwkValue::Number(0.0)
                }
            }
            "rand" => {
                use core::time::Duration;
                AwkValue::Number(0.5) // Simplified
            }
            "srand" => {
                AwkValue::Number(1.0) // Simplified
            }
            "systime" => {
                AwkValue::Number(0.0) // Would need actual time
            }
            _ => AwkValue::Undefined,
        }
    }
    
    /// Get variable value
    fn get_var(&self, name: &str) -> AwkValue {
        for (n, v) in &self.variables {
            if n == name {
                return v.clone();
            }
        }
        AwkValue::Undefined
    }
    
    /// Set variable value
    fn set_var(&mut self, name: &str, value: AwkValue) {
        for (n, v) in &mut self.variables {
            if n == name {
                *v = value;
                return;
            }
        }
        self.variables.push((name.to_string(), value));
    }
    
    /// Check if pattern matches
    fn pattern_matches(&self, pattern: &AwkPattern, record: &AwkRecord) -> bool {
        match pattern {
            AwkPattern::All => true,
            AwkPattern::Begin => false, // Handled separately
            AwkPattern::End => false,   // Handled separately
            AwkPattern::Expr(expr) => {
                let value = self.eval_expr(expr, record);
                value.as_num() != 0.0
            }
            AwkPattern::Regex(pattern, negated) => {
                let line = unsafe { core::str::from_utf8_unchecked(&record.line) };
                let matches = line.contains(pattern);
                if *negated { !matches } else { matches }
            }
        }
    }
    
    /// Execute action
    fn execute_action(&self, action: &AwkAction, record: &AwkRecord, output: &mut String) {
        for exprs in &action.print_exprs {
            let mut first = true;
            for expr in exprs {
                if !first {
                    output.push_str(&self.ofs);
                }
                let value = self.eval_expr(expr, record);
                output.push_str(&value.as_str());
                first = false;
            }
        }
    }
    
    /// Parse simple pattern-action
    fn parse_simple_program(script: &[u8]) -> Self {
        let mut program = Self::new();
        
        let script_str = unsafe { core::str::from_utf8_unchecked(script) };
        
        // Simple pattern: just a regex or expression
        let (pattern, action) = if script_str.contains("{") {
            // Has action block
            let parts: Vec<&str> = script_str.splitn(2, "{").collect();
            let pattern_str = parts[0].trim();
            let action_str = if parts.len() > 1 { parts[1] } else { "" };
            let action_str = action_str.trim_end_matches('}');
            
            let pattern = if pattern_str.is_empty() {
                AwkPattern::All
            } else {
                AwkPattern::Regex(pattern_str.to_string(), false)
            };
            
            let mut action = AwkAction::new();
            
            // Parse print statement
            let print_exprs = if action_str.contains("print") {
                let print_part = action_str.find("print")
                    .map(|i| &action_str[i + 5..])
                    .unwrap_or("")
                    .trim();
                
                if !print_part.is_empty() && print_part != "{}" {
                    vec![vec![AwkExpr::Variable(String::from("$0"))]]
                } else {
                    vec![vec![AwkExpr::Variable(String::from("$0"))]]
                }
            } else {
                vec![vec![AwkExpr::Variable(String::from("$0"))]]
            };
            
            action.print_exprs = print_exprs;
            (pattern, action)
        } else {
            // Just a pattern, default action is print
            let pattern = if script_str.contains("/") {
                let mut chars = script_str.chars().filter(|c| *c != '/');
                let pattern_str: String = chars.collect();
                AwkPattern::Regex(pattern_str, false)
            } else {
                AwkPattern::All
            };
            
            let mut action = AwkAction::new();
            action.print_exprs = vec![vec![AwkExpr::Variable(String::from("$0"))]];
            (pattern, action)
        };
        
        program.rules.push(AwkRule::new(pattern, action));
        program
    }
}

/// Process input file
fn process_file(program: &AwkProgram, filename: &[u8], record: &mut AwkRecord) -> i32 {
    let input_fd = if filename.is_empty() || filename == b"-" {
        0
    } else {
        match vfs_open(filename, O_RDONLY, 0) {
            Ok(fd) => fd,
            Err(e) => {
                write_str("awk: cannot open file '");
                write_str(unsafe { core::str::from_utf8_unchecked(filename) });
                write_str("': error ");
                write_dec(e as u64);
                write_byte(b'\n');
                return 1;
            }
        }
    };
    
    let mut line_num = 0;
    let mut line_buf = Vec::new();
    let mut byte_buf = [0u8; 1024];
    
    loop {
        match vfs_read(input_fd, &mut byte_buf) {
            Ok(0) => break,
            Ok(n) => {
                for &byte in &byte_buf[..n] {
                    if byte == b'\n' {
                        let line = core::str::from_utf8(&line_buf)
                            .unwrap_or("");
                        
                        line_num += 1;
                        record.parse(line.as_bytes(), &program.fs);
                        
                        // Check each rule
                        for rule in &program.rules {
                            if program.pattern_matches(&rule.pattern, record) {
                                let mut output = String::new();
                                program.execute_action(&rule.action, record, &mut output);
                                if !output.is_empty() {
                                    write_str(&format!("{}", output));
                                    write_str(&format!("{}", program.ors));
                                }
                            }
                        }
                        
                        line_buf.clear();
                    } else {
                        line_buf.push(byte);
                    }
                }
            }
            Err(_) => break,
        }
    }
    
    if input_fd != 0 {
        let _ = vfs_close(input_fd);
    }
    
    0
}

/// Show usage information
fn show_usage() {
    write_line("awk: usage: awk [OPTIONS] [PROGRAM] [FILE]...");
    write_line("");
    write_line("Options:");
    write_line("  -F FS        Set field separator");
    write_line("  -v VAR=VAL  Set variable");
}

/// Parse arguments
fn parse_args(args: &[*const u8]) -> (AwkProgram, Vec<Vec<u8>>) {
    let mut program = AwkProgram::new();
    let mut files = Vec::new();
    let mut program_text: Option<Vec<u8>> = None;
    
    let mut i = 0;
    while i < args.len() {
        let arg = unsafe { CStr::from_ptr(args[i] as *const core::ffi::c_char) };
        let arg_bytes = arg.to_bytes();
        
        if arg_bytes.is_empty() {
            i += 1;
            continue;
        }
        
        if arg_bytes[0] == b'-' && arg_bytes.len() > 1 {
            match arg_bytes[1] as char {
                'F' => {
                    if arg_bytes.len() > 2 {
                        let fs = &arg_bytes[2..];
                        program.fs = unsafe { 
                            core::str::from_utf8_unchecked(fs).to_string() 
                        };
                    } else if i + 1 < args.len() {
                        i += 1;
                        let next = unsafe { CStr::from_ptr(args[i] as *const core::ffi::c_char) };
                        program.fs = next.to_string_lossy().into_owned();
                    }
                }
                'v' => {
                    if arg_bytes.len() > 2 {
                        let assignment = &arg_bytes[2..];
                        if let Some(eq_pos) = assignment.iter().position(|&c| c == b'=') {
                            let name = String::from_utf8_lossy(&assignment[..eq_pos]).to_string();
                            let value = String::from_utf8_lossy(&assignment[eq_pos + 1..]).to_string();
                            program.set_var(&name, AwkValue::String(value));
                        }
                    }
                }
                'h' | 'H' | '-' => {
                    show_usage();
                }
                _ => {}
            }
        } else {
            if program_text.is_none() {
                program_text = Some(arg_bytes.to_vec());
            } else {
                files.push(arg_bytes.to_vec());
            }
        }
        
        i += 1;
    }
    
    // Parse program
    if let Some(text) = program_text {
        program = AwkProgram::parse_simple_program(&text);
    }
    
    (program, files)
}

#[no_mangle]
pub extern "C" fn _start(argc: i32, argv: *const *const u8) -> ! {
    let args: &[*const u8] = unsafe {
        core::slice::from_raw_parts(argv.offset(1), (argc - 1) as usize)
    };
    
    let (program, files) = parse_args(args);
    let mut record = AwkRecord::new();
    
    if files.is_empty() {
        // Process stdin
        process_file(&program, &[], &mut record);
    } else {
        let mut file_num = 0;
        for file in files {
            file_num += 1;
            record.nr = file_num;
            process_file(&program, &file, &mut record);
        }
    }
    
    exit(0)
}

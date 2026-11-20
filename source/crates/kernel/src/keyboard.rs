use spin::Mutex;

const NORMAL: &[u8] = b"\0\x1b1234567890-=\x08\tqwertyuiop[]\n\0asdfghjkl;'`\0\\zxcvbnm,./\0*\0 ";
const SHIFTED: &[u8] = b"\0\x1b!@#$%^&*()_+\x08\tQWERTYUIOP{}\n\0ASDFGHJKL:\"~\0|ZXCVBNM<>?\0*\0 ";

struct Keys {
    modifiers: u8,
    caps_lock: bool,
    #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
    extended: bool,
}

impl Keys {
    fn translate(&mut self, code: u16, value: u32) -> Option<u8> {
        let modifier = match code {
            42 => 1,
            54 => 2,
            29 => 4,
            97 => 8,
            _ => 0,
        };
        if modifier != 0 {
            match value {
                0 => self.modifiers &= !modifier,
                1 => self.modifiers |= modifier,
                _ => {}
            }
            return None;
        }
        if code == 58 {
            if value == 1 {
                self.caps_lock = !self.caps_lock;
            }
            return None;
        }
        if !matches!(value, 1 | 2) {
            return None;
        }
        let code = match code {
            96 => 28,
            98 => 53,
            _ => code,
        } as usize;
        let normal = *NORMAL.get(code)?;
        if normal == 0 {
            return None;
        }
        if normal.is_ascii_lowercase() && self.modifiers & 12 != 0 {
            return Some(normal & 0x1f);
        }
        let shifted = self.modifiers & 3 != 0;
        let uppercase = normal.is_ascii_lowercase() && self.caps_lock;
        Some(if shifted ^ uppercase { SHIFTED[code] } else { normal })
    }
}

static KEYS: Mutex<Keys> = Mutex::new(Keys {
    modifiers: 0,
    caps_lock: false,
    #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
    extended: false,
});

fn deliver(ch: Option<u8>) {
    if let Some(ch) = ch {
        if crate::usys::console_user_mode() {
            crate::usys::console_input(ch);
        } else {
            crate::kconsole::key_char(ch);
        }
    }
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
pub fn ev_key(code: u16, value: u32) {
    let ch = KEYS.lock().translate(code, value);
    deliver(ch);
}

#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
pub fn ps2(scancode: u8) {
    let ch = {
        let mut keys = KEYS.lock();
        if scancode == 0xe0 {
            keys.extended = true;
            return;
        }
        let base = scancode & 0x7f;
        let code = if core::mem::take(&mut keys.extended) {
            match base {
                0x1c => 96,
                0x1d => 97,
                0x35 => 98,
                _ => return,
            }
        } else {
            u16::from(base)
        };
        keys.translate(code, u32::from(scancode & 0x80 == 0))
    };
    deliver(ch);
}

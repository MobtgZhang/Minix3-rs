//! i386 CPU context.

#[repr(C)]
#[derive(Copy, Clone, Debug, Default)]
pub struct I386Context {
    pub edi: u32,
    pub esi: u32,
    pub ebp: u32,
    pub esp_kernel: u32,
    pub ebx: u32,
    pub edx: u32,
    pub ecx: u32,
    pub eax: u32,
    pub eflags: u32,
    pub eip: u32,
    pub esp_user: u32,
    pub ss: u32,
}

impl I386Context {
    pub const fn empty() -> Self {
        Self {
            edi: 0, esi: 0, ebp: 0, esp_kernel: 0, ebx: 0,
            edx: 0, ecx: 0, eax: 0, eflags: 0x202,
            eip: 0, esp_user: 0, ss: 0,
        }
    }
}

#![no_std]

pub mod card;
pub mod host;
pub mod mmc_cmd;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CardType {
    None,
    Mmc,
    Sd,
    Sdhc,
    Sdxc,
}

impl CardType {
    pub fn to_str(&self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Mmc => "MMC",
            Self::Sd => "SD",
            Self::Sdhc => "SDHC",
            Self::Sdxc => "SDXC",
        }
    }
}

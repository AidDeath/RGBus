pub mod leddmx;
pub mod melk;
pub mod zengge;

use crate::color::Rgb;

/// A supported strip family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StripKind {
    /// MagicLantern / MELK-OA10 (service fff0, characteristic fff3).
    Melk,
    /// LED LAMP / LEDDMX-03 (service ffe0, characteristic ffe1).
    Leddmx,
    /// SurpLife / Zengge IOTBT (service ffff, write ff01, notify ff02).
    Zengge,
}

impl StripKind {
    pub fn label(self) -> &'static str {
        match self {
            StripKind::Melk => "MagicLantern (MELK)",
            StripKind::Leddmx => "LED LAMP (LEDDMX-03)",
            StripKind::Zengge => "SurpLife (Zengge)",
        }
    }
}

/// One BLE write: characteristic UUID and payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packet {
    pub characteristic: &'static str,
    pub data: Vec<u8>,
}

impl Packet {
    pub fn new(characteristic: &'static str, data: impl Into<Vec<u8>>) -> Self {
        Self { characteristic, data: data.into() }
    }
}

/// Driver for a single strip family. Holds protocol-level state such as the
/// transport sequence number for Zengge frames.
#[derive(Debug, Clone)]
pub enum Driver {
    Melk(melk::Melk),
    Leddmx(leddmx::Leddmx),
    Zengge(zengge::Zengge),
}

impl Driver {
    pub fn new(kind: StripKind) -> Self {
        match kind {
            StripKind::Melk => Driver::Melk(melk::Melk),
            StripKind::Leddmx => Driver::Leddmx(leddmx::Leddmx),
            StripKind::Zengge => Driver::Zengge(zengge::Zengge::new()),
        }
    }

    pub fn kind(&self) -> StripKind {
        match self {
            Driver::Melk(_) => StripKind::Melk,
            Driver::Leddmx(_) => StripKind::Leddmx,
            Driver::Zengge(_) => StripKind::Zengge,
        }
    }

    pub fn power(&mut self, on: bool) -> Packet {
        match self {
            Driver::Melk(d) => d.power(on),
            Driver::Leddmx(d) => d.power(on),
            Driver::Zengge(d) => d.power(on),
        }
    }

    pub fn rgb(&mut self, rgb: Rgb, brightness: u8) -> Packet {
        match self {
            Driver::Melk(d) => d.rgb(rgb, brightness),
            Driver::Leddmx(d) => d.rgb(rgb, brightness),
            Driver::Zengge(d) => d.rgb(rgb, brightness),
        }
    }

    pub fn state_query(&mut self) -> Option<Packet> {
        match self {
            Driver::Melk(_) | Driver::Leddmx(_) => None,
            Driver::Zengge(d) => Some(d.state_query()),
        }
    }
}

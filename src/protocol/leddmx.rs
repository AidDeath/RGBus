//! Протокол LED LAMP / LEDDMX-03.
//!
//! Обе наши ленты «LED LAMP» (`80:AC:C8:8C:9A:7A` и `80:AC:C8:8D:37:7C`)
//! определяются приложением как `LEDDMX-03-****`. У них сервис `ffe0` и
//! характеристика `ffe1` для записи (write without response).
//!
//! Кадры — 9 байт: `7B FF <cmd> <p1> <p2> <p3> <p4> <p5> BF` (в отличие от
//! семейства LEDBLE, которое использует `7E .. EF`).
//!
//! ВАЖНАЯ ОСОБЕННОСТЬ: у обеих лент другая перестановка каналов:
//! поле `R` -> зелёный, поле `G` -> синий, поле `B` -> красный.
//! Проверено на железе. Поэтому в [`Leddmx::rgb`] для желаемого RGB(r,g,b)
//! мы отправляем поля `(g, b, r)`.

use super::Packet;
use crate::color::Rgb;

/// UUID характеристики для записи команд.
pub const CHAR_WRITE: &str = "0000ffe1-0000-1000-8000-00805f9b34fb";

/// Драйвер ленты LED LAMP (LEDDMX-03). Состояния не хранит.
#[derive(Debug, Clone, Default)]
pub struct Leddmx;

impl Leddmx {
    /// Включение/выключение: `7B FF 04 <01|00> FF FF FF FF BF`.
    pub fn power(&mut self, on: bool) -> Packet {
        let data = if on {
            [0x7B, 0xFF, 0x04, 0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xBF]
        } else {
            [0x7B, 0xFF, 0x04, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xBF]
        };
        Packet::new(CHAR_WRITE, data)
    }

    /// Установка цвета: `7B FF 07 fR fG fB 00 FF BF`.
    /// Яркость подмешивается в RGB; каналы переставляются в `(g, b, r)`.
    pub fn rgb(&mut self, rgb: Rgb, brightness: u8) -> Packet {
        let bri = brightness.clamp(1, 100);
        let [r, g, b] = scale(rgb, bri);
        // Поле R -> зелёный (g), поле G -> синий (b), поле B -> красный (r).
        Packet::new(CHAR_WRITE, [0x7B, 0xFF, 0x07, g, b, r, 0x00, 0xFF, 0xBF])
    }

    /// Яркость: `7B FF 01 <v*32/100> <v> 00 FF FF BF`, где v = 0..=100.
    /// Контроллеру нужны оба значения: масштабированное 0..32 и «сырое» 0..100.
    pub fn brightness(&mut self, brightness: u8) -> Packet {
        let v = brightness.clamp(0, 100) as u16;
        Packet::new(
            CHAR_WRITE,
            [
                0x7B,
                0xFF,
                0x01,
                (v * 32 / 100) as u8,
                v as u8,
                0x00,
                0xFF,
                0xFF,
                0xBF,
            ],
        )
    }

    /// Встроенный эффект (динамический режим): `7B FF 03 <mode> FF FF FF FF BF`.
    pub fn effect(&mut self, mode: u8) -> Packet {
        Packet::new(CHAR_WRITE, [0x7B, 0xFF, 0x03, mode, 0xFF, 0xFF, 0xFF, 0xFF, 0xBF])
    }

    /// Скорость эффекта: `7B FF 02 <speed> FF 00 FF FF BF`.
    pub fn speed(&mut self, speed: u8) -> Packet {
        Packet::new(
            CHAR_WRITE,
            [0x7B, 0xFF, 0x02, speed.clamp(0, 100), 0xFF, 0x00, 0xFF, 0xFF, 0xBF],
        )
    }
}

/// Масштабирование цвета яркостью (0..=100) без переполнения байта.
fn scale(rgb: Rgb, brightness: u8) -> [u8; 3] {
    let f = brightness as u16;
    [
        ((rgb.r as u16 * f) / 100) as u8,
        ((rgb.g as u16 * f) / 100) as u8,
        ((rgb.b as u16 * f) / 100) as u8,
    ]
}

//! Протокол MagicLantern / MELK-OA10.
//!
//! Лента (`BE:16:B8:00:59:B9`, рекламируется как `MELK-OA10`) имеет сервис
//! `fff0` и характеристику `fff3` для записи. Все команды — это ровно
//! 9 байт: `7E <len> <cmd> <p1> <p2> <p3> <p4> <p5> EF`, пишутся без ответа
//! (write without response).
//!
//! ВАЖНАЯ ОСОБЕННОСТЬ НАШЕГО ЭКЗЕМПЛЯРА: каналы цвета переставлены.
//! Поле `R` в кадре управляет зелёным, поле `G` — красным, поле `B` — синим.
//! Проверено на железе: поля `0,255,0` дали красный, `0,0,255` — синий,
//! `255,0,0` — зелёный. Поэтому в [`Melk::rgb`] мы сами переставляем байты
//! и наружу отдаём привычный RGB(r,g,b).

use super::Packet;
use crate::color::Rgb;

/// UUID характеристики, в которую пишем команды.
pub const CHAR_WRITE: &str = "0000fff3-0000-1000-8000-00805f9b34fb";

/// Драйвер ленты MagicLantern (MELK). Состояния не хранит.
#[derive(Debug, Clone, Default)]
pub struct Melk;

impl Melk {
    /// Включение/выключение ленты.
    ///
    /// Включение: `7E 04 04 01 00 01 FF 00 EF`
    /// Выключение: `7E 04 04 00 00 00 FF 00 EF`
    pub fn power(&mut self, on: bool) -> Packet {
        let data = if on {
            [0x7E, 0x04, 0x04, 0x01, 0x00, 0x01, 0xFF, 0x00, 0xEF]
        } else {
            [0x7E, 0x04, 0x04, 0x00, 0x00, 0x00, 0xFF, 0x00, 0xEF]
        };
        Packet::new(CHAR_WRITE, data)
    }

    /// Установка сплошного цвета.
    ///
    /// Формат: `7E 07 05 03 fR fG fB 10 EF`.
    /// `brightness` (0..=100) подмешивается в сам RGB, т.к. отдельная
    /// команда яркости на этом протоколе работает независимо от цвета.
    /// Наш контроллер ждёт поля в порядке `(G, R, B)`, см. комментарий выше.
    pub fn rgb(&mut self, rgb: Rgb, brightness: u8) -> Packet {
        let bri = brightness.clamp(1, 100);
        let [r, g, b] = scale(rgb, bri);
        // Поле R -> зелёный (g), поле G -> красный (r), поле B -> синий (b).
        Packet::new(CHAR_WRITE, [0x7E, 0x07, 0x05, 0x03, g, r, b, 0x10, 0xEF])
    }

    /// Яркость (0..=100): `7E 04 01 <bri> FF FF FF 00 EF`.
    pub fn brightness(&mut self, brightness: u8) -> Packet {
        Packet::new(
            CHAR_WRITE,
            [0x7E, 0x04, 0x01, brightness.clamp(0, 100), 0xFF, 0xFF, 0xFF, 0x00, 0xEF],
        )
    }

    /// Встроенный эффект: `7E 05 03 <mode> 06 FF FF 00 EF`.
    pub fn effect(&mut self, mode: u8) -> Packet {
        Packet::new(CHAR_WRITE, [0x7E, 0x05, 0x03, mode, 0x06, 0xFF, 0xFF, 0x00, 0xEF])
    }
}

/// Умножает цвет на яркость в процентах (0..=100).
/// Считаем в `u16`, чтобы не было переполнения `u8` (255 * 100 не влезает в байт).
fn scale(rgb: Rgb, brightness: u8) -> [u8; 3] {
    let f = brightness as u16;
    [
        ((rgb.r as u16 * f) / 100) as u8,
        ((rgb.g as u16 * f) / 100) as u8,
        ((rgb.b as u16 * f) / 100) as u8,
    ]
}

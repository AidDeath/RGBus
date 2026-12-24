//! Протокол SurpLife / Zengge IOTBT (product `0x00AA`, набор команд symphonyE1).
//!
//! Наша лента `IOTBTE8C` (`08:65:F0:4A:0E:8C`) имеет сервис `ffff`:
//! пишем в `ff01`, уведомления слушаем в `ff02`.
//!
//! Транспортный заголовок (8 байт):
//! ```text
//! 00 seq 80 00 len_hi len_lo (len+1) cmd_id  <payload>
//! ```
//! - `seq` — порядковый номер пакета (начинается с 1);
//! - `cmd_id = 0x0B` — обычная команда, `0x0A` — запрос (ждём ответ);
//! - `len` — длина payload (big-endian), в байте 6 лежит `len+1`
//!   (учитывается байт `cmd_id`).
//!
//! Ответ приходит в `ff02` в виде `04 seq 80 00 ... 0C <JSON>`, где в JSON
//! лежит поле `payload` — hex-строка состояния, начинающаяся с `EA 81`.
//! Пример: `{"code":0,"payload":"EA810100AA..."}`.

use super::Packet;
use crate::color::{rgb_to_hsv, Rgb};

/// Характеристика для записи команд.
pub const CHAR_WRITE: &str = "0000ff01-0000-1000-8000-00805f9b34fb";
/// Характеристика для приёма уведомлений (состояние устройства).
pub const CHAR_NOTIFY: &str = "0000ff02-0000-1000-8000-00805f9b34fb";

/// Драйвер ленты SurpLife (Zengge). В отличие от остальных, хранит
/// счётчик последовательности `seq`, который увеличивается на каждый пакет.
#[derive(Debug, Clone)]
pub struct Zengge {
    /// Следующий номер пакета (1..=255, 0 пропускаем).
    seq: u8,
    /// Сколько сегментов указывать в цветовой команде E1 03 (1..=20).
    /// Протокол E1 03 рассчитан на 20 групп/сегментов; для одноцветной
    /// ленты все сегменты заполняются одним цветом.
    segments: u8,
}

impl Default for Zengge {
    fn default() -> Self {
        Self::new()
    }
}

impl Zengge {
    pub fn new() -> Self {
        Self { seq: 1, segments: 20 }
    }

    /// Оборачивает payload в транспортный заголовок и увеличивает `seq`.
    fn next_wrap(&mut self, payload: &[u8], family: u8) -> Vec<u8> {
        let packet = wrap(payload, family, self.seq);
        self.seq = self.seq.wrapping_add(1);
        if self.seq == 0 {
            self.seq = 1; // 0 не используем
        }
        packet
    }

    /// Включение/выключение.
    ///
    /// Используется команда `0x3B` (актуальна для BLE v5+):
    /// `3B 23` — вкл, `3B 24` — выкл, задержка плавного включения `0x32`
    /// (0.5 с) и контрольная сумма по модулю 256 в конце payload.
    /// Пример включения: `3B 23 00 00 00 00 00 00 00 32 00 00 90`.
    pub fn power(&mut self, on: bool) -> Packet {
        let mode = if on { 0x23 } else { 0x24 };
        let mut raw = vec![0x3B, mode, 0, 0, 0, 0, 0, 0, 0, 0x32, 0, 0];
        raw.push(checksum(&raw)); // сумма всех байт & 0xFF
        Packet::new(CHAR_WRITE, self.next_wrap(&raw, 0x0B))
    }

    /// Установка одноцветного режима.
    ///
    /// Payload команды `E1 03` (без контрольной суммы):
    /// ```text
    /// E1 03 00 14 00 00 14 [A1 hs_hi hs_lo V] × 20
    /// ```
    /// - `00 14 00 00 14` — заголовок как в приложении (preview=0,
    ///   константа 0x14, флаги 0, 0, число записей 20);
    /// - каждая запись — `A1` (маркер цвета), упакованные hue+sat
    ///   (`(hue << 7) | sat`, big-endian) и яркость `V` (1..=100).
    ///
    /// Оттенок и насыщенность берутся из RGB; яркость итоговая =
    /// `brightness * value(rgb)` — как это делает приложение.
    pub fn rgb(&mut self, rgb: Rgb, brightness: u8) -> Packet {
        let bri = brightness.clamp(0, 100);
        let (hue, sat, val) = rgb_to_hsv(rgb);

        // Округление «половина вверх», как в приложении (round в Dart).
        let h = ((hue + 0.5).floor() as u16) & 0x1FF;
        let s = ((sat + 0.5).floor() as u16).clamp(0, 100);
        // Упаковка: старшие 9 бит — оттенок, младшие 7 — насыщенность.
        let hs = (h << 7) | s;
        let hs_hi = (hs >> 8) as u8;
        let hs_lo = (hs & 0xFF) as u8;

        // Яркость не даём упасть в 0, иначе цвет станет чёрным.
        let value = (((bri as f32 * val / 100.0) + 0.5).floor() as u16).clamp(1, 100) as u8;

        let mut raw = Vec::with_capacity(7 + 4 * self.segments as usize);
        raw.extend_from_slice(&[0xE1, 0x03, 0x00, 0x14, 0x00, 0x00, self.segments]);
        for _ in 0..self.segments {
            raw.extend_from_slice(&[0xA1, hs_hi, hs_lo, value]);
        }
        Packet::new(CHAR_WRITE, self.next_wrap(&raw, 0x0B))
    }

    /// Запрос текущего состояния: payload `EA 81 8A 8B`, `cmd_id = 0x0A`.
    /// Ответ придёт уведомлением в `ff02` (см. [`parse_state_notification`]).
    pub fn state_query(&mut self) -> Packet {
        let raw = [0xEA, 0x81, 0x8A, 0x8B];
        Packet::new(CHAR_WRITE, self.next_wrap(&raw, 0x0A))
    }

    /// Задать число сегментов в цветовой команде (1..=20).
    pub fn set_segments(&mut self, segments: u8) {
        self.segments = segments.clamp(1, 20);
    }
}

/// Контрольная сумма: сумма байт по модулю 256.
fn checksum(data: &[u8]) -> u8 {
    data.iter().fold(0u8, |acc, b| acc.wrapping_add(*b))
}

/// Оборачивает payload в транспортный заголовок Zengge.
///
/// `family`: `0x0B` для команд, `0x0A` для запросов.
pub fn wrap(payload: &[u8], family: u8, seq: u8) -> Vec<u8> {
    let n = payload.len();
    let mut out = Vec::with_capacity(8 + n);
    out.extend_from_slice(&[
        0x00,
        seq,
        0x80,
        0x00,
        ((n >> 8) & 0xFF) as u8,
        (n & 0xFF) as u8,
        ((n + 1) & 0xFF) as u8,
        family,
    ]);
    out.extend_from_slice(payload);
    out
}

/// Достаёт hex-полезную нагрузку состояния из уведомления SurpLife.
///
/// Уведомление заканчивается JSON-объектом вида
/// `{"code":0,"payload":"EA81..."}`. Мы находим первую `{`, парсим JSON
/// и декодируем hex-строку из поля `payload`.
pub fn parse_state_notification(data: &[u8]) -> Option<Vec<u8>> {
    let start = data.iter().position(|b| *b == b'{')?;
    let value: serde_json::Value = serde_json::from_slice(&data[start..]).ok()?;
    let hex = value.get("payload")?.as_str()?;
    decode_hex(hex)
}

/// Декодирует hex-строку (например, `"EA81"` → `[0xEA, 0x81]`).
fn decode_hex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None; // нечётное число символов — некорректный hex
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

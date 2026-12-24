//! Преобразования цветов, общие для всех протоколов.
//!
//! В протоколах лент цвет часто передаётся не в RGB, а в HSV (или в
//! переставленных каналах), поэтому здесь собраны базовые функции.

/// Цвет в модели RGB, каждый канал 0..=255.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    // Несколько готовых цветов для пресетов и тестов.
    pub const RED: Rgb = Rgb { r: 255, g: 0, b: 0 };
    pub const GREEN: Rgb = Rgb { r: 0, g: 255, b: 0 };
    pub const BLUE: Rgb = Rgb { r: 0, g: 0, b: 255 };
    pub const WHITE: Rgb = Rgb { r: 255, g: 255, b: 255 };
    pub const YELLOW: Rgb = Rgb { r: 255, g: 255, b: 0 };
    pub const CYAN: Rgb = Rgb { r: 0, g: 255, b: 255 };
    pub const MAGENTA: Rgb = Rgb { r: 255, g: 0, b: 255 };

    /// Конструктор по умолчанию для краткости: `Rgb::new(255, 0, 0)`.
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }
}

/// Перевод RGB → HSV.
///
/// Возвращает:
/// - `hue` — оттенок в градусах `0.0..=360.0`;
/// - `saturation` — насыщенность `0.0..=100.0`;
/// - `value` — яркость `0.0..=100.0`.
///
/// Формулы совпадают с `colorsys.rgb_to_hsv` из Python, которым мы
/// проверяли ленты вручную, — это важно, чтобы кадры SurpLife совпадали
/// байт в байт с уже проверенными.
pub fn rgb_to_hsv(rgb: Rgb) -> (f32, f32, f32) {
    let r = rgb.r as f32 / 255.0;
    let g = rgb.g as f32 / 255.0;
    let b = rgb.b as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;

    // Оттенок: какой канал максимальный, от того и отсчитываем сектор.
    let hue = if delta == 0.0 {
        0.0 // серый — оттенка нет
    } else if max == r {
        60.0 * ((g - b) / delta).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / delta + 2.0)
    } else {
        60.0 * ((r - g) / delta + 4.0)
    };

    // Насыщенность в долях, затем переводим в проценты.
    let sat = if max == 0.0 { 0.0 } else { delta / max };
    (hue, sat * 100.0, max * 100.0)
}

/// Перевод HSV → RGB.
///
/// `hue` — оттенок в градусах (любое число, приводится по модулю 360),
/// `sat` и `val` — насыщенность и яркость в долях `0.0..=1.0`.
/// Используется для режима «радуга», где цвет плавно меняется по кругу.
pub fn hsv_to_rgb(hue: f32, sat: f32, val: f32) -> Rgb {
    let h = hue.rem_euclid(360.0) / 60.0;
    let s = sat.clamp(0.0, 1.0);
    let v = val.clamp(0.0, 1.0);
    let c = v * s; // хрома (размах между max и min)
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r1, g1, b1) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    Rgb::new(
        ((r1 + m) * 255.0 + 0.5) as u8,
        ((g1 + m) * 255.0 + 0.5) as u8,
        ((b1 + m) * 255.0 + 0.5) as u8,
    )
}

//! Эталонные кадры, снятые с реальных лент (golden vectors).
//!
//! Эти тесты фиксируют подтверждённое на железе поведение: формат кадров
//! и перестановки каналов. Если тест упал — протокол сломан.

use rgbbus::color::Rgb;
use rgbbus::protocol::leddmx::Leddmx;
use rgbbus::protocol::melk::Melk;
use rgbbus::protocol::zengge::{self, Zengge};

#[test]
fn melk_power_and_color() {
    let mut d = Melk;
    assert_eq!(
        d.power(true).data,
        [0x7E, 0x04, 0x04, 0x01, 0x00, 0x01, 0xFF, 0x00, 0xEF]
    );
    assert_eq!(
        d.power(false).data,
        [0x7E, 0x04, 0x04, 0x00, 0x00, 0x00, 0xFF, 0x00, 0xEF]
    );
    // red -> field G = FF (verified on hardware)
    assert_eq!(d.rgb(Rgb::RED, 100).data, [0x7E, 0x07, 0x05, 0x03, 0x00, 0xFF, 0x00, 0x10, 0xEF]);
    // green -> field R = FF (verified on hardware)
    assert_eq!(d.rgb(Rgb::GREEN, 100).data, [0x7E, 0x07, 0x05, 0x03, 0xFF, 0x00, 0x00, 0x10, 0xEF]);
    // blue -> field B = FF (verified on hardware)
    assert_eq!(d.rgb(Rgb::BLUE, 100).data, [0x7E, 0x07, 0x05, 0x03, 0x00, 0x00, 0xFF, 0x10, 0xEF]);
}

#[test]
fn leddmx_power_and_color() {
    let mut d = Leddmx;
    assert_eq!(
        d.power(true).data,
        [0x7B, 0xFF, 0x04, 0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xBF]
    );
    assert_eq!(
        d.power(false).data,
        [0x7B, 0xFF, 0x04, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xBF]
    );
    // red  -> fields (g, b, r) = 00 00 FF (verified: field B = FF gives red)
    assert_eq!(d.rgb(Rgb::RED, 100).data, [0x7B, 0xFF, 0x07, 0x00, 0x00, 0xFF, 0x00, 0xFF, 0xBF]);
    // green -> fields (g, b, r) = FF 00 00 (verified: field R = FF gives green)
    assert_eq!(d.rgb(Rgb::GREEN, 100).data, [0x7B, 0xFF, 0x07, 0xFF, 0x00, 0x00, 0x00, 0xFF, 0xBF]);
    // blue -> fields (g, b, r) = 00 FF 00 (verified: field G = FF gives blue)
    assert_eq!(d.rgb(Rgb::BLUE, 100).data, [0x7B, 0xFF, 0x07, 0x00, 0xFF, 0x00, 0x00, 0xFF, 0xBF]);
    // brightness 100
    assert_eq!(
        d.brightness(100).data,
        [0x7B, 0xFF, 0x01, 0x20, 0x64, 0x00, 0xFF, 0xFF, 0xBF]
    );
}

#[test]
fn zengge_power_on_frame() {
    let mut d = Zengge::new();
    let p = d.power(true);
    assert_eq!(p.characteristic, zengge::CHAR_WRITE);
    // Captured frame for power on (seq = 1).
    assert_eq!(
        p.data,
        [
            0x00, 0x01, 0x80, 0x00, 0x00, 0x0D, 0x0E, 0x0B, 0x3B, 0x23, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x32, 0x00, 0x00, 0x90
        ]
    );
}

#[test]
fn zengge_green_frame_prefix() {
    let mut d = Zengge::new();
    let p = d.rgb(Rgb::GREEN, 100);
    assert_eq!(p.data.len(), 8 + 87);
    assert_eq!(&p.data[..8], &[0x00, 0x01, 0x80, 0x00, 0x00, 0x57, 0x58, 0x0B]);
    // E1 03 header + first colour entry: green hue 120, sat 100 -> hs = 0x3C64.
    assert_eq!(
        &p.data[8..15],
        &[0xE1, 0x03, 0x00, 0x14, 0x00, 0x00, 0x14]
    );
    assert_eq!(&p.data[15..19], &[0xA1, 0x3C, 0x64, 0x64]);
    // Same colour in every one of the 20 segments.
    for i in 0..20 {
        let off = 15 + i * 4;
        assert_eq!(&p.data[off..off + 4], &[0xA1, 0x3C, 0x64, 0x64]);
    }
}

#[test]
fn zengge_state_notification_parses() {
    // Точная копия уведомления, пойманного от ленты 08:65:F0:4A:0E:8C.
    let raw = b"\x04\x01\x80\x00\x00\x4d\x4e\x0c{\"code\":0,\"payload\":\"EA810100AA0923240150F010E4640000010064FFFFFFFF02000001\"}";
    let payload = zengge::parse_state_notification(raw).unwrap();
    assert_eq!(&payload[..5], &[0xEA, 0x81, 0x01, 0x00, 0xAA]);
}

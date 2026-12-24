//! Небольшая проверка BLE-слоя без интерфейса.
//!
//! Запуск: `cargo run --bin bletest`
//!
//! Что делает:
//! 1. Запускает BLE-актор (он сразу сканирует эфир и подключается к лентам).
//! 2. Ждёт события со списком устройств и печатает их.
//! 3. Отправляет зелёный цвет на все найденные ленты.
//! 4. Печатает лог актора и выходит.

use std::time::Duration;

use anyhow::Result;
use tokio::sync::mpsc::error::TryRecvError;

use rgbbus::ble::{self, BleCommand, BleEvent};
use rgbbus::color::Rgb;

#[tokio::main]
async fn main() -> Result<()> {
    let (cmd_tx, mut ev_rx) = ble::spawn_actor();

    // Ждём первое событие Devices (актор сканирует ~6 секунд).
    let devices = loop {
        match ev_rx.recv().await {
            Some(BleEvent::Devices(list)) if !list.is_empty() => break list,
            Some(BleEvent::Devices(_)) => {
                // Пустой список пришёл до окончания сканирования — ждём дальше.
                continue;
            }
            Some(BleEvent::Log(msg)) => println!("[log] {msg}"),
            None => anyhow::bail!("BLE-актор завершился неожиданно"),
        }
    };

    println!("Найдено лент: {}", devices.len());
    for d in &devices {
        println!(
            "  #{} {} | {} | {} | connected={}",
            d.slot,
            d.name,
            d.kind.label(),
            d.address,
            d.connected
        );
    }

    let targets: Vec<usize> = devices.iter().map(|d| d.slot).collect();
    println!("Отправляю зелёный на все ленты…");
    cmd_tx.send(BleCommand::SetRgb {
        targets,
        rgb: Rgb::GREEN,
        brightness: 100,
    })?;

    // Немного ждём и вычитываем лог/обновления.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    loop {
        match ev_rx.try_recv() {
            Ok(BleEvent::Log(msg)) => println!("[log] {msg}"),
            Ok(BleEvent::Devices(list)) => {
                for d in list {
                    println!(
                        "  обновление #{}: on={} rgb={:?} bri={}",
                        d.slot, d.on, d.rgb, d.brightness
                    );
                }
            }
            Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => break,
        }
    }
    Ok(())
}

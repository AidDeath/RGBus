//! Библиотека управления BLE-лентами.
//!
//! Модули:
//! - [`color`] — преобразования цветов;
//! - [`protocol`] — драйверы протоколов (MELK/MagicLantern, LEDDMX-03, Zengge/SurpLife);
//! - [`ble`] — работа с Bluetooth через `btleplug` (сканирование, подключение, актор).
pub mod ble;
pub mod color;
pub mod protocol;

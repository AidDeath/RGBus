//! Слой работы с Bluetooth (BLE) через крейт `btleplug`.
//!
//! Идея: TUI-поток не трогает Bluetooth напрямую. Он отправляет команды
//! в асинхронный «актор» ([`BleCommand`]) и получает от него события
//! ([`BleEvent`]) через канал `tokio::sync::mpsc`. Актор один владеет всеми
//! подключениями к лентам, поэтому не бывает гонок за одно и то же устройство.
//!
//! На Windows `btleplug` работает через WinRT (тот же стек, что и `bleak`
//! в Python-версии), на Linux — через BlueZ.

use std::collections::BTreeSet;
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use btleplug::api::{
    Central, Characteristic, Manager as _, Peripheral as _, ScanFilter, WriteType,
};
use btleplug::platform::{Adapter, Manager, Peripheral};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use uuid::Uuid;

use crate::color::{hsv_to_rgb, Rgb};
use crate::protocol::zengge;
use crate::protocol::{Driver, Packet, StripKind};

/// UUID сервисов и характеристик, по которым узнаём семейство ленты.
const UUID_MELK_WRITE: Uuid = Uuid::from_u128(0x0000fff3_0000_1000_8000_00805f9b34fb);
const UUID_LEDDMX_WRITE: Uuid = Uuid::from_u128(0x0000ffe1_0000_1000_8000_00805f9b34fb);
const UUID_ZENGGE_WRITE: Uuid = Uuid::from_u128(0x0000ff01_0000_1000_8000_00805f9b34fb);
const UUID_ZENGGE_NOTIFY: Uuid = Uuid::from_u128(0x0000ff02_0000_1000_8000_00805f9b34fb);

/// Команды от интерфейса к BLE-актору.
#[derive(Debug, Clone)]
pub enum BleCommand {
    /// Заново просканировать эфир и подключиться к найденным лентам.
    Rescan,
    /// Включить/выключить перечисленные ленты (индексы слотов).
    Power { targets: Vec<usize>, on: bool },
    /// Установить цвет и яркость перечисленным лентам.
    SetRgb {
        targets: Vec<usize>,
        rgb: Rgb,
        brightness: u8,
    },
    /// Отправить запрос состояния (поддерживается только SurpLife).
    Query { targets: Vec<usize> },
    /// Включить режим (статичный цвет, мигание, строб, дыхание, радуга).
    /// `speed` — 1..=10, чем больше, тем быстрее.
    SetMode {
        targets: Vec<usize>,
        mode: LightMode,
        speed: u8,
        rgb: Rgb,
        brightness: u8,
    },
}

/// Режимы работы ленты. Статичный цвет и программные «мигания»,
/// которые выполняет сам компьютер (работают одинаково на всех лентах).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LightMode {
    /// Обычный сплошной цвет.
    Static,
    /// Медленное мигание: цвет ↔ выключено (~1 Гц при скорости 5).
    Blink,
    /// Быстрый строб (~5 Гц при скорости 5).
    Strobe,
    /// Плавное «дыхание» яркостью.
    Breathe,
    /// Плавная смена оттенка по кругу (радуга).
    Rainbow,
}

impl LightMode {
    /// Короткая подпись для интерфейса.
    pub fn label(self) -> &'static str {
        match self {
            LightMode::Static => "статичный",
            LightMode::Blink => "мигание",
            LightMode::Strobe => "строб",
            LightMode::Breathe => "дыхание",
            LightMode::Rainbow => "радуга",
        }
    }
}

/// Последний реально отправленный кадр анимации (чтобы не слать лишнее).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AnimState {
    on: bool,
    rgb: Rgb,
    bri: u8,
}

/// Информация о ленте для отображения в интерфейсе.
#[derive(Debug, Clone)]
pub struct DeviceInfo {
    pub slot: usize,
    pub name: String,
    pub address: String,
    pub kind: StripKind,
    pub connected: bool,
    pub on: bool,
    pub rgb: Rgb,
    pub brightness: u8,
    /// Текущий режим (статичный/мигание/…).
    pub mode: LightMode,
}

/// События от BLE-актора к интерфейсу.
#[derive(Debug, Clone)]
pub enum BleEvent {
    /// Актуальный список лент (после сканирования или изменения состояния).
    Devices(Vec<DeviceInfo>),
    /// Строка лога для нижней панели.
    Log(String),
}

/// Запускает BLE-актор в текущем tokio-рантайме.
///
/// Возвращает:
/// - `tx` — канал для отправки команд актору;
/// - `rx` — канал, из которого интерфейс читает события.
pub fn spawn_actor() -> (UnboundedSender<BleCommand>, UnboundedReceiver<BleEvent>) {
    let (cmd_tx, cmd_rx) = unbounded_channel();
    let (ev_tx, ev_rx) = unbounded_channel();
    tokio::spawn(async move {
        if let Err(e) = actor_main(cmd_rx, ev_tx.clone()).await {
            let _ = ev_tx.send(BleEvent::Log(format!("Ошибка BLE: {e:#}")));
        }
    });
    (cmd_tx, ev_rx)
}

/// Одно подключённое устройство внутри актора.
struct Device {
    info: DeviceInfo,
    peripheral: Peripheral,
    driver: Driver,
    write_char: Characteristic,
    /// Скорость анимации 1..=10.
    anim_speed: u8,
    /// Номер тика (50 мс) с момента запуска режима.
    anim_phase: u32,
    /// Последний отправленный кадр анимации.
    anim_last: AnimState,
}

impl Device {
    /// Отправляет один пакет в ленту, учитывая нужный тип записи.
    async fn send(&self, packet: Packet) -> Result<()> {
        // Запись с ответом (WithResponse) нужна только Zengge (ff01).
        // MELK и LEDDMX принимают write without response.
        let write_type = match self.info.kind {
            StripKind::Zengge => WriteType::WithResponse,
            StripKind::Melk | StripKind::Leddmx => WriteType::WithoutResponse,
        };
        self.peripheral
            .write(&self.write_char, &packet.data, write_type)
            .await
            .with_context(|| format!("не удалось записать в {}", self.info.address))
    }

    /// Сообщает интерфейсу новое состояние устройства.
    fn info(&self) -> DeviceInfo {
        self.info.clone()
    }
}

/// Состояние BLE-актора: адаптер и подключённые ленты.
struct ActorState {
    adapter: Option<Adapter>,
    devices: Vec<Device>,
    ev_tx: UnboundedSender<BleEvent>,
}

impl ActorState {
    /// Отправляет интерфейсу снимок всех устройств.
    fn emit_devices(&self) {
        let list = self.devices.iter().map(Device::info).collect();
        let _ = self.ev_tx.send(BleEvent::Devices(list));
    }

    fn log(&self, msg: impl Into<String>) {
        let _ = self.ev_tx.send(BleEvent::Log(msg.into()));
    }

    /// Получает первый доступный BLE-адаптер.
    async fn ensure_adapter(&mut self) -> Result<Adapter> {
        if let Some(a) = &self.adapter {
            return Ok(a.clone());
        }
        let manager = Manager::new().await.context("инициализация BLE-менеджера")?;
        let adapters = manager.adapters().await.context("получение списка адаптеров")?;
        let adapter = adapters
            .into_iter()
            .next()
            .ok_or_else(|| anyhow!("не найден ни один Bluetooth-адаптер"))?;
        self.adapter = Some(adapter.clone());
        Ok(adapter)
    }

    /// Сканирует эфир, подключается к лентам и определяет их семейство.
    async fn rescan(&mut self) {
        // Отключаем старые подключения: на Windows одно устройство не любит
        // несколько одновременных соединений.
        for d in self.devices.drain(..) {
            let _ = d.peripheral.disconnect().await;
        }
        self.emit_devices();

        let adapter = match self.ensure_adapter().await {
            Ok(a) => a,
            Err(e) => {
                self.log(format!("{e:#}"));
                return;
            }
        };
        self.log("Сканирование BLE (6 с)…");

        if let Err(e) = adapter.start_scan(ScanFilter::default()).await {
            self.log(format!("Не удалось начать сканирование: {e:#}"));
            return;
        }
        tokio::time::sleep(Duration::from_secs(6)).await;
        let peripherals = match adapter.peripherals().await {
            Ok(p) => p,
            Err(e) => {
                self.log(format!("Ошибка получения списка устройств: {e:#}"));
                return;
            }
        };
        let _ = adapter.stop_scan().await;

        for peripheral in peripherals {
            // Имя из рекламы помогает быстро отсеять чужие устройства.
            let props = match peripheral.properties().await {
                Ok(Some(p)) => p,
                _ => continue,
            };
            let adv_name = props.local_name.clone().unwrap_or_default();
            let address = peripheral.address().to_string();

            // Явно наши семейства по имени.
            let by_name = if adv_name.starts_with("MELK") {
                Some(StripKind::Melk)
            } else if adv_name.starts_with("IOTBT") {
                Some(StripKind::Zengge)
            } else if adv_name.starts_with("LEDDMX") || adv_name.starts_with("LEDBLE") {
                Some(StripKind::Leddmx)
            } else {
                None
            };

            // Безымянные ленты LED LAMP тоже нужно проверить: подключаемся
            // (с таймаутом) и смотрим сервисы. Чужие устройства просто
            // отключаем, если у них нет знакомых характеристик.
            let kind = match by_name {
                Some(k) => match connect_and_identify(&peripheral).await {
                    Ok(Some(k2)) if k2 == k => k,
                    Ok(Some(_)) => continue, // имя не совпало с реальностью
                    Ok(None) if adv_name.is_empty() => continue,
                    Ok(None) => k, // сервисы не прочитались — доверимся имени
                    Err(_) => continue,
                },
                None => match connect_and_identify(&peripheral).await {
                    Ok(Some(k)) => k,
                    _ => continue,
                },
            };

            match self.add_device(peripheral, kind, &adv_name, &address).await {
                Ok(()) => {}
                Err(e) => self.log(format!("{address}: {e:#}")),
            }
        }

        if self.devices.is_empty() {
            self.log("Ленты не найдены. Убедитесь, что они не заняты телефоном, и нажмите R.");
        } else {
            self.log(format!("Подключено лент: {}", self.devices.len()));
        }
        self.emit_devices();
    }

    /// Добавляет подключённое устройство в список и подписывается на уведомления.
    async fn add_device(
        &mut self,
        peripheral: Peripheral,
        kind: StripKind,
        adv_name: &str,
        address: &str,
    ) -> Result<()> {
        let chars = peripheral.characteristics();
        let write_uuid = match kind {
            StripKind::Melk => UUID_MELK_WRITE,
            StripKind::Leddmx => UUID_LEDDMX_WRITE,
            StripKind::Zengge => UUID_ZENGGE_WRITE,
        };
        let write_char = chars
            .into_iter()
            .find(|c| c.uuid == write_uuid)
            .ok_or_else(|| anyhow!("не найдена характеристика для записи {write_uuid}"))?;

        // Для Zengge подписываемся на ff02, чтобы получать состояние.
        if kind == StripKind::Zengge {
            if let Some(notify_char) = peripheral
                .characteristics()
                .into_iter()
                .find(|c| c.uuid == UUID_ZENGGE_NOTIFY)
            {
                if peripheral.subscribe(&notify_char).await.is_ok() {
                    let mut stream = peripheral.notifications().await?;
                    let slot = self.devices.len();
                    let ev_tx = self.ev_tx.clone();
                    tokio::spawn(async move {
                        use futures::StreamExt;
                        while let Some(n) = stream.next().await {
                            if n.uuid != notify_char.uuid {
                                continue;
                            }
                            if let Some(bytes) = zengge::parse_state_notification(&n.value) {
                                let hex: Vec<String> = bytes.iter().map(|b| format!("{b:02X}")).collect();
                                let _ = ev_tx.send(BleEvent::Log(format!(
                                    "SurpLife[{slot}] состояние: {}",
                                    hex.join(" ")
                                )));
                            }
                        }
                    });
                }
            }
        }

        // Красивое имя для интерфейса: рекламное имя, а если пустое — метка семейства.
        let suffix = &address[address.len().saturating_sub(5)..];
        let name = if adv_name.is_empty() {
            match kind {
                StripKind::Leddmx => format!("LED LAMP {suffix}"),
                StripKind::Melk => format!("MagicLantern {suffix}"),
                StripKind::Zengge => format!("SurpLife {suffix}"),
            }
        } else {
            adv_name.to_string()
        };

        let slot = self.devices.len();
        let info = DeviceInfo {
            slot,
            name,
            address: address.to_string(),
            kind,
            connected: true,
            on: false,
            rgb: Rgb::default(),
            brightness: 100,
            mode: LightMode::Static,
        };
        self.devices.push(Device {
            info,
            peripheral,
            driver: Driver::new(kind),
            write_char,
            anim_speed: 5,
            anim_phase: 0,
            anim_last: AnimState { on: false, rgb: Rgb::default(), bri: 0 },
        });
        Ok(())
    }

    /// Включает/выключает ленты по индексам.
    async fn power(&mut self, targets: &[usize], on: bool) {
        // Ошибки копим здесь, чтобы не занимать `self.devices` на время self.log().
        let mut errors = Vec::new();
        for &idx in targets {
            let Some(dev) = self.devices.get_mut(idx) else { continue };
            let packet = dev.driver.power(on);
            match dev.send(packet).await {
                Ok(()) => {
                    // Ручное вкл/выкл останавливает анимацию.
                    dev.info.on = on;
                    dev.info.mode = LightMode::Static;
                    dev.anim_last = AnimState { on, rgb: dev.info.rgb, bri: dev.info.brightness };
                }
                Err(e) => errors.push(format!("{}: {e:#}", dev.info.address)),
            }
        }
        for e in errors {
            self.log(e);
        }
        self.emit_devices();
    }

    /// Устанавливает цвет и яркость лентам по индексам.
    async fn set_rgb(&mut self, targets: &[usize], rgb: Rgb, brightness: u8) {
        let mut errors = Vec::new();
        for &idx in targets {
            let Some(dev) = self.devices.get_mut(idx) else { continue };
            // Сначала включаем ленту, чтобы цвет точно был виден.
            let on_packet = dev.driver.power(true);
            if let Err(e) = dev.send(on_packet).await {
                errors.push(format!("{}: {e:#}", dev.info.address));
            }
            let packet = dev.driver.rgb(rgb, brightness);
            match dev.send(packet).await {
                Ok(()) => {
                    dev.info.on = true;
                    dev.info.rgb = rgb;
                    dev.info.brightness = brightness;
                    // Установка цвета выключает мигание и возвращает статичный режим.
                    dev.info.mode = LightMode::Static;
                    dev.anim_last = AnimState { on: true, rgb, bri: brightness };
                }
                Err(e) => errors.push(format!("{}: {e:#}", dev.info.address)),
            }
        }
        for e in errors {
            self.log(e);
        }
        self.emit_devices();
    }

    /// Отправляет запрос состояния (только SurpLife).
    async fn query(&mut self, targets: &[usize]) {
        let mut errors = Vec::new();
        for &idx in targets {
            let Some(dev) = self.devices.get_mut(idx) else { continue };
            if let Some(packet) = dev.driver.state_query() {
                if let Err(e) = dev.send(packet).await {
                    errors.push(format!("{}: {e:#}", dev.info.address));
                }
            }
        }
        for e in errors {
            self.log(e);
        }
    }

    /// Переключает ленты в заданный режим (в т.ч. мигание).
    ///
    /// Для `Static` просто выставляет цвет; для анимаций запоминает
    /// базовый цвет/яркость/скорость и сбрасывает фазу, а кадры будут
    /// отправляться в [`ActorState::tick`].
    async fn set_mode(
        &mut self,
        targets: &[usize],
        mode: LightMode,
        speed: u8,
        rgb: Rgb,
        brightness: u8,
    ) {
        let speed = speed.clamp(1, 10);
        let brightness = brightness.clamp(1, 100);
        let mut errors = Vec::new();
        let mut animating = false;

        for &idx in targets {
            let Some(dev) = self.devices.get_mut(idx) else { continue };
            dev.anim_speed = speed;
            dev.anim_phase = 0;
            dev.info.mode = mode;
            dev.info.rgb = rgb;
            dev.info.brightness = brightness;
            dev.anim_last = AnimState { on: false, rgb: Rgb::default(), bri: 0 };

            if mode == LightMode::Static {
                // Статичный режим: сразу включаем и шлём цвет.
                let on = dev.driver.power(true);
                if let Err(e) = dev.send(on).await {
                    errors.push(format!("{}: {e:#}", dev.info.address));
                }
                let p = dev.driver.rgb(rgb, brightness);
                match dev.send(p).await {
                    Ok(()) => {
                        dev.info.on = true;
                        dev.anim_last = AnimState { on: true, rgb, bri: brightness };
                    }
                    Err(e) => errors.push(format!("{}: {e:#}", dev.info.address)),
                }
            } else {
                // Анимация: первый кадр отправит ближайший tick.
                dev.info.on = true;
                animating = true;
            }
        }
        for e in errors {
            self.log(e);
        }
        if animating {
            self.tick().await;
        }
        self.emit_devices();
    }

    /// Один тик анимации (вызывается каждые 50 мс из главного цикла).
    ///
    /// Для каждого устройства с активным режимом вычисляет желаемый кадр
    /// (вкл/выкл, цвет, яркость) и отправляет его, только если он отличается
    /// от предыдущего — так мы не забиваем BLE лишними пакетами.
    async fn tick(&mut self) {
        let mut errors = Vec::new();
        let mut changed = false;

        for dev in self.devices.iter_mut() {
            if dev.info.mode == LightMode::Static || !dev.info.connected {
                continue;
            }
            dev.anim_phase = dev.anim_phase.wrapping_add(1);
            let s = dev.anim_speed.max(1) as u32;
            let phase = dev.anim_phase;
            let base = dev.info.rgb;
            let bri = dev.info.brightness;

            // Желаемый кадр на этом тике.
            let want: AnimState = match dev.info.mode {
                LightMode::Static => continue,
                LightMode::Blink => {
                    // Полупериод: при скорости 5 — 10 тиков (0.5 с), т.е. ~1 Гц.
                    let half = (50 / s).max(2);
                    let on = (phase / half) % 2 == 0;
                    AnimState { on, rgb: base, bri }
                }
                LightMode::Strobe => {
                    // Быстрый строб: при скорости 5 — 2 тика (0.1 с), ~5 Гц.
                    let half = (10 / s).max(1);
                    let on = (phase / half) % 2 == 0;
                    AnimState { on, rgb: base, bri }
                }
                LightMode::Breathe => {
                    // Плавное изменение яркости по синусу от 15% до 100%.
                    let cycle = (400 / s).max(20);
                    let t = (phase % cycle) as f32 / cycle as f32;
                    let k = 0.15 + 0.85 * (0.5 - 0.5 * (2.0 * std::f32::consts::PI * t).cos());
                    let b = ((bri as f32 * k).round() as u8).clamp(1, 100);
                    AnimState { on: true, rgb: base, bri: b }
                }
                LightMode::Rainbow => {
                    // Полный оборот оттенка за цикл (при скорости 5 — ~4 с).
                    let cycle = (400 / s).max(20);
                    let hue = (phase % cycle) as f32 * 360.0 / cycle as f32;
                    AnimState { on: true, rgb: hsv_to_rgb(hue, 1.0, 1.0), bri }
                }
            };

            if want == dev.anim_last {
                continue; // кадр не изменился — ничего не шлём
            }

            // Если включаемся после выключенного состояния — шлём power on.
            if want.on && !dev.anim_last.on {
                let p = dev.driver.power(true);
                if let Err(e) = dev.send(p).await {
                    errors.push(format!("{}: {e:#}", dev.info.address));
                    continue;
                }
            }
            if !want.on {
                // Выключаемся (мигание/строб): шлём power off.
                let p = dev.driver.power(false);
                if let Err(e) = dev.send(p).await {
                    errors.push(format!("{}: {e:#}", dev.info.address));
                    continue;
                }
            } else if want.rgb != dev.anim_last.rgb
                || want.bri != dev.anim_last.bri
                || !dev.anim_last.on
            {
                // Включено и цвет/яркость изменились — шлём цвет.
                let p = dev.driver.rgb(want.rgb, want.bri);
                if let Err(e) = dev.send(p).await {
                    errors.push(format!("{}: {e:#}", dev.info.address));
                    continue;
                }
            }
            dev.anim_last = want;
            dev.info.on = want.on;
            if dev.info.mode == LightMode::Rainbow {
                dev.info.rgb = want.rgb;
            }
            changed = true;
        }

        for e in errors {
            self.log(e);
        }
        if changed {
            self.emit_devices();
        }
    }
}

/// Главный цикл BLE-актора: обрабатывает команды из канала.
async fn actor_main(
    mut cmd_rx: UnboundedReceiver<BleCommand>,
    ev_tx: UnboundedSender<BleEvent>,
) -> Result<()> {
    let mut state = ActorState {
        adapter: None,
        devices: Vec::new(),
        ev_tx,
    };

    // Сразу после запуска сканируем эфир.
    state.rescan().await;

    // Тикер анимаций: каждые 50 мс двигаем мигание/дыхание/радугу.
    let mut ticker = tokio::time::interval(Duration::from_millis(50));

    loop {
        tokio::select! {
            cmd = cmd_rx.recv() => match cmd {
                Some(BleCommand::Rescan) => state.rescan().await,
                Some(BleCommand::Power { targets, on }) => state.power(&targets, on).await,
                Some(BleCommand::SetRgb { targets, rgb, brightness }) => {
                    state.set_rgb(&targets, rgb, brightness).await
                }
                Some(BleCommand::Query { targets }) => state.query(&targets).await,
                Some(BleCommand::SetMode { targets, mode, speed, rgb, brightness }) => {
                    state.set_mode(&targets, mode, speed, rgb, brightness).await
                }
                None => break, // все отправители команд закрылись — выходим
            },
            _ = ticker.tick() => state.tick().await,
        }
    }
    Ok(())
}

/// Подключается к устройству и пытается определить семейство по его GATT-сервисам.
///
/// Возвращает `Ok(Some(kind))`, если найдена знакомая характеристика,
/// `Ok(None)` — если устройство подключилось, но это не наша лента,
/// `Err(_)` — если подключиться не удалось (например, чужое устройство).
async fn connect_and_identify(peripheral: &Peripheral) -> Result<Option<StripKind>> {
    // Подключение с таймаутом: некоторые устройства в эфире недоступны.
    tokio::time::timeout(Duration::from_secs(6), peripheral.connect())
        .await
        .map_err(|_| anyhow!("таймаут подключения"))?
        .context("ошибка подключения")?;

    // discover_services заполняет внутренний кэш, characteristics() его читает.
    peripheral
        .discover_services()
        .await
        .context("обнаружение сервисов")?;
    let chars: BTreeSet<Characteristic> = peripheral.characteristics();

    let has = |u: Uuid| chars.iter().any(|c| c.uuid == u);
    let kind = if has(UUID_MELK_WRITE) {
        Some(StripKind::Melk)
    } else if has(UUID_LEDDMX_WRITE) {
        Some(StripKind::Leddmx)
    } else if has(UUID_ZENGGE_WRITE) {
        Some(StripKind::Zengge)
    } else {
        None
    };

    if kind.is_none() {
        // Это не наша лента — вежливо отключаемся.
        let _ = peripheral.disconnect().await;
    }
    Ok(kind)
}

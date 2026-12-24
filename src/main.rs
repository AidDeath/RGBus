//! TUI-оболочка для управления четырьмя BLE-лентами (Ratatui + crossterm).
//!
//! Архитектура простая:
//! - BLE-актор (`rgbbus::ble`) живёт в tokio-задаче и владеет подключениями;
//! - главный поток рисует интерфейс и опрашивает клавиатуру;
//! - команды идут в актор через `cmd_tx`, события возвращаются через `ev_rx`.
//!
//! Управление:
//! - ↑/↓ — выбрать ленту (или строку слайдера, если фокус на слайдерах);
//! - Tab — переключить фокус «список лент» ↔ «слайдеры»;
//! - ←/→ — изменить выбранный слайдер (R, G, B или яркость);
//! - Enter — применить цвет/яркость к выбранной ленте (или ко всем при режиме «все»);
//! - 1..7 — быстрые пресеты цвета;
//! - Space — включить/выключить;
//! - +/- — яркость на 5% (сразу применяется);
//! - A — цель «выбранная» ↔ «все ленты»;
//! - I — запросить состояние SurpLife (ответ в лог);
//! - R — пересканировать и переподключить ленты;
//! - ? — справка; Q или Esc — выход.

use std::time::Duration;

use anyhow::Result;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph, Wrap};
use ratatui::Frame;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use rgbbus::ble::{self, BleCommand, BleEvent, DeviceInfo, LightMode};
use rgbbus::color::Rgb;
use rgbbus::protocol::StripKind;

/// Цвета-пресеты и их клавиши (цифры 1..7).
const PRESETS: [(&str, Rgb); 7] = [
    ("1 красный", Rgb::RED),
    ("2 зелёный", Rgb::GREEN),
    ("3 синий", Rgb::BLUE),
    ("4 жёлтый", Rgb::YELLOW),
    ("5 голубой", Rgb::CYAN),
    ("6 розовый", Rgb::MAGENTA),
    ("7 белый", Rgb::WHITE),
];

/// На что сейчас направлены клавиши изменения.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Focus {
    Devices,
    Sliders,
}

/// Всё состояние интерфейса.
struct App {
    devices: Vec<DeviceInfo>,
    selected: usize,
    focus: Focus,
    /// Выбранная строка слайдеров: 0=R, 1=G, 2=B, 3=яркость.
    slider_row: usize,
    /// Редактируемый цвет и яркость (применяются по Enter или сразу пресетом).
    edit: Rgb,
    edit_bri: u8,
    /// true — команды применяются ко всем лентам сразу (клавиша A).
    all_targets: bool,
    /// Скорость программных эффектов 1..=10 (клавиши [ и ]).
    anim_speed: u8,
    log: Vec<String>,
    show_help: bool,
    should_quit: bool,
}

impl App {
    fn new() -> Self {
        Self {
            devices: Vec::new(),
            selected: 0,
            focus: Focus::Devices,
            slider_row: 0,
            edit: Rgb::WHITE,
            edit_bri: 100,
            all_targets: false,
            anim_speed: 5,
            log: Vec::new(),
            show_help: false,
            should_quit: false,
        }
    }

    /// Добавить строку в лог (храним последние 100).
    fn push_log(&mut self, msg: String) {
        self.log.push(msg);
        if self.log.len() > 100 {
            self.log.remove(0);
        }
    }

    /// Список индексов-целей для команды.
    fn targets(&self) -> Vec<usize> {
        if self.all_targets {
            (0..self.devices.len()).collect()
        } else if self.selected < self.devices.len() {
            vec![self.selected]
        } else {
            Vec::new()
        }
    }

    /// Подтянуть редактируемые значения из выбранной ленты.
    fn sync_edit_from_selected(&mut self) {
        if let Some(d) = self.devices.get(self.selected) {
            self.edit = d.rgb;
            self.edit_bri = d.brightness;
        }
    }

    /// Обработать события от BLE-актора.
    fn handle_ble_event(&mut self, ev: BleEvent) {
        match ev {
            BleEvent::Devices(list) => {
                self.devices = list;
                if self.selected >= self.devices.len() {
                    self.selected = self.devices.len().saturating_sub(1);
                }
                self.sync_edit_from_selected();
            }
            BleEvent::Log(msg) => self.push_log(msg),
        }
    }
}

/// Запуск и главный цикл приложения.
#[tokio::main]
async fn main() -> Result<()> {
    // Каналы к BLE-актору и обратно.
    let (cmd_tx, mut ev_rx) = ble::spawn_actor();

    // ratatui::init() включает raw mode, альтернативный экран и panic-hook.
    let mut terminal = ratatui::init();
    let result = run(&mut terminal, cmd_tx, &mut ev_rx).await;
    ratatui::restore();
    result
}

/// Главный цикл: отрисовка → обработка событий BLE → опрос клавиатуры.
async fn run(
    terminal: &mut ratatui::DefaultTerminal,
    cmd_tx: UnboundedSender<BleCommand>,
    ev_rx: &mut UnboundedReceiver<BleEvent>,
) -> Result<()> {
    let mut app = App::new();

    loop {
        terminal.draw(|f| draw(f, &app))?;

        // Забираем все накопившиеся события от BLE без блокировки.
        while let Ok(ev) = ev_rx.try_recv() {
            app.handle_ble_event(ev);
        }

        if app.should_quit {
            break;
        }

        // crossterm::event::poll ждёт событие не дольше 50 мс — этого
        // достаточно, чтобы интерфейс оставался отзывчивым без 100% CPU.
        if crossterm::event::poll(Duration::from_millis(50))? {
            match crossterm::event::read()? {
                crossterm::event::Event::Key(key)
                    if key.kind == crossterm::event::KeyEventKind::Press =>
                {
                    handle_key(&mut app, key, &cmd_tx);
                }
                _ => {}
            }
        }
    }
    Ok(())
}

/// Обработка одной нажатой клавиши.
fn handle_key(app: &mut App, key: crossterm::event::KeyEvent, cmd_tx: &UnboundedSender<BleCommand>) {
    use crossterm::event::KeyCode;

    // В режиме справки любая клавиша (кроме ?/Esc/Q) её закрывает.
    if app.show_help {
        if matches!(key.code, KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('?')) {
            app.show_help = false;
        }
        return;
    }

    match key.code {
        KeyCode::Char('q') | KeyCode::Esc => app.should_quit = true,
        KeyCode::Char('?') => app.show_help = true,
        KeyCode::Tab => {
            app.focus = match app.focus {
                Focus::Devices => Focus::Sliders,
                Focus::Sliders => Focus::Devices,
            };
        }
        KeyCode::Up => match app.focus {
            Focus::Devices => {
                if !app.devices.is_empty() {
                    app.selected = app.selected.saturating_sub(1);
                    app.sync_edit_from_selected();
                }
            }
            Focus::Sliders => app.slider_row = app.slider_row.saturating_sub(1),
        },
        KeyCode::Down => match app.focus {
            Focus::Devices => {
                if app.selected + 1 < app.devices.len() {
                    app.selected += 1;
                    app.sync_edit_from_selected();
                }
            }
            Focus::Sliders => {
                if app.slider_row < 3 {
                    app.slider_row += 1;
                }
            }
        },
        KeyCode::Left => adjust_slider(app, -1),
        KeyCode::Right => adjust_slider(app, 1),
        KeyCode::Enter => {
            // Применяем отредактированный цвет и яркость к целям.
            let targets = app.targets();
            if !targets.is_empty() {
                let _ = cmd_tx.send(BleCommand::SetRgb {
                    targets,
                    rgb: app.edit,
                    brightness: app.edit_bri,
                });
            }
        }
        KeyCode::Char(' ') => {
            let targets = app.targets();
            if !targets.is_empty() {
                // Если хотя бы одна цель выключена — включаем все, иначе выключаем.
                let any_off = targets
                    .iter()
                    .filter_map(|&i| app.devices.get(i))
                    .any(|d| !d.on);
                let _ = cmd_tx.send(BleCommand::Power { targets, on: any_off });
            }
        }
        KeyCode::Char('a') | KeyCode::Char('A') => {
            app.all_targets = !app.all_targets;
        }
        KeyCode::Char('i') | KeyCode::Char('I') => {
            let targets = app.targets();
            if !targets.is_empty() {
                let _ = cmd_tx.send(BleCommand::Query { targets });
            }
        }
        KeyCode::Char('r') | KeyCode::Char('R') => {
            let _ = cmd_tx.send(BleCommand::Rescan);
        }
        // Режимы: B — мигание, T — строб, D — дыхание, H — радуга, S — статичный цвет.
        KeyCode::Char('b') | KeyCode::Char('B') => start_mode(app, LightMode::Blink, cmd_tx),
        KeyCode::Char('t') | KeyCode::Char('T') => start_mode(app, LightMode::Strobe, cmd_tx),
        KeyCode::Char('d') | KeyCode::Char('D') => start_mode(app, LightMode::Breathe, cmd_tx),
        KeyCode::Char('h') | KeyCode::Char('H') => start_mode(app, LightMode::Rainbow, cmd_tx),
        KeyCode::Char('s') | KeyCode::Char('S') => start_mode(app, LightMode::Static, cmd_tx),
        // Скорость эффектов: [ — медленнее, ] — быстрее.
        KeyCode::Char('[') => change_speed(app, -1, cmd_tx),
        KeyCode::Char(']') => change_speed(app, 1, cmd_tx),
        KeyCode::Char(c @ '1'..='7') => {
            // Пресет: сразу подставляем цвет и отправляем на цели.
            let idx = (c as u8 - b'1') as usize;
            let (_, rgb) = PRESETS[idx];
            app.edit = rgb;
            let targets = app.targets();
            if !targets.is_empty() {
                let _ = cmd_tx.send(BleCommand::SetRgb {
                    targets,
                    rgb,
                    brightness: app.edit_bri,
                });
            }
        }
        KeyCode::Char('+') | KeyCode::Char('=') => change_brightness(app, 5, cmd_tx),
        KeyCode::Char('-') | KeyCode::Char('_') => change_brightness(app, -5, cmd_tx),
        _ => {}
    }
}

/// Запускает режим (мигание/строб/дыхание/радуга/статичный) на выбранных целях.
fn start_mode(app: &App, mode: LightMode, cmd_tx: &UnboundedSender<BleCommand>) {
    let targets = app.targets();
    if targets.is_empty() {
        return;
    }
    let _ = cmd_tx.send(BleCommand::SetMode {
        targets,
        mode,
        speed: app.anim_speed,
        rgb: app.edit,
        brightness: app.edit_bri,
    });
}

/// Меняет скорость эффектов на ±1 и, если у выбранной ленты активен
/// режим, сразу перезапускает его с новой скоростью.
fn change_speed(app: &mut App, delta: i16, cmd_tx: &UnboundedSender<BleCommand>) {
    app.anim_speed = (app.anim_speed as i16 + delta).clamp(1, 10) as u8;
    // Если у выбранной ленты уже идёт анимация — обновляем скорость на целях.
    if let Some(d) = app.devices.get(app.selected) {
        if d.mode != LightMode::Static {
            start_mode(app, d.mode, cmd_tx);
        }
    }
}

/// Изменяет выбранный слайдер на `delta` (шаг 10 для RGB, 5 для яркости).
fn adjust_slider(app: &mut App, delta: i16) {
    match app.slider_row {
        0 => app.edit.r = step_u8(app.edit.r, delta * 10),
        1 => app.edit.g = step_u8(app.edit.g, delta * 10),
        2 => app.edit.b = step_u8(app.edit.b, delta * 10),
        _ => app.edit_bri = step_u8(app.edit_bri, delta * 5).clamp(1, 100),
    }
}

/// Прибавляет `delta` к `value` с насыщением в диапазоне 0..=255.
fn step_u8(value: u8, delta: i16) -> u8 {
    (value as i16 + delta).clamp(0, 255) as u8
}

/// Меняет яркость и сразу отправляет текущий цвет на цели.
fn change_brightness(app: &mut App, delta: i16, cmd_tx: &UnboundedSender<BleCommand>) {
    app.edit_bri = step_u8(app.edit_bri, delta).clamp(1, 100);
    let targets = app.targets();
    if !targets.is_empty() {
        let _ = cmd_tx.send(BleCommand::SetRgb {
            targets,
            rgb: app.edit,
            brightness: app.edit_bri,
        });
    }
}

/// RGB → цвет ratatui (для окрашивания «образцов» и слайдеров).
fn to_tui_color(rgb: Rgb) -> Color {
    Color::Rgb(rgb.r, rgb.g, rgb.b)
}

/// Полная отрисовка кадра.
fn draw(f: &mut Frame, app: &App) {
    // Внешняя раскладка: заголовок / основная область / лог / подсказка.
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(10),
            Constraint::Length(6),
            Constraint::Length(2),
        ])
        .split(f.area());

    draw_header(f, chunks[0], app);

    // Основная область делится на список лент слева и пульт справа.
    let main = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(45), Constraint::Percentage(55)])
        .split(chunks[1]);
    draw_device_list(f, main[0], app);
    draw_controls(f, main[1], app);
    draw_log(f, chunks[2], app);
    draw_footer(f, chunks[3], app);

    // Справка рисуется поверх всего экрана.
    if app.show_help {
        draw_help(f);
    }
}

/// Заголовок окна.
fn draw_header(f: &mut Frame, area: Rect, app: &App) {
    let connected = app.devices.iter().filter(|d| d.connected).count();
    let title = format!(
        " RGBus — RGB LED Control  •  подключено: {}/{}  •  цель: {}",
        connected,
        app.devices.len(),
        if app.all_targets { "ВСЕ ленты" } else { "выбранная лента" }
    );
    let p = Paragraph::new(title)
        .style(Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD))
        .alignment(Alignment::Center)
        .block(Block::default().borders(Borders::ALL).border_style(Style::default().fg(Color::DarkGray)));
    f.render_widget(p, area);
}

/// Левая панель: список найденных лент.
fn draw_device_list(f: &mut Frame, area: Rect, app: &App) {
    let items: Vec<ListItem> = if app.devices.is_empty() {
        vec![ListItem::new("  Поиск лент… (R — пересканировать)")]
    } else {
        app.devices
            .iter()
            .map(|d| {
                let status = if !d.connected {
                    Span::styled("✗ ", Style::default().fg(Color::Red))
                } else if d.on {
                    Span::styled("● ", Style::default().fg(Color::Green))
                } else {
                    Span::styled("○ ", Style::default().fg(Color::DarkGray))
                };
                // Квадратик-образец текущего цвета.
                let swatch = Span::styled(
                    "███",
                    Style::default().fg(to_tui_color(d.rgb)),
                );
                let label = match d.kind {
                    StripKind::Melk => "ML",
                    StripKind::Leddmx => "LAMP",
                    StripKind::Zengge => "SURP",
                };
                // Значок активного эффекта (если лента мигает/дышит/радуга).
                let mode_badge = match d.mode {
                    LightMode::Static => None,
                    LightMode::Blink => Some(" МИГАНИЕ "),
                    LightMode::Strobe => Some(" СТРОБ "),
                    LightMode::Breathe => Some(" ДЫХАНИЕ "),
                    LightMode::Rainbow => Some(" РАДУГА "),
                };
                let mut spans = vec![
                    status,
                    Span::styled(
                        format!("{:<16}", truncate(&d.name, 16)),
                        Style::default().add_modifier(Modifier::BOLD),
                    ),
                    swatch,
                    Span::raw(format!(" {:<4} ", label)),
                ];
                if let Some(badge) = mode_badge {
                    spans.push(Span::styled(
                        badge,
                        Style::default().fg(Color::Black).bg(Color::Magenta).add_modifier(Modifier::BOLD),
                    ));
                }
                spans.push(Span::styled(d.address.clone(), Style::default().fg(Color::DarkGray)));
                ListItem::new(Line::from(spans))
            })
            .collect()
    };

    let list = List::new(items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Ленты (↑↓) ")
                .border_style(Style::default().fg(if app.focus == Focus::Devices {
                    Color::Yellow
                } else {
                    Color::DarkGray
                })),
        )
        .highlight_style(Style::default().bg(Color::Rgb(40, 40, 60)).add_modifier(Modifier::BOLD))
        .highlight_symbol("▶ ");
    let mut state = ListState::default();
    if !app.devices.is_empty() {
        state.select(Some(app.selected));
    }
    f.render_stateful_widget(list, area, &mut state);
}

/// Правая панель: слайдеры R/G/B/яркость, образец цвета и пресеты.
fn draw_controls(f: &mut Frame, area: Rect, app: &App) {
    let block = Block::default()
        .borders(Borders::ALL)
        .title(" Цвет и яркость (Tab / ←→ / Enter) ")
        .border_style(Style::default().fg(if app.focus == Focus::Sliders {
            Color::Yellow
        } else {
            Color::DarkGray
        }));
    let inner = block.inner(area);
    f.render_widget(block, area);

    let mut lines: Vec<Line> = Vec::new();

    // Информация о выбранной ленте.
    if let Some(d) = app.devices.get(app.selected) {
        lines.push(Line::from(vec![
            Span::raw("Выбрано: "),
            Span::styled(d.name.clone(), Style::default().add_modifier(Modifier::BOLD)),
            Span::raw(format!("  [{}]", d.kind.label())),
        ]));
    } else {
        lines.push(Line::from("Нет подключённых лент"));
    }
    lines.push(Line::from(""));

    // Четыре слайдера. Ширина полосы — 24 символа.
    let rows: [(&str, u8, u16, Color); 4] = [
        ("R", app.edit.r, 255, Color::Red),
        ("G", app.edit.g, 255, Color::Green),
        ("B", app.edit.b, 255, Color::Blue),
        (
            "Ярк",
            app.edit_bri,
            100,
            Color::Rgb(200, 180, 60),
        ),
    ];
    for (i, (name, value, max, color)) in rows.iter().enumerate() {
        let width = 24usize;
        let filled = (*value as usize * width) / (*max as usize);
        let bar = format!("{}{}", "█".repeat(filled), "░".repeat(width - filled));
        let marker = if app.focus == Focus::Sliders && app.slider_row == i {
            "▶"
        } else {
            " "
        };
        let mut style = Style::default().fg(*color);
        if app.focus == Focus::Sliders && app.slider_row == i {
            style = style.add_modifier(Modifier::BOLD);
        }
        lines.push(Line::from(vec![
            Span::raw(format!("{marker} {name:<4} ")),
            Span::styled(bar, style),
            Span::raw(format!(" {value}")),
        ]));
    }
    lines.push(Line::from(""));

    // Образец редактируемого цвета.
    let sw = "████████████████";
    lines.push(Line::from(vec![
        Span::raw("Образец: "),
        Span::styled(sw, Style::default().fg(to_tui_color(app.edit))),
        Span::raw(format!(
            "  RGB({:>3},{:>3},{:>3})  яркость {:>3}%",
            app.edit.r, app.edit.g, app.edit.b, app.edit_bri
        )),
    ]));
    lines.push(Line::from(""));

    // Строка активного режима и скорости.
    let cur_mode = app
        .devices
        .get(app.selected)
        .map(|d| d.mode.label())
        .unwrap_or("—");
    lines.push(Line::from(vec![
        Span::styled("Режим: ", Style::default().fg(Color::Gray)),
        Span::styled(cur_mode.to_string(), Style::default().fg(Color::Magenta).add_modifier(Modifier::BOLD)),
        Span::raw(format!("   скорость: {}/10 ([ / ])", app.anim_speed)),
    ]));
    lines.push(Line::from(""));

    // Пресеты.
    lines.push(Line::from(Span::styled("Пресеты:", Style::default().fg(Color::Gray))));
    let mut preset_spans = Vec::new();
    for (label, rgb) in PRESETS.iter() {
        preset_spans.push(Span::styled(
            format!(" {label} "),
            Style::default().fg(Color::Black).bg(to_tui_color(*rgb)),
        ));
        preset_spans.push(Span::raw(" "));
    }
    lines.push(Line::from(preset_spans));

    let p = Paragraph::new(lines).wrap(Wrap { trim: false });
    f.render_widget(p, inner);
}

/// Панель лога (последние строки).
fn draw_log(f: &mut Frame, area: Rect, app: &App) {
    let tail: Vec<Line> = app
        .log
        .iter()
        .rev()
        .take(area.height.saturating_sub(2) as usize)
        .rev()
        .map(|s| Line::from(s.clone()))
        .collect();
    let p = Paragraph::new(tail).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Лог ")
            .border_style(Style::default().fg(Color::DarkGray)),
    );
    f.render_widget(p, area);
}

/// Нижняя строка с подсказкой по клавишам.
fn draw_footer(f: &mut Frame, area: Rect, _app: &App) {
    let p = Paragraph::new(
        "↑↓ выбор  Tab фокус  ←→ изменить  Enter цвет  1-7 пресеты  Space вкл/выкл  +/- яркость  A ВСЕ  B/T/D/H/S режимы  [ ] скорость  I запрос  R скан  ? справка  Q выход",
    )
    .style(Style::default().fg(Color::Gray));
    f.render_widget(p, area);
}

/// Всплывающее окно справки.
fn draw_help(f: &mut Frame) {
    let area = centered_rect(70, 24, f.area());
    f.render_widget(Clear, area);
    let text = vec![
        Line::from(Span::styled(
            "Управление",
            Style::default().add_modifier(Modifier::BOLD).fg(Color::Cyan),
        )),
        Line::from(""),
        Line::from("↑ / ↓      выбрать ленту или строку слайдера"),
        Line::from("Tab        переключить фокус: список лент ↔ слайдеры"),
        Line::from("← / →      уменьшить / увеличить выбранный компонент"),
        Line::from("Enter      применить цвет и яркость к цели"),
        Line::from("1..7       пресеты: красный, зелёный, синий, жёлтый,"),
        Line::from("           голубой, розовый, белый"),
        Line::from("Space      включить / выключить цель"),
        Line::from("+ / -      яркость ±5% (применяется сразу)"),
        Line::from("A          цель: выбранная лента ↔ ВСЕ ленты сразу"),
        Line::from("           (общее управление: цвет, яркость, питание, режимы)"),
        Line::from("B / T      мигание / быстрый строб текущим цветом"),
        Line::from("D          дыхание (плавная яркость)"),
        Line::from("H          радуга (плавная смена оттенка)"),
        Line::from("S          остановить эффект, статичный цвет"),
        Line::from("[ / ]      скорость эффектов 1..10"),
        Line::from("I          запросить состояние SurpLife"),
        Line::from("R          пересканировать эфир и переподключиться"),
        Line::from("? / Esc    закрыть справку;  Q — выход"),
        Line::from(""),
        Line::from(Span::styled(
            "Ленты должны быть отключены от телефонных приложений!",
            Style::default().fg(Color::Yellow),
        )),
    ];
    let p = Paragraph::new(text)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Справка ")
                .border_style(Style::default().fg(Color::Yellow)),
        )
        .wrap(Wrap { trim: false });
    f.render_widget(p, area);
}

/// Прямоугольник по центру экрана заданной ширины/высоты (в процентах/строках).
fn centered_rect(percent_x: u16, height: u16, area: Rect) -> Rect {
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Min(0),
            Constraint::Length(height.min(area.height)),
            Constraint::Min(0),
        ])
        .split(area);
    let horizontal = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(vertical[1]);
    horizontal[1]
}

/// Обрезает строку до `max` символов (по количеству `char`, а не байт).
fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        s.chars().take(max).collect()
    }
}

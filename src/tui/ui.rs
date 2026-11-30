use crossterm::{
    cursor::{Hide, Show},
    execute,
    terminal::{
        Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode,
        enable_raw_mode,
    },
};
use ratatui::{
    Frame, Terminal,
    backend::CrosstermBackend,
    layout::{Alignment, Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{
        Axis, Block, BorderType, Borders, Chart, Dataset, GraphType, Paragraph, Row, Table,
        canvas::{Canvas, Circle, Line as CanvasLine},
    },
};
use std::{
    collections::VecDeque,
    f64::consts::{FRAC_PI_2, TAU},
    io::{Stdout, stdout},
};

use crate::{
    app::{App, AppError},
    motor::{CurrentMa, MotorMode, MotorStatus},
    storage::MotorRow,
};

const ACCENT: Color = Color::Cyan;
const TEXT: Color = Color::White;
const MUTED: Color = Color::DarkGray;
const ACTIVE: Color = Color::Green;
const NEEDLE: Color = Color::Yellow;

pub struct Tui {
    terminal: Terminal<CrosstermBackend<Stdout>>,
}

impl Tui {
    pub fn new() -> Result<Self, AppError> {
        let backend = CrosstermBackend::new(stdout());
        let terminal = Terminal::new(backend)?;
        Ok(Self { terminal })
    }

    pub fn init(&self) -> Result<(), AppError> {
        enable_raw_mode()?;
        execute!(stdout(), EnterAlternateScreen, Hide, Clear(ClearType::All))?;
        Ok(())
    }

    pub fn restore(&self) -> Result<(), AppError> {
        disable_raw_mode()?;
        execute!(stdout(), LeaveAlternateScreen, Show)?;
        Ok(())
    }

    pub fn draw(&mut self, app: &App) -> Result<(), AppError> {
        self.terminal.draw(|frame| {
            let [header, body, footer] = Layout::vertical([
                Constraint::Length(3),
                Constraint::Min(0),
                Constraint::Length(1),
            ])
            .areas(frame.area());

            let [left, right] = Layout::horizontal([
                Constraint::Percentage(65),
                Constraint::Percentage(35),
            ])
            .areas(body);

            let [top_right, bottom_right] =
                Layout::vertical([Constraint::Percentage(55), Constraint::Percentage(45)])
                    .areas(right);

            Self::draw_header(frame, header, app);
            match app.table() {
                Some(rows) => Self::draw_table(frame, body, rows),
                None => {
                    Self::draw_left(frame, left, app);
                    Self::draw_top_right(frame, top_right, app.current_history());
                    Self::draw_bottom_right(frame, bottom_right, app);
                }
            }
            Self::draw_footer(frame, footer);
        })?;
        Ok(())
    }

    fn draw_header(frame: &mut Frame, area: Rect, app: &App) {
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(MUTED))
            .title(Span::styled(
                " Practica 6 ",
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
            ));
        let inner = block.inner(area);
        frame.render_widget(block, area);

        let [title_area, status_area] =
            Layout::horizontal([Constraint::Min(0), Constraint::Length(16)]).areas(inner);

        let title = Line::from(vec![
            Span::styled(
                "Motor paso a paso",
                Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
            ),
            Span::styled("  ·  control Bluetooth", Style::default().fg(MUTED)),
        ]);
        frame.render_widget(Paragraph::new(title), title_area);

        let (label, color) = match app.state().status() {
            Ok(MotorStatus::Active) => ("● ACTIVO", ACTIVE),
            _ => ("● DETENIDO", Color::Gray),
        };
        let status = Paragraph::new(Span::styled(
            label,
            Style::default().fg(color).add_modifier(Modifier::BOLD),
        ))
        .alignment(Alignment::Right);
        frame.render_widget(status, status_area);
    }

    /// Region 1: circle with 8 sticks outside + center ball with a stick.
    fn draw_left(frame: &mut Frame, area: Rect, app: &App) {
        let degrees = app.angle_degrees();
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(MUTED))
            .title(Span::styled(" Posición ", Style::default().fg(ACCENT)))
            .title(Span::styled(
                format!(" {degrees:.1}° "),
                Style::default().fg(NEEDLE).add_modifier(Modifier::BOLD),
            ));
        let inner = block.inner(area);

        // Braille = 2x4 dots per cell, so dots are ~square: circle stays round.
        let w = inner.width as f64 * 2.0;
        let h = inner.height as f64 * 4.0;
        if w <= 0.0 || h <= 0.0 {
            frame.render_widget(block, area);
            return;
        }
        let r = w.min(h) / 2.0 * 0.6;
        let angle = degrees.to_radians() + FRAC_PI_2;
        let (dx, dy) = (angle.cos(), angle.sin());

        let canvas = Canvas::default()
            .block(block)
            .x_bounds([-w / 2.0, w / 2.0])
            .y_bounds([-h / 2.0, h / 2.0])
            .paint(move |ctx| {
                ctx.draw(&Circle {
                    x: 0.0,
                    y: 0.0,
                    radius: r,
                    color: ACCENT,
                });

                // 8 sticks outside the circumference (cardinal ones brighter).
                for k in 0..8 {
                    let a = TAU * k as f64 / 8.0;
                    let (length, color) = if k % 2 == 0 {
                        (1.32, ACCENT)
                    } else {
                        (1.22, MUTED)
                    };
                    ctx.draw(&CanvasLine {
                        x1: r * a.cos(),
                        y1: r * a.sin(),
                        x2: r * length * a.cos(),
                        y2: r * length * a.sin(),
                        color,
                    });
                }

                let ball_r = (r * 0.08).max(0.8);
                let needle_length = r * 0.82;
                ctx.draw(&Circle {
                    x: 0.0,
                    y: 0.0,
                    radius: ball_r,
                    color: NEEDLE,
                });
                ctx.draw(&CanvasLine {
                    x1: ball_r * dx,
                    y1: ball_r * dy,
                    x2: needle_length * dx,
                    y2: needle_length * dy,
                    color: NEEDLE,
                });
            });

        frame.render_widget(canvas, area);
    }

    /// Region 2: consumption history.
    fn draw_top_right(frame: &mut Frame, area: Rect, history: &VecDeque<CurrentMa>) {
        let title = match history.back() {
            Some(current) => format!(" Consumo · {current} mA "),
            None => " Consumo ".to_string(),
        };
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(MUTED))
            .title(Span::styled(title, Style::default().fg(ACCENT)));

        let inner = block.inner(area);
        frame.render_widget(block, area);

        if history.is_empty() {
            let [_, middle, _] = Layout::vertical([
                Constraint::Min(0),
                Constraint::Length(1),
                Constraint::Min(0),
            ])
            .areas(inner);
            let waiting = Paragraph::new("Esperando datos…")
                .alignment(Alignment::Center)
                .style(Style::default().fg(MUTED));
            frame.render_widget(waiting, middle);
            return;
        }

        let data: Vec<(f64, f64)> = history
            .iter()
            .enumerate()
            .map(|(index, current)| (index as f64, *current as f64))
            .collect();

        let dataset = Dataset::default()
            .name("Corriente")
            .data(&data)
            .graph_type(GraphType::Line)
            .style(Style::default().fg(ACCENT));

        let x_axis = Axis::default()
            .title("Muestras")
            .style(Color::White)
            .bounds([0.0, 14.0])
            .labels(["0", "7", "14"]);

        let y_axis = Axis::default()
            .title("mA")
            .style(Color::White)
            .bounds([0.0, 250.0])
            .labels(["0", "100", "250"]);

        let chart = Chart::new(vec![dataset]).x_axis(x_axis).y_axis(y_axis);

        frame.render_widget(chart, inner);
    }

    /// Region 3: telemetry.
    fn draw_bottom_right(frame: &mut Frame, area: Rect, app: &App) {
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(MUTED))
            .title(Span::styled(" Estado ", Style::default().fg(ACCENT)));
        let inner = block.inner(area);
        frame.render_widget(block, area);

        let (status, status_color) = match app.state().status() {
            Ok(MotorStatus::Active) => ("ACTIVO", ACTIVE),
            Ok(MotorStatus::Stopped) => ("DETENIDO", Color::Gray),
            Err(_) => ("—", MUTED),
        };
        let mode = match app.state().mode() {
            Ok(MotorMode::Simple) => "Simple",
            Ok(MotorMode::HalfStep) => "Medio paso",
            Ok(MotorMode::DoubleStep) => "Doble paso",
            Err(_) => "—",
        };
        let coils: String = app
            .state()
            .coils()
            .unwrap_or([false; 4])
            .iter()
            .map(|on| if *on { '1' } else { '0' })
            .collect();
        let step = app.state().current_step().unwrap_or(0);

        let rows = vec![
            info_row("Estado", status.to_string(), status_color),
            info_row("Modo", mode.to_string(), TEXT),
            info_row("Ángulo", format!("{:.1}°", app.angle_degrees()), NEEDLE),
            info_row("Paso", format!("P{step} · coils {coils}"), TEXT),
            info_row("Corriente", format!("{} mA", app.current().unwrap_or(0)), TEXT),
            info_row(
                "Consumo",
                format!("{} µAh", app.accumulator().total()),
                TEXT,
            ),
        ];
        frame.render_widget(Paragraph::new(rows), inner);
    }

    /// Vista de la tabla `motor` (tecla m): reemplaza los tres paneles del cuerpo.
    fn draw_table(frame: &mut Frame, area: Rect, rows: &[MotorRow]) {
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(MUTED))
            .title(Span::styled(
                format!(" Tabla motor · {} registros ", rows.len()),
                Style::default().fg(ACCENT),
            ));

        let header = Row::new(["Fecha", "Tipo", "Dirección", "Consumo µAh", "Ángulo"])
            .style(Style::default().fg(ACCENT).add_modifier(Modifier::BOLD));
        let lines = rows.iter().map(|row| {
            Row::new([
                row.created.clone(),
                row.kind.clone(),
                row.direction.clone(),
                format!("{:.0}", row.consumption),
                format!("{:.1}°", row.angle),
            ])
            .style(Style::default().fg(TEXT))
        });
        let widths = [
            Constraint::Length(21),
            Constraint::Min(12),
            Constraint::Length(11),
            Constraint::Length(13),
            Constraint::Length(10),
        ];

        frame.render_widget(Table::new(lines, widths).header(header).block(block), area);
    }

    fn draw_footer(frame: &mut Frame, area: Rect) {
        let keys: Vec<Span> = [
            ("a/b", "Simple"),
            ("c/d", "Medio"),
            ("e/f", "Doble"),
            ("m", "Tabla"),
            ("x", "Detener"),
            ("q", "Salir"),
        ]
        .into_iter()
        .flat_map(|(key, action)| {
            [
                Span::styled(
                    format!(" {key} "),
                    Style::default()
                        .fg(Color::Black)
                        .bg(ACCENT)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(format!(" {action}  "), Style::default().fg(MUTED)),
            ]
        })
        .collect();

        frame.render_widget(
            Paragraph::new(Line::from(keys)).alignment(Alignment::Center),
            area,
        );
    }
}

fn info_row(label: &'static str, value: String, color: Color) -> Line<'static> {
    Line::from(vec![
        Span::styled(
            format!(" {label:<10}"),
            Style::default().fg(MUTED),
        ),
        Span::styled(
            value,
            Style::default().fg(color).add_modifier(Modifier::BOLD),
        ),
    ])
}

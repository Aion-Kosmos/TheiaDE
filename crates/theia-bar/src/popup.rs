//! Interactive popup overlays for bar widgets (calendar, weather forecast,
//! and system tray context menus).

use chrono::{Datelike, Local, NaiveDate};
use tiny_skia::{Color, Pixmap};
use theia_text::{Role, TextSystem};
use theia_ui::{
    clear, fill_rect, fill_rounded_rect, stroke_rounded_rect, Metrics, Theme,
};

use crate::widgets::systray::FetchedTrayMenu;
use crate::widgets::weather::{wmo_icon, wmo_label, WeatherData};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PopupAction {
    None,
    Redraw,
    Close,
    TrayClick {
        bus: String,
        menu_path: String,
        id: i32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CalBtn {
    PrevMonth,
    Today,
    NextMonth,
    Close,
}

#[derive(Debug, Clone)]
pub struct CalendarState {
    pub year: i32,
    pub month: u32,
    buttons: Vec<(f32, f32, f32, f32, CalBtn)>,
}

impl CalendarState {
    pub fn current() -> Self {
        let today = Local::now().date_naive();
        Self {
            year: today.year(),
            month: today.month(),
            buttons: Vec::new(),
        }
    }

    pub fn prev_month(&mut self) {
        if self.month == 1 {
            self.month = 12;
            self.year -= 1;
        } else {
            self.month -= 1;
        }
    }

    pub fn next_month(&mut self) {
        if self.month == 12 {
            self.month = 1;
            self.year += 1;
        } else {
            self.month += 1;
        }
    }

    pub fn jump_today(&mut self) {
        let today = Local::now().date_naive();
        self.year = today.year();
        self.month = today.month();
    }
}

pub enum PopupContent {
    Calendar(CalendarState),
    Weather {
        data: Option<WeatherData>,
        close_rect: (f32, f32, f32, f32),
    },
    TrayMenu {
        menu: FetchedTrayMenu,
        /// (y0, y1, item_index) for clickable rows.
        rows: Vec<(f32, f32, usize)>,
        width: u32,
        height: u32,
    },
}

impl PopupContent {
    pub fn widget_name(&self) -> &'static str {
        match self {
            Self::Calendar(_) => "clock",
            Self::Weather { .. } => "weather",
            Self::TrayMenu { .. } => "systray",
        }
    }

    pub fn size(&mut self, text: &mut TextSystem, m: &Metrics) -> (u32, u32) {
        match self {
            Self::Calendar(_) => (m.px(268.0).round() as u32, m.px(276.0).round() as u32),
            Self::Weather { data, .. } => {
                let rows = data
                    .as_ref()
                    .map_or(1, |d| d.hourly.len().clamp(1, 6));
                let w = if data.as_ref().is_some_and(|d| d.hourly.len() > 6) {
                    m.px(350.0)
                } else {
                    m.px(240.0)
                };
                let h = m.px(116.0) + rows as f32 * m.px(24.0) + m.px(14.0);
                (w.round() as u32, h.round() as u32)
            }
            Self::TrayMenu {
                menu,
                width,
                height,
                ..
            } => {
                let pad_x = m.px(14.0);
                let mut max_w = if menu.title.is_empty() {
                    m.px(150.0)
                } else {
                    text.measure(&menu.title, Role::UI, m.small).0 + pad_x * 2.0
                };
                for it in &menu.items {
                    if !it.is_separator {
                        let tw = text.measure(&it.label, Role::UI, m.font).0;
                        max_w = max_w.max(tw + pad_x * 2.0 + m.px(22.0));
                    }
                }
                let w = max_w.clamp(m.px(160.0), m.px(320.0)).round() as u32;
                let row_h = m.px(28.0);
                let sep_h = m.px(9.0);
                let mut h = m.px(10.0);
                if !menu.title.is_empty() {
                    h += m.px(26.0);
                }
                for it in &menu.items {
                    h += if it.is_separator { sep_h } else { row_h };
                }
                h += m.px(6.0);
                *width = w;
                *height = h.round() as u32;
                (*width, *height)
            }
        }
    }

    pub fn render(
        &mut self,
        w: u32,
        h: u32,
        text: &mut TextSystem,
        theme: &Theme,
        m: &Metrics,
        hover: Option<(f32, f32)>,
    ) -> Vec<u8> {
        let Some(mut pixmap) = Pixmap::new(w, h) else {
            return Vec::new();
        };
        clear(&mut pixmap, Color::TRANSPARENT);
        let fw = w as f32;
        let fh = h as f32;
        let r = m.radius * 1.4;
        fill_rounded_rect(&mut pixmap, 0.0, 0.0, fw, fh, r, theme.bg);
        stroke_rounded_rect(
            &mut pixmap,
            0.5,
            0.5,
            fw - 1.0,
            fh - 1.0,
            r,
            theme.border,
            1.0,
        );

        match self {
            Self::Calendar(cal) => render_calendar(&mut pixmap, fw, text, theme, m, hover, cal),
            Self::Weather { data, close_rect } => {
                render_weather(&mut pixmap, fw, text, theme, m, hover, data.as_ref(), close_rect);
            }
            Self::TrayMenu { menu, rows, .. } => {
                render_tray_menu(&mut pixmap, fw, text, theme, m, hover, menu, rows);
            }
        }

        pixmap.take()
    }

    pub fn on_click(&mut self, x: f32, y: f32) -> PopupAction {
        match self {
            Self::Calendar(cal) => {
                for &(bx, by, bw, bh, btn) in &cal.buttons {
                    if x >= bx && x <= bx + bw && y >= by && y <= by + bh {
                        match btn {
                            CalBtn::PrevMonth => {
                                cal.prev_month();
                                return PopupAction::Redraw;
                            }
                            CalBtn::NextMonth => {
                                cal.next_month();
                                return PopupAction::Redraw;
                            }
                            CalBtn::Today => {
                                cal.jump_today();
                                return PopupAction::Redraw;
                            }
                            CalBtn::Close => return PopupAction::Close,
                        }
                    }
                }
                PopupAction::None
            }
            Self::Weather { close_rect, .. } => {
                let (bx, by, bw, bh) = *close_rect;
                if x >= bx && x <= bx + bw && y >= by && y <= by + bh {
                    PopupAction::Close
                } else {
                    PopupAction::None
                }
            }
            Self::TrayMenu { menu, rows, .. } => {
                for &(y0, y1, idx) in rows.iter() {
                    if y >= y0 && y <= y1 {
                        if let Some(it) = menu.items.get(idx) {
                            if it.enabled && !it.is_separator {
                                return PopupAction::TrayClick {
                                    bus: menu.bus.clone(),
                                    menu_path: menu.menu_path.clone(),
                                    id: it.id,
                                };
                            }
                        }
                    }
                }
                PopupAction::None
            }
        }
    }
}

fn hovered(hover: Option<(f32, f32)>, x: f32, y: f32, w: f32, h: f32) -> bool {
    hover.is_some_and(|(hx, hy)| hx >= x && hx <= x + w && hy >= y && hy <= y + h)
}

fn draw_close_btn(
    pixmap: &mut Pixmap,
    text: &mut TextSystem,
    theme: &Theme,
    m: &Metrics,
    hover: Option<(f32, f32)>,
    rect: (f32, f32, f32),
) -> (f32, f32, f32, f32) {
    let (x, y, size) = rect;
    if hovered(hover, x, y, size, size) {
        fill_rounded_rect(pixmap, x, y, size, size, m.radius * 0.7, theme.surface_hi);
    }
    let (cw, _) = text.measure("×", Role::UI, m.font);
    text.draw(
        pixmap,
        "×",
        x + (size - cw) / 2.0,
        y + (size - m.font) / 2.0,
        Role::UI,
        m.font,
        theme.text_dim,
    );
    (x, y, size, size)
}

// ─── calendar ────────────────────────────────────────────────────────────────

fn month_name(m: u32) -> &'static str {
    match m {
        1 => "January",
        2 => "February",
        3 => "March",
        4 => "April",
        5 => "May",
        6 => "June",
        7 => "July",
        8 => "August",
        9 => "September",
        10 => "October",
        11 => "November",
        12 => "December",
        _ => "",
    }
}

pub fn days_in_month(year: i32, month: u32) -> u32 {
    let (ny, nm) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    NaiveDate::from_ymd_opt(ny, nm, 1)
        .and_then(|d| d.pred_opt())
        .map_or(30, |d| d.day())
}

/// Build the 42-cell (6x7, Monday-first) calendar grid for `(year, month)`.
/// Each entry is `(day_number, is_current_month, is_today)`.
pub fn calendar_grid(year: i32, month: u32, today: NaiveDate) -> [(u32, bool, bool); 42] {
    let first = NaiveDate::from_ymd_opt(year, month, 1).unwrap_or(today);
    let offset = first.weekday().num_days_from_monday();
    let (py, pm) = if month == 1 {
        (year - 1, 12)
    } else {
        (year, month - 1)
    };
    let prev_days = days_in_month(py, pm);
    let cur_days = days_in_month(year, month);

    let mut cells = [(1, false, false); 42];
    for (i, cell) in cells.iter_mut().enumerate() {
        let idx = i as u32;
        if idx < offset {
            let d = prev_days - (offset - 1 - idx);
            *cell = (d, false, false);
        } else if idx < offset + cur_days {
            let d = idx - offset + 1;
            let is_today = year == today.year() && month == today.month() && d == today.day();
            *cell = (d, true, is_today);
        } else {
            let d = idx - (offset + cur_days) + 1;
            *cell = (d, false, false);
        }
    }
    cells
}

fn render_calendar(
    pixmap: &mut Pixmap,
    fw: f32,
    text: &mut TextSystem,
    theme: &Theme,
    m: &Metrics,
    hover: Option<(f32, f32)>,
    cal: &mut CalendarState,
) {
    cal.buttons.clear();
    let pad = m.px(14.0);
    let today = Local::now().date_naive();

    // Top row: Today's full date + close button
    let date_banner = today.format("%A, %b %d").to_string();
    text.draw(
        pixmap,
        &date_banner,
        pad,
        pad,
        Role::UI,
        m.small,
        theme.accent,
    );
    let btn_sz = m.px(22.0);
    let close_rect = draw_close_btn(
        pixmap,
        text,
        theme,
        m,
        hover,
        (fw - pad - btn_sz, pad - m.px(2.0), btn_sz),
    );
    cal.buttons.push((
        close_rect.0,
        close_rect.1,
        close_rect.2,
        close_rect.3,
        CalBtn::Close,
    ));

    // Month / Year + navigation buttons
    let nav_y = pad + m.px(24.0);
    let title = format!("{} {}", month_name(cal.month), cal.year);
    text.draw(pixmap, &title, pad, nav_y + m.px(2.0), Role::UI, m.font, theme.text);

    let next_x = fw - pad - btn_sz;
    let today_w = m.px(20.0);
    let today_x = next_x - m.px(4.0) - today_w;
    let prev_x = today_x - m.px(4.0) - btn_sz;

    for (bx, bw, label, kind) in [
        (prev_x, btn_sz, "<", CalBtn::PrevMonth),
        (today_x, today_w, "•", CalBtn::Today),
        (next_x, btn_sz, ">", CalBtn::NextMonth),
    ] {
        if hovered(hover, bx, nav_y, bw, btn_sz) {
            fill_rounded_rect(pixmap, bx, nav_y, bw, btn_sz, m.radius * 0.7, theme.surface_hi);
        }
        let (lw, _) = text.measure(label, Role::UI, m.font);
        text.draw(
            pixmap,
            label,
            bx + (bw - lw) / 2.0,
            nav_y + (btn_sz - m.font) / 2.0,
            Role::UI,
            m.font,
            theme.text,
        );
        cal.buttons.push((bx, nav_y, bw, btn_sz, kind));
    }

    // Weekday header
    let grid_y = nav_y + m.px(32.0);
    let cell_w = (fw - pad * 2.0) / 7.0;
    let cell_h = m.px(28.0);
    for (col, wd) in ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"].iter().enumerate() {
        let cx = pad + col as f32 * cell_w;
        let (lw, _) = text.measure(wd, Role::UI, m.small);
        text.draw(
            pixmap,
            wd,
            cx + (cell_w - lw) / 2.0,
            grid_y,
            Role::UI,
            m.small,
            theme.text_dim,
        );
    }

    // 6x7 day cells
    let days_y = grid_y + m.px(22.0);
    let cells = calendar_grid(cal.year, cal.month, today);
    for (i, &(day, in_month, is_today)) in cells.iter().enumerate() {
        let col = (i % 7) as f32;
        let row = (i / 7) as f32;
        let cx = pad + col * cell_w;
        let cy = days_y + row * cell_h;
        if is_today {
            let pill = cell_w.min(cell_h) - m.px(4.0);
            fill_rounded_rect(
                pixmap,
                cx + (cell_w - pill) / 2.0,
                cy + (cell_h - pill) / 2.0,
                pill,
                pill,
                m.radius,
                theme.accent,
            );
        }
        let s = format!("{day}");
        let (lw, _) = text.measure(&s, Role::Mono, m.small);
        let fg = if is_today {
            theme.bg
        } else if in_month {
            theme.text
        } else {
            theme.text_dim
        };
        text.draw(
            pixmap,
            &s,
            cx + (cell_w - lw) / 2.0,
            cy + (cell_h - m.small) / 2.0,
            Role::Mono,
            m.small,
            fg,
        );
    }
}

// ─── weather ─────────────────────────────────────────────────────────────────

#[allow(clippy::too_many_arguments)]
fn render_weather(
    pixmap: &mut Pixmap,
    fw: f32,
    text: &mut TextSystem,
    theme: &Theme,
    m: &Metrics,
    hover: Option<(f32, f32)>,
    data: Option<&WeatherData>,
    close_rect: &mut (f32, f32, f32, f32),
) {
    let pad = m.px(14.0);
    let btn_sz = m.px(22.0);
    *close_rect = draw_close_btn(
        pixmap,
        text,
        theme,
        m,
        hover,
        (fw - pad - btn_sz, pad - m.px(2.0), btn_sz),
    );

    let Some(data) = data else {
        text.draw(
            pixmap,
            "Weather unavailable",
            pad,
            pad,
            Role::UI,
            m.font,
            theme.text_dim,
        );
        return;
    };

    let t_unit = if data.imperial { "°F" } else { "°C" };
    let w_unit = if data.imperial { "mph" } else { "km/h" };

    // Current summary
    let headline = format!(
        "{}  {:.0}{t_unit}  {}",
        wmo_icon(data.current.code),
        data.current.temp,
        wmo_label(data.current.code)
    );
    text.draw(pixmap, &headline, pad, pad, Role::UI, m.font * 1.15, theme.text);

    // Extra current metrics
    let mut details = Vec::new();
    if let Some(fl) = data.feels_like {
        details.push(format!("Feels {fl:.0}{t_unit}"));
    }
    if let Some(hum) = data.humidity {
        details.push(format!("Humidity {hum}%"));
    }
    if let Some(wind) = data.wind_speed {
        details.push(format!("Wind {wind:.0} {w_unit}"));
    }
    let detail_line = details.join("  •  ");
    text.draw(
        pixmap,
        &detail_line,
        pad,
        pad + m.px(26.0),
        Role::UI,
        m.small,
        theme.text_dim,
    );

    // Divider
    let div_y = pad + m.px(48.0);
    fill_rect(pixmap, pad, div_y, fw - pad * 2.0, 1.0, theme.border);

    text.draw(
        pixmap,
        "Hourly Forecast",
        pad,
        div_y + m.px(10.0),
        Role::UI,
        m.small,
        theme.accent,
    );

    let list_y = div_y + m.px(32.0);
    let row_h = m.px(24.0);
    let two_cols = data.hourly.len() > 6;
    let col_w = if two_cols {
        (fw - pad * 2.0 - m.px(16.0)) / 2.0
    } else {
        fw - pad * 2.0
    };

    for (i, entry) in data.hourly.iter().take(12).enumerate() {
        let col = if two_cols { i / 6 } else { 0 };
        let row = if two_cols { i % 6 } else { i };
        let rx = pad + col as f32 * (col_w + m.px(16.0));
        let ry = list_y + row as f32 * row_h;

        text.draw(
            pixmap,
            &entry.time,
            rx,
            ry,
            Role::Mono,
            m.small,
            theme.text_dim,
        );
        let icon = wmo_icon(entry.code);
        text.draw(
            pixmap,
            icon,
            rx + m.px(48.0),
            ry,
            Role::UI,
            m.small,
            theme.text,
        );
        let temp_s = format!("{:.0}{t_unit}", entry.temp);
        text.draw(
            pixmap,
            &temp_s,
            rx + m.px(74.0),
            ry,
            Role::Mono,
            m.small,
            theme.text,
        );
        if let Some(p) = entry.precip_prob.filter(|&p| p > 0) {
            let ps = format!("{p}%");
            let (pw, _) = text.measure(&ps, Role::Mono, m.small);
            text.draw(
                pixmap,
                &ps,
                rx + col_w - pw,
                ry,
                Role::Mono,
                m.small,
                theme.accent,
            );
        }
    }
}

// ─── systray context menu ────────────────────────────────────────────────────

#[allow(clippy::too_many_arguments)]
fn render_tray_menu(
    pixmap: &mut Pixmap,
    fw: f32,
    text: &mut TextSystem,
    theme: &Theme,
    m: &Metrics,
    hover: Option<(f32, f32)>,
    menu: &FetchedTrayMenu,
    rows: &mut Vec<(f32, f32, usize)>,
) {
    rows.clear();
    let pad_x = m.px(14.0);
    let mut y = m.px(8.0);

    if !menu.title.is_empty() {
        text.draw(
            pixmap,
            &menu.title,
            pad_x,
            y + m.px(2.0),
            Role::UI,
            m.small,
            theme.text_dim,
        );
        y += m.px(22.0);
        fill_rect(pixmap, pad_x, y, fw - pad_x * 2.0, 1.0, theme.border);
        y += m.px(5.0);
    }

    let row_h = m.px(28.0);
    let sep_h = m.px(9.0);
    for (idx, item) in menu.items.iter().enumerate() {
        if item.is_separator {
            fill_rect(
                pixmap,
                pad_x,
                y + sep_h / 2.0,
                fw - pad_x * 2.0,
                1.0,
                theme.border,
            );
            y += sep_h;
            continue;
        }
        let is_hover = item.enabled && hovered(hover, m.px(4.0), y, fw - m.px(8.0), row_h);
        if is_hover {
            fill_rounded_rect(
                pixmap,
                m.px(6.0),
                y + m.px(1.0),
                fw - m.px(12.0),
                row_h - m.px(2.0),
                m.radius * 0.8,
                theme.surface_hi,
            );
        }
        let fg = if item.enabled {
            theme.text
        } else {
            theme.text_dim
        };
        let ty = y + (row_h - m.font) / 2.0;
        if let Some(checked) = item.checked {
            if checked {
                text.draw(pixmap, "✓", pad_x, ty, Role::UI, m.small, theme.accent);
            }
            text.draw(pixmap, &item.label, pad_x + m.px(18.0), ty, Role::UI, m.font, fg);
        } else {
            text.draw(pixmap, &item.label, pad_x, ty, Role::UI, m.font, fg);
        }
        rows.push((y, y + row_h, idx));
        y += row_h;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calendar_grid_aligns_month_and_marks_today() {
        // December 2026: Dec 1 is a Tuesday (offset 1 from Monday).
        let today = NaiveDate::from_ymd_opt(2026, 12, 16).unwrap();
        let grid = calendar_grid(2026, 12, today);
        assert_eq!(grid[0], (30, false, false), "Nov 30 on Monday");
        assert_eq!(grid[1], (1, true, false), "Dec 1 on Tuesday");
        assert_eq!(grid[16], (16, true, true), "Dec 16 marked as today");
        assert_eq!(grid[32], (1, false, false), "Jan 1 follows Dec 31");
    }

    #[test]
    fn calendar_month_navigation_wraps_years() {
        let mut cal = CalendarState {
            year: 2026,
            month: 1,
            buttons: Vec::new(),
        };
        cal.prev_month();
        assert_eq!((cal.year, cal.month), (2025, 12));
        cal.next_month();
        assert_eq!((cal.year, cal.month), (2026, 1));
    }
}

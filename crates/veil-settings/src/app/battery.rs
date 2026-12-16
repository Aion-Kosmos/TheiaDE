//! The Battery tab: battery charge/status, live power mode (`powerprofilesctl`),
//! and automatic switching on battery vs plugged in (`idle.battery.power_profile`
//! and `idle.ac.power_profile`, which the compositor already follows via UPower).

use veil_config::PowerProfile;

use super::*;

/// The three selectable live power modes, in UI order.
const LIVE_MODES: [(&str, &str); 3] = [
    ("power-saver", "Eco"),
    ("balanced", "Balanced"),
    ("performance", "Performance"),
];

/// The four auto-switch choices for `idle.{battery,ac}.power_profile`.
const POLICY_MODES: [PowerProfile; 4] = [
    PowerProfile::Unchanged,
    PowerProfile::PowerSaver,
    PowerProfile::Balanced,
    PowerProfile::Performance,
];

const ROW_COUNT: usize = 3;

pub(super) struct BatteryState {
    pub(super) battery: Option<system::BatteryStatus>,
    pub(super) active_profile: Option<String>,
    pub(super) sel: usize,
    pub(super) last_refresh: Option<Instant>,
    pub(super) refreshing: bool,
    jobs: system::Jobs,
}

impl BatteryState {
    pub(super) fn new(jobs: system::Jobs) -> Self {
        Self {
            battery: None,
            active_profile: None,
            sel: 0,
            last_refresh: None,
            refreshing: false,
            jobs,
        }
    }

    pub(super) fn needs_refresh(&self) -> bool {
        !self.refreshing
            && self
                .last_refresh
                .is_none_or(|t| t.elapsed() > Duration::from_secs(10))
    }

    pub(super) fn refresh(&mut self) {
        if self.refreshing {
            return;
        }
        self.refreshing = true;
        self.last_refresh = Some(Instant::now());
        if self.jobs.send(system::Job::PowerRefresh).is_err() {
            self.refreshing = false;
        }
    }

    pub(super) fn set_profile(&mut self, profile: &str) {
        self.active_profile = Some(profile.to_string());
        self.last_refresh = Some(Instant::now());
        let _ = self.jobs.send(system::Job::PowerProfileSet {
            profile: profile.to_string(),
        });
    }
}

fn policy_label(profile: PowerProfile) -> &'static str {
    match profile {
        PowerProfile::Unchanged => "Unchanged",
        PowerProfile::PowerSaver => "Eco",
        PowerProfile::Balanced => "Balanced",
        PowerProfile::Performance => "Performance",
    }
}

fn live_index(active: Option<&str>) -> Option<usize> {
    let active = active?;
    LIVE_MODES.iter().position(|(id, _)| *id == active)
}

fn step_policy(current: PowerProfile, dir: i32) -> PowerProfile {
    let idx = POLICY_MODES
        .iter()
        .position(|p| *p == current)
        .unwrap_or(0) as isize;
    let next = (idx + dir.signum() as isize).rem_euclid(POLICY_MODES.len() as isize) as usize;
    POLICY_MODES[next]
}

struct BatteryLayout {
    pad: f32,
    card: Rect,
    mode_row: Rect,
    mode_pills: [Rect; 3],
    section_y: f32,
    battery_row: Rect,
    ac_row: Rect,
}

impl BatteryLayout {
    fn of(content: Rect, m: Metrics) -> Self {
        let (cx, cy, cw, _ch) = content;
        let pad = m.px(16.0);
        let inner_w = (cw - pad * 2.0).max(1.0);
        let card = (cx + pad, cy + m.px(12.0), inner_w, m.px(74.0));

        let mode_row_y = card.1 + card.3 + m.px(16.0);
        let mode_row_h = m.px(54.0);
        let mode_row = (cx + pad, mode_row_y, inner_w, mode_row_h);

        let pill_gap = m.px(6.0);
        let pill_h = m.px(32.0);
        let pills_total_w = (inner_w * 0.52).min(m.px(320.0)).max(m.px(150.0));
        let pill_w = ((pills_total_w - pill_gap * 2.0) / 3.0).max(1.0);
        let pills_x = mode_row.0 + mode_row.2 - m.px(12.0) - (pill_w * 3.0 + pill_gap * 2.0);
        let pill_y = mode_row.1 + (mode_row.3 - pill_h) / 2.0;
        let mode_pills = [
            (pills_x, pill_y, pill_w, pill_h),
            (pills_x + pill_w + pill_gap, pill_y, pill_w, pill_h),
            (
                pills_x + (pill_w + pill_gap) * 2.0,
                pill_y,
                pill_w,
                pill_h,
            ),
        ];

        let section_y = mode_row.1 + mode_row.3 + m.px(22.0);
        let policy_row_h = m.px(48.0);
        let battery_row = (cx + pad, section_y + m.px(22.0), inner_w, policy_row_h);
        let ac_row = (
            cx + pad,
            battery_row.1 + battery_row.3 + m.px(8.0),
            inner_w,
            policy_row_h,
        );

        Self {
            pad,
            card,
            mode_row,
            mode_pills,
            section_y,
            battery_row,
            ac_row,
        }
    }
}

fn in_rect(r: Rect, x: f32, y: f32) -> bool {
    x >= r.0 && x <= r.0 + r.2 && y >= r.1 && y <= r.1 + r.3
}

impl SettingsApp {
    pub(super) fn draw_battery_tab(&mut self, pm: &mut Pixmap, w: u32, h: u32) {
        let content = self.content_rect(w, h);
        let m = self.metrics;
        let t = self.theme.clone();
        let lay = BatteryLayout::of(content, m);

        // ── Battery status card ──────────────────────────────────────────────
        let (bx, by, bw, bh) = lay.card;
        fill_rounded_rect(pm, bx, by, bw, bh, m.px(10.0), t.surface_hi);
        stroke_rounded_rect(
            pm,
            bx + 0.5,
            by + 0.5,
            bw - 1.0,
            bh - 1.0,
            m.px(10.0),
            t.border,
            1.0,
        );

        let (headline, subline, pct) = match &self.battery.battery {
            Some(b) => {
                let pct_text = b
                    .percent
                    .map(|p| format!("{p}%"))
                    .unwrap_or_else(|| "Battery".into());
                let source = match b.on_ac {
                    Some(true) => "Plugged in",
                    Some(false) => "On battery",
                    None => "",
                };
                let sub = if source.is_empty() {
                    b.status.clone()
                } else {
                    format!("{}  ·  {}", b.status, source)
                };
                (pct_text, sub, b.percent.unwrap_or(0))
            }
            None => (
                "Battery".into(),
                "Reading power supply status…".into(),
                0u8,
            ),
        };

        self.ts.draw(
            pm,
            &headline,
            bx + lay.pad,
            by + m.px(12.0),
            Role::UI,
            m.font + m.px(4.0),
            t.text,
        );
        self.ts.draw(
            pm,
            &subline,
            bx + lay.pad + m.px(74.0),
            by + m.px(16.0),
            Role::UI,
            m.font,
            t.text_dim,
        );

        // Charge bar.
        let bar_x = bx + lay.pad;
        let bar_y = by + bh - m.px(18.0);
        let bar_w = (bw - lay.pad * 2.0).max(1.0);
        let bar_h = m.px(6.0);
        fill_rounded_rect(pm, bar_x, bar_y, bar_w, bar_h, bar_h / 2.0, t.bg);
        if self.battery.battery.is_some() {
            let fill_w = (bar_w * (pct as f32 / 100.0)).max(if pct > 0 { bar_h } else { 0.0 });
            let fill_color = if pct <= 15 {
                t.err
            } else if pct <= 30 {
                t.warn
            } else {
                t.ok
            };
            if fill_w > 0.0 {
                fill_rounded_rect(pm, bar_x, bar_y, fill_w, bar_h, bar_h / 2.0, fill_color);
            }
        }

        // ── Row 0: Live power mode ───────────────────────────────────────────
        let (rx, ry, rw, rh) = lay.mode_row;
        let row0_sel = self.battery.sel == 0;
        fill_rounded_rect(
            pm,
            rx,
            ry,
            rw,
            rh,
            m.px(8.0),
            if row0_sel { t.surface_hi } else { t.bg },
        );
        if row0_sel {
            stroke_rounded_rect(
                pm,
                rx + 0.5,
                ry + 0.5,
                rw - 1.0,
                rh - 1.0,
                m.px(8.0),
                t.accent,
                1.5,
            );
        }
        self.ts.draw(
            pm,
            "Power mode",
            rx + m.px(14.0),
            ry + m.px(10.0),
            Role::UI,
            m.font,
            t.text,
        );
        let mode_sub = match &self.battery.active_profile {
            Some(p) => match LIVE_MODES.iter().find(|(id, _)| id == p) {
                Some((_, label)) => format!("Active: {label}"),
                None => format!("Active: {p}"),
            },
            None => "powerprofilesctl unavailable".into(),
        };
        self.ts.draw(
            pm,
            &mode_sub,
            rx + m.px(14.0),
            ry + m.px(30.0),
            Role::UI,
            m.small,
            t.text_dim,
        );

        let active_idx = live_index(self.battery.active_profile.as_deref());
        for (i, &(_, label)) in LIVE_MODES.iter().enumerate() {
            let (px, py, pw, ph) = lay.mode_pills[i];
            let active = active_idx == Some(i);
            let bg = if active { t.accent } else { t.surface_hi };
            fill_rounded_rect(pm, px, py, pw, ph, m.px(6.0), bg);
            if !active {
                stroke_rounded_rect(
                    pm,
                    px + 0.5,
                    py + 0.5,
                    pw - 1.0,
                    ph - 1.0,
                    m.px(6.0),
                    t.border,
                    1.0,
                );
            }
            let (lw, _) = self.ts.measure(label, Role::UI, m.small);
            self.ts.draw(
                pm,
                label,
                px + (pw - lw) / 2.0,
                py + (ph - m.small) / 2.0,
                Role::UI,
                m.small,
                if active { t.bg } else { t.text },
            );
        }

        // ── Automatic switching section ──────────────────────────────────────
        self.ts.draw(
            pm,
            "Automatic switching",
            content.0 + lay.pad + m.px(4.0),
            lay.section_y,
            Role::UI,
            m.small,
            t.text_dim,
        );

        let bat_policy = self.cfg.idle.power_profile(veil_config::PowerSource::Battery);
        self.draw_battery_policy_row(
            pm,
            lay.battery_row,
            self.battery.sel == 1,
            "On battery",
            policy_label(bat_policy),
        );

        let ac_policy = self.cfg.idle.power_profile(veil_config::PowerSource::Ac);
        self.draw_battery_policy_row(
            pm,
            lay.ac_row,
            self.battery.sel == 2,
            "Plugged in",
            policy_label(ac_policy),
        );
    }

    fn draw_battery_policy_row(
        &mut self,
        pm: &mut Pixmap,
        rect: Rect,
        selected: bool,
        label: &str,
        value: &str,
    ) {
        let (rx, ry, rw, rh) = rect;
        let m = self.metrics;
        let t = self.theme.clone();
        fill_rounded_rect(
            pm,
            rx,
            ry,
            rw,
            rh,
            m.px(8.0),
            if selected { t.surface_hi } else { t.bg },
        );
        if selected {
            stroke_rounded_rect(
                pm,
                rx + 0.5,
                ry + 0.5,
                rw - 1.0,
                rh - 1.0,
                m.px(8.0),
                t.accent,
                1.5,
            );
        }
        self.ts.draw(
            pm,
            label,
            rx + m.px(14.0),
            ry + (rh - m.font) / 2.0,
            Role::UI,
            m.font,
            t.text,
        );
        let display = format!("<  {value}  >");
        let (vw, _) = self.ts.measure(&display, Role::UI, m.font);
        self.ts.draw(
            pm,
            &display,
            rx + rw - m.px(14.0) - vw,
            ry + (rh - m.font) / 2.0,
            Role::UI,
            m.font,
            if selected { t.accent } else { t.text_dim },
        );
    }

    pub(super) fn battery_key(&mut self, key: &Key) -> Flow {
        match key.sym {
            Keysym::Escape => Flow::Close,
            Keysym::Page_Up if key.ctrl => self.switch_tab(-1),
            Keysym::Page_Down if key.ctrl => self.switch_tab(1),
            Keysym::ISO_Left_Tab | Keysym::Tab if key.shift => self.switch_tab(-1),
            Keysym::Tab => self.switch_tab(1),
            Keysym::Up | Keysym::k => {
                self.battery.sel = self.battery.sel.saturating_sub(1);
                Flow::Redraw
            }
            Keysym::Down | Keysym::j => {
                self.battery.sel = (self.battery.sel + 1).min(ROW_COUNT - 1);
                Flow::Redraw
            }
            Keysym::Left | Keysym::h => self.battery_adjust(-1),
            Keysym::Right | Keysym::l | Keysym::Return | Keysym::space => self.battery_adjust(1),
            _ if key.text.as_deref().is_some_and(|s| s.eq_ignore_ascii_case("r")) => {
                self.battery.last_refresh = None;
                self.battery.refresh();
                Flow::Redraw
            }
            _ => Flow::Idle,
        }
    }

    fn battery_adjust(&mut self, dir: i32) -> Flow {
        match self.battery.sel {
            0 => {
                let cur = live_index(self.battery.active_profile.as_deref()).unwrap_or(1) as isize;
                let next =
                    (cur + dir.signum() as isize).rem_euclid(LIVE_MODES.len() as isize) as usize;
                let (id, label) = LIVE_MODES[next];
                self.battery.set_profile(id);
                self.status = Status::Ok(format!("Power mode: {label}"));
                Flow::Redraw
            }
            1 => {
                self.cycle_power_policy("idle.battery.power_profile", veil_config::PowerSource::Battery, dir)
            }
            2 => self.cycle_power_policy("idle.ac.power_profile", veil_config::PowerSource::Ac, dir),
            _ => Flow::Idle,
        }
    }

    fn cycle_power_policy(
        &mut self,
        path: &str,
        source: veil_config::PowerSource,
        dir: i32,
    ) -> Flow {
        let current = self.cfg.idle.power_profile(source);
        let next = step_policy(current, dir);
        let value = EditValue::Str(next.as_str().to_string());
        let args = model::request(path, Some(&value));
        let label = match source {
            veil_config::PowerSource::Battery => "On battery",
            veil_config::PowerSource::Ac => "Plugged in",
        };
        self.save(&args, &format!("{label}: {}", policy_label(next)));
        Flow::Redraw
    }

    pub(super) fn battery_pointer(&mut self, ev: Pointer, w: u32, h: u32) -> Flow {
        let Pointer::Click { x, y, .. } = ev else {
            return Flow::Idle;
        };
        let lay = BatteryLayout::of(self.content_rect(w, h), self.metrics);
        for (i, pill) in lay.mode_pills.iter().enumerate() {
            if in_rect(*pill, x, y) {
                self.battery.sel = 0;
                let (id, label) = LIVE_MODES[i];
                self.battery.set_profile(id);
                self.status = Status::Ok(format!("Power mode: {label}"));
                return Flow::Redraw;
            }
        }
        if in_rect(lay.mode_row, x, y) {
            self.battery.sel = 0;
            return Flow::Redraw;
        }
        if in_rect(lay.battery_row, x, y) {
            self.battery.sel = 1;
            return self.battery_adjust(1);
        }
        if in_rect(lay.ac_row, x, y) {
            self.battery.sel = 2;
            return self.battery_adjust(1);
        }
        Flow::Idle
    }
}

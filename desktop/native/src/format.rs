//! Words and shapes the panel shows: times, ages, gauge ticks, and branch names that fit.

use crate::GaugeData;
use ab_glyph::{Font, FontRef, PxScale, ScaleFont};
use chrono::{Local, TimeZone};
use watcher_core::*;

fn local(seconds: f64) -> Option<chrono::DateTime<Local>> {
    Local.timestamp_opt(seconds as i64, 0).single()
}

fn is_today(t: &chrono::DateTime<Local>) -> bool {
    t.date_naive() == Local::now().date_naive()
}

fn time_of_day(t: &chrono::DateTime<Local>) -> String {
    t.format("%-I:%M %p").to_string()
}

/// "5:00 PM" today, "Tue" on another day.
pub fn reset_day(seconds: f64) -> String {
    match local(seconds) {
        Some(t) if is_today(&t) => time_of_day(&t),
        Some(t) => t.format("%a").to_string(),
        None => String::new(),
    }
}

/// "5:00 PM" today, "Tue 7:59 AM" on another day.
pub fn short_time(seconds: f64) -> String {
    match local(seconds) {
        Some(t) if is_today(&t) => time_of_day(&t),
        Some(t) => format!("{} {}", t.format("%a"), time_of_day(&t)),
        None => String::new(),
    }
}

/// "now", "4m", "3h", "2d".
pub fn short_duration(interval: f64) -> String {
    let minutes = (interval.max(0.0) / 60.0).floor() as i64;
    match minutes {
        m if m < 1 => "now".into(),
        m if m < 60 => format!("{m}m"),
        m if m < 24 * 60 => format!("{}h", m / 60),
        m => format!("{}d", m / (24 * 60)),
    }
}

pub fn detail(row: &Row) -> Option<String> {
    if let SessionState::NeedsYou { reason: Reason::Limit { resets: Some(r) } } = &row.state {
        return Some(format!("Usage limit until {}", short_time(*r)));
    }
    row.detail()
}

/// The dial's line: "5-hour until 2:10 PM", or "not started" when it's fresh.
fn window_line(w: Option<&WindowView>) -> String {
    match w {
        Some(w) if !w.has_reset && w.resets_at.is_some() => {
            format!("{} until {}", name_or(w, "5-hour"), short_time(w.resets_at.unwrap()))
        }
        Some(w) => format!("{} · not started", name_or(w, "5-hour")),
        None => "5-hour · not started".into(),
    }
}

fn name_or(w: &WindowView, fallback: &str) -> String {
    if w.name.is_empty() { fallback.into() } else { w.name.clone() }
}

/// The number under it: "Weekly 76% left · Sat".
fn week_line(w: Option<&WindowView>) -> String {
    let Some(w) = w else { return String::new() };
    let name = name_or(w, "Weekly");
    if w.has_reset {
        return format!("{name} 100% left");
    }
    let mut s = if w.left == 0 { format!("{name} limit hit") } else { format!("{name} {}% left", w.left) };
    if let Some(r) = w.resets_at {
        s.push_str(" · ");
        s.push_str(&reset_day(r));
    }
    s
}

/// The two lines beside a dial.
pub fn usage_lines(g: &GaugeView) -> (String, String) {
    let week = week_line(g.secondary.as_ref());
    if let Some(t) = g.limited_until {
        return (format!("Limited until {}", short_time(t)), week);
    }
    if g.left.is_none() {
        return ("No limit hit".into(), week);
    }
    (window_line(g.main.as_ref()), week)
}

/// 36 ticks around a circle in a 64-unit box, split into the lit ones and the rest.
pub fn gauge(title: &str, g: &GaugeView, fixed: bool) -> GaugeData {
    let (detail, week) = usage_lines(g);
    GaugeData {
        title: title.into(),
        detail: detail.into(),
        week: week.into(),
        left: g.left.map(|l| l.to_string()).unwrap_or_default().into(),
        full: g.full,
        fixed,
        fill: g.fill.clamp(0.0, 1.0) as f32,
    }
}

/// Measures text in Geist, so a branch name can lose its middle instead of its end.
pub struct Measure {
    font: Option<FontRef<'static>>,
}

static GEIST: &[u8] = include_bytes!("../fonts/Geist.ttf");

impl Measure {
    pub fn new() -> Self {
        Measure { font: FontRef::try_from_slice(GEIST).ok() }
    }

    fn width(&self, text: &str, size: f32) -> f32 {
        let Some(font) = &self.font else { return text.chars().count() as f32 * size * 0.55 };
        let scale = PxScale::from(size * font.height_unscaled() / font.units_per_em().unwrap_or(1000.0));
        let f = font.as_scaled(scale);
        let mut w = 0.0;
        let mut last = None;
        for c in text.chars() {
            let id = f.glyph_id(c);
            if let Some(prev) = last {
                w += f.kern(prev, id);
            }
            w += f.h_advance(id);
            last = Some(id);
        }
        w
    }

    /// Branches often share a prefix, so keep both ends.
    pub fn fit_branch(&self, branch: &str, source: &str, has_done: bool) -> String {
        // The row's text column: 328 wide, less padding, the side column and the gap to it.
        let side = if has_done { 52.0 } else { 26.0 };
        let column = 328.0 - 22.0 - 16.0 - side;
        let source_w = self.width(source, 11.0).min(column * 0.55);
        let room = column - source_w - 8.0 - 14.0 - 2.0;
        if self.width(branch, 11.0) <= room {
            return branch.into();
        }
        let chars: Vec<char> = branch.chars().collect();
        let mut keep = chars.len().saturating_sub(1);
        while keep > 1 {
            let head = keep.div_ceil(2);
            let tail = keep / 2;
            let s: String = chars[..head].iter().chain(['…'].iter()).chain(chars[chars.len() - tail..].iter()).collect();
            if self.width(&s, 11.0) <= room {
                return s;
            }
            keep -= 1;
        }
        branch.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        assert_eq!(short_duration(10.0), "now");
        assert_eq!(short_duration(240.0), "4m");
        assert_eq!(short_duration(3.0 * 3600.0), "3h");
        assert_eq!(short_duration(2.0 * 86400.0), "2d");
    }

    #[test]
    fn long_branches_keep_both_ends() {
        let m = Measure::new();
        let fit = m.fit_branch("feature/very-long-branch-name-that-goes-on-and-on-forever-and-ever", "Claude · watcher", true);
        assert!(fit.starts_with("feature/"));
        assert!(fit.ends_with("ever"));
        assert!(fit.contains('…'));
        assert_eq!(m.fit_branch("main-fix", "Codex", false), "main-fix");
    }

    #[test]
    fn gauge_ticks_split() {
        let g = GaugeView { left: Some(50), fill: 0.5, full: false, main: None, secondary: None, limited_until: None };
        let d = gauge("Codex", &g, false);
        assert_eq!(d.fill, 0.5);
        assert_eq!(d.left, "50");
        let over = GaugeView { fill: 1.7, ..g };
        assert_eq!(gauge("Codex", &over, false).fill, 1.0);
    }

    #[test]
    fn dial_is_five_hour_and_weekly_is_a_number() {
        let soon = chrono::Local::now().timestamp() as f64 + 3600.0;
        let u = ClaudeUsage {
            limited_until: None,
            five_hour: Some(UsageWindow::new(62.0, Some(300), Some(soon))),
            weekly: Some(UsageWindow::new(24.0, Some(10080), Some(soon + 4.0 * 86400.0))),
        };
        let v = Usage { claude: Some(u.clone()), codex: None }.view().claude.unwrap();
        assert_eq!(v.left, Some(38));
        let (dial, week) = usage_lines(&v);
        assert!(dial.starts_with("5-hour until "), "{dial}");
        assert!(week.starts_with("Weekly 76% left · "), "{week}");

        // No 5-hour window yet: the dial is full, the week still shows.
        let idle = ClaudeUsage { five_hour: None, ..u };
        let v = Usage { claude: Some(idle), codex: None }.view().claude.unwrap();
        assert_eq!(v.left, Some(100));
        assert_eq!(usage_lines(&v).0, "5-hour · not started");
    }
}

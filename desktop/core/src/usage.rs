//! How much of a usage limit is used, as Watcher last saw it. A port of `Usage.swift`.
//! The panel turns these into words, because reset times depend on the user's locale.

use crate::model::Time;
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Usage {
    /// None until Codex has logged its usage.
    pub codex: Option<CodexUsage>,
    /// None until Watcher has seen Claude.
    pub claude: Option<ClaudeUsage>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UsageWindow {
    pub used_percent: f64,
    pub minutes: Option<i64>,
    pub resets_at: Option<Time>,
    /// The reset time has passed since the usage was logged.
    pub has_reset: bool,
}

impl UsageWindow {
    pub fn new(used_percent: f64, minutes: Option<i64>, resets_at: Option<Time>) -> Self {
        Self { used_percent, minutes, resets_at, has_reset: false }
    }

    pub fn percent(&self) -> i64 {
        self.used_percent.round() as i64
    }
    /// What is left of the limit, as Watcher shows it.
    pub fn percent_left(&self) -> i64 {
        (100 - self.percent()).max(0)
    }
    fn share_left(&self) -> f64 {
        (100.0 - self.used_percent).max(0.0) / 100.0
    }

    pub fn name(&self) -> String {
        match self.minutes {
            Some(300) => "5-hour".into(),
            Some(10080) => "Weekly".into(),
            Some(m) if m > 0 && m % 1440 == 0 => format!("{}-day", m / 1440),
            Some(m) if m > 0 && m % 60 == 0 => format!("{}-hour", m / 60),
            Some(m) if m > 0 => format!("{m}-minute"),
            _ => String::new(),
        }
    }

    pub fn current(&self, now: Time) -> UsageWindow {
        match self.resets_at {
            Some(r) if r <= now => UsageWindow { used_percent: 0.0, minutes: self.minutes, resets_at: None, has_reset: true },
            _ => self.clone(),
        }
    }

    pub fn view(&self) -> WindowView {
        WindowView { name: self.name(), left: self.percent_left(), resets_at: self.resets_at, has_reset: self.has_reset }
    }
}

/// Codex logs its usage with each reply.
#[derive(Debug, Clone, PartialEq)]
pub struct CodexUsage {
    pub primary: UsageWindow,
    pub secondary: Option<UsageWindow>,
    pub limit_reached: bool,
    pub recorded_at: Time,
}

impl CodexUsage {
    pub fn is_full(&self) -> bool {
        self.limit_reached || self.primary.used_percent >= 100.0 || self.secondary.as_ref().is_some_and(|s| s.used_percent >= 100.0)
    }
    /// The shorter window for the dial and the longer one for the number under it.
    /// Codex usually logs 5-hour first, but not on every plan.
    pub fn windows(&self) -> (&UsageWindow, Option<&UsageWindow>) {
        match &self.secondary {
            Some(s) if s.minutes.unwrap_or(i64::MAX) < self.primary.minutes.unwrap_or(i64::MAX) => (s, Some(&self.primary)),
            s => (&self.primary, s.as_ref()),
        }
    }
    pub fn left(&self) -> i64 {
        if self.is_full() { 0 } else { self.windows().0.percent_left() }
    }
    pub fn fill(&self) -> f64 {
        if self.is_full() { 0.0 } else { self.windows().0.share_left() }
    }

    /// Applies resets that have passed since the usage was logged.
    pub fn current(&self, now: Time) -> CodexUsage {
        let primary = self.primary.current(now);
        let reached = self.limit_reached && !primary.has_reset;
        CodexUsage { primary, secondary: self.secondary.as_ref().map(|s| s.current(now)), limit_reached: reached, recorded_at: self.recorded_at }
    }
}

/// Claude's usage: the figures the Watcher mod for Claude saves, plus the stops caused by a limit.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ClaudeUsage {
    pub limited_until: Option<Time>,
    pub five_hour: Option<UsageWindow>,
    pub weekly: Option<UsageWindow>,
}

impl ClaudeUsage {
    /// The window closest to its limit; weekly on a tie.
    pub fn main(&self) -> Option<&UsageWindow> {
        match (&self.weekly, &self.five_hour) {
            (Some(w), Some(f)) => Some(if f.used_percent > w.used_percent { f } else { w }),
            (Some(w), None) => Some(w),
            (None, Some(f)) => Some(f),
            (None, None) => None,
        }
    }
    pub fn is_full(&self) -> bool {
        self.limited_until.is_some() || self.main().map_or(0.0, |m| m.used_percent) >= 100.0
    }
    /// What the dial shows: the 5-hour window. With only a weekly figure, no 5-hour window
    /// has started, so all of it is left. None without any figures.
    pub fn left(&self) -> Option<i64> {
        if self.five_hour.is_none() && self.weekly.is_none() {
            return None;
        }
        Some(if self.is_full() { 0 } else { self.five_hour.as_ref().map_or(100, |f| f.percent_left()) })
    }
    pub fn fill(&self) -> f64 {
        if self.is_full() || (self.five_hour.is_none() && self.weekly.is_none()) {
            return 0.0;
        }
        self.five_hour.as_ref().map_or(1.0, |f| f.share_left())
    }

    pub fn current(&self, now: Time) -> ClaudeUsage {
        ClaudeUsage {
            limited_until: self.limited_until,
            five_hour: self.five_hour.as_ref().map(|w| w.current(now)),
            weekly: self.weekly.as_ref().map(|w| w.current(now)),
        }
    }
}

/// What the panel needs to draw a dial and its words.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowView {
    pub name: String,
    pub left: i64,
    pub resets_at: Option<Time>,
    pub has_reset: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GaugeView {
    pub left: Option<i64>,
    pub fill: f64,
    pub full: bool,
    /// The short window the dial shows, usually 5-hour.
    pub main: Option<WindowView>,
    /// The long window, usually weekly, shown as a number under it.
    pub secondary: Option<WindowView>,
    pub limited_until: Option<Time>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct UsageView {
    pub codex: Option<GaugeView>,
    pub claude: Option<GaugeView>,
}

impl Usage {
    pub fn view(&self) -> UsageView {
        UsageView {
            codex: self.codex.as_ref().map(|c| GaugeView {
                left: Some(c.left()),
                fill: c.fill(),
                full: c.is_full(),
                main: Some(c.windows().0.view()),
                secondary: c.windows().1.map(|s| s.view()),
                limited_until: None,
            }),
            claude: self.claude.as_ref().map(|c| GaugeView {
                left: c.left(),
                fill: c.fill(),
                full: c.is_full(),
                main: c.five_hour.as_ref().map(|m| m.view()),
                secondary: c.weekly.as_ref().map(|w| w.view()),
                limited_until: c.limited_until,
            }),
        }
    }
}

//! What the interface shows. A port of `SessionList.swift`. Time is passed in, so tests control it.
//! The staggered reveal of new running rows is drawn by the panel.

use crate::model::{ListModel, Row, SessionKey, SessionSnapshot, SessionState, SessionWarning, Time};
use crate::usage::Usage;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

pub const UNDO_WINDOW: f64 = 5.0;

/// Saved when a session is marked done. Holds no titles or text.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct DoneMark {
    key: SessionKey,
    since: Time,
    at: Time,
}

impl DoneMark {
    /// Apps can save a finished session's times a little late, so a finished row only counts as new
    /// when it finished after Done was pressed.
    fn is_outdated_by(&self, row: &Row) -> bool {
        row.since > if row.can_be_done() { self.since.max(self.at) } else { self.since }
    }
}

pub struct SessionList {
    model: ListModel,
    warnings: Vec<SessionWarning>,
    usage: Usage,
    save_failed: bool,
    undoable: Option<(Row, Time)>,
    rows: Vec<Row>,
    last_poll: Option<Time>,
    done: HashMap<SessionKey, DoneMark>,
    done_file: Option<PathBuf>,
}

impl SessionList {
    pub fn new(rows: Vec<Row>, done_file: Option<PathBuf>) -> Self {
        let mut done = HashMap::new();
        if let Some(saved) = done_file
            .as_ref()
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|d| serde_json::from_slice::<Vec<DoneMark>>(&d).ok())
        {
            for mark in saved {
                done.insert(mark.key.clone(), mark);
            }
        }
        let mut list = SessionList {
            model: ListModel::default(),
            warnings: vec![],
            usage: Usage::default(),
            save_failed: false,
            undoable: None,
            rows: vec![],
            last_poll: None,
            done,
            done_file,
        };
        list.set_rows(rows);
        list
    }

    pub fn model(&self) -> &ListModel {
        &self.model
    }
    pub fn usage(&self) -> &Usage {
        &self.usage
    }

    /// The latest row for a session, shown or not.
    pub fn row(&self, key: &SessionKey) -> Option<&Row> {
        self.rows.iter().find(|r| &r.id == key)
    }

    pub fn notices(&self) -> Vec<SessionWarning> {
        let mut n = self.warnings.clone();
        if self.save_failed && !n.contains(&SessionWarning::Saved) {
            n.push(SessionWarning::Saved);
        }
        n
    }

    pub fn has_warning(&self) -> bool {
        self.notices().iter().any(|w| *w != SessionWarning::CodexFallback)
    }

    pub fn spoken_summary(&self) -> String {
        let notices = self.notices();
        if notices.is_empty() {
            return self.model.spoken_summary();
        }
        let status: Vec<&str> = notices.iter().map(|w| w.message()).collect();
        let status = status.join(" ");
        let m = &self.model;
        if m.needs_you.is_empty() && m.ready.is_empty() && m.running_count() == 0 {
            status
        } else {
            format!("{status} {}", m.spoken_summary())
        }
    }

    /// The row most recently marked done, while Undo is still offered.
    pub fn undoable(&self, now: Time) -> Option<&Row> {
        self.undoable.as_ref().filter(|(_, until)| now < *until).map(|(r, _)| r)
    }

    /// Returns true when the chime should play: one signal per poll, even if several agents finish together.
    pub fn update(&mut self, snapshot: SessionSnapshot, now: Time) -> bool {
        let previous_poll = self.last_poll.replace(now);
        let previous = self.rows.clone();
        self.warnings = snapshot.warnings;
        self.usage = snapshot.usage;
        self.set_rows(snapshot.rows);
        let Some(previous_poll) = previous_poll else { return false };

        // A whole turn can fit between polls. Count recent completion timestamps too,
        // without playing a backlog after wake or replaying a late summary.
        let cutoff = previous_poll.max(now - 30.0);
        let mut prior: HashMap<&SessionKey, &Row> = HashMap::new();
        for r in &previous {
            prior.entry(&r.id).or_insert(r);
        }
        self.rows.iter().any(|row| {
            if self.done.contains_key(&row.id) {
                return false;
            }
            let success = row.state == SessionState::ready()
                || row.state == SessionState::needs(crate::model::Reason::Reply);
            if !success {
                return false;
            }
            let old = prior.get(&row.id);
            if old.map(|o| o.state == SessionState::Running) == Some(true) {
                return true;
            }
            row.since > cutoff && row.since <= now && row.since > old.map_or(f64::NEG_INFINITY, |o| o.since)
        })
    }

    pub fn set_rows(&mut self, rows: Vec<Row>) {
        self.rows = rows;
        // A session that did something new after Done comes back for good.
        let outdated: Vec<SessionKey> = self
            .rows
            .iter()
            .filter(|r| self.done.get(&r.id).map(|m| m.is_outdated_by(r)) == Some(true))
            .map(|r| r.id.clone())
            .collect();
        if !outdated.is_empty() {
            for k in outdated {
                self.done.remove(&k);
            }
            self.save();
        }
        self.refresh();
    }

    /// `since` is the time the panel showed, so a stale button can't dismiss a newer turn.
    pub fn mark_done(&mut self, key: &SessionKey, since: Time, now: Time) -> bool {
        let Some(row) = self.rows.iter().find(|r| &r.id == key && r.since == since).cloned() else { return false };
        if !row.can_be_done() || self.done.contains_key(key) {
            return false;
        }
        self.done.insert(key.clone(), DoneMark { key: key.clone(), since: row.since, at: now });
        self.save();
        self.refresh();
        self.undoable = Some((row, now + UNDO_WINDOW));
        true
    }

    pub fn undo_done(&mut self, now: Time) {
        let Some(row) = self.undoable(now).cloned() else { return };
        self.done.remove(&row.id);
        self.save();
        self.undoable = None;
        self.refresh();
    }

    pub fn show_done_again(&mut self) {
        self.done.clear();
        self.save();
        self.undoable = None;
        self.refresh();
    }

    fn refresh(&mut self) {
        let visible: Vec<Row> = self.rows.iter().filter(|r| !self.done.contains_key(&r.id)).cloned().collect();
        self.model = ListModel::new(&visible);
    }

    fn save(&mut self) {
        let Some(file) = &self.done_file else { return };
        let marks: Vec<&DoneMark> = self.done.values().collect();
        let result = (|| -> std::io::Result<()> {
            if let Some(dir) = file.parent() {
                std::fs::create_dir_all(dir)?;
            }
            crate::util::write_atomic(file, &serde_json::to_vec(&marks)?)
        })();
        self.save_failed = result.is_err();
        if let Err(e) = result {
            eprintln!("Watcher couldn't save Done marks: {e}");
        }
    }
}

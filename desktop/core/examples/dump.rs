//! Prints what Watcher would show right now, from this computer's real files.
//! `cargo run -p watcher-core --example dump`
use watcher_core::*;

fn main() {
    let now = now();
    let mut sessions = RecentSessions::new(Paths::system(), None, None);
    let snapshot = sessions.snapshot(now);
    let model = ListModel::new(&snapshot.rows);
    for (name, rows) in [("Needs you", &model.needs_you), ("Ready for review", &model.ready), ("Running", &model.running)] {
        println!("== {name} ({})", rows.len());
        for r in rows.iter() {
            println!("  [{}] {} · {} · {:?} · {}s ago · branch={:?} link={:?}\n     detail={:?} summary={:?}",
                r.id.token(), r.title, r.source(), r.state, (now - r.since) as i64, r.branch, r.link, r.detail(), r.summary);
        }
    }
    println!("== Loaded models ({})", snapshot.local_models.len());
    for m in &snapshot.local_models {
        println!("  {} · {} · {:?}", m.name, m.runner, m.detail);
    }
    println!("models seen: {:?}", snapshot.models);
    println!("warnings: {:?}", snapshot.warnings.iter().map(|w| w.message()).collect::<Vec<_>>());
    println!("usage: {}", serde_json::to_string(&snapshot.usage.view()).unwrap());
    println!("summary: {}", model.spoken_summary());
}

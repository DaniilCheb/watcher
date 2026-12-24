//! Prints the usage Watcher reads from the accounts. Never prints a token.
use watcher_core::account;
fn main() {
    let home = dirs::home_dir().unwrap();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64();
    let show = |name: &str, used: Option<(f64, Option<f64>)>| println!("{name}: {used:?}");
    match account::claude(&home, now) {
        account::Fetch::Got(u) => { show("Claude 5-hour", u.five_hour.map(|w| (w.used_percent, w.resets_at))); show("Claude weekly", u.weekly.map(|w| (w.used_percent, w.resets_at))); }
        account::Fetch::Expired => println!("Claude: sign-in expired"),
        account::Fetch::SignedOut => println!("Claude: signed out"),
        account::Fetch::Busy => println!("Claude: busy"),
        account::Fetch::Failed(e) => println!("Claude: failed {e}"),
    }
    match account::codex(&home, now) {
        account::Fetch::Got(u) => show("Codex", Some((u.primary.used_percent, u.primary.resets_at))),
        account::Fetch::Expired => println!("Codex: sign-in expired"),
        account::Fetch::SignedOut => println!("Codex: signed out"),
        account::Fetch::Busy => println!("Codex: busy"),
        account::Fetch::Failed(e) => println!("Codex: failed {e}"),
    }
}

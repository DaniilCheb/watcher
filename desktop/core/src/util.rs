//! Small helpers shared by the readers.

use crate::model::Time;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Write beside the file, then swap, so a reader never sees half a file.
pub fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)
}

pub fn modified(path: &Path) -> Option<Time> {
    let m = std::fs::metadata(path).ok()?.modified().ok()?;
    m.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs_f64())
}

pub fn read_json(path: &Path) -> Option<serde_json::Map<String, serde_json::Value>> {
    let data = std::fs::read(path).ok()?;
    match serde_json::from_slice(&data).ok()? {
        serde_json::Value::Object(map) => Some(map),
        _ => None,
    }
}

/// The last path component of a folder, for macOS, Linux and Windows paths alike.
pub fn last_component(path: &str) -> String {
    let trimmed = path.trim_end_matches(['/', '\\']);
    trimmed.rsplit(['/', '\\']).next().filter(|s| !s.is_empty()).unwrap_or(trimmed).to_string()
}

/// A `file://` address as a local path. Windows drive paths lose their leading slash.
pub fn file_uri_path(uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("file://")?;
    let rest = match rest.find('/') {
        Some(0) => rest,
        Some(i) => &rest[i..], // file://host/path
        None => return None,
    };
    let decoded = percent_decode(rest);
    let bytes = decoded.as_bytes();
    if bytes.len() >= 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b':' {
        return Some(decoded[1..].to_string());
    }
    Some(decoded)
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Some(v) = std::str::from_utf8(&bytes[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Matches Foundation's `UUID(uuidString:)`: 8-4-4-4-12 hex digits.
pub fn is_uuid(text: &str) -> bool {
    let parts: Vec<&str> = text.split('-').collect();
    parts.len() == 5
        && parts.iter().zip([8, 4, 4, 4, 12]).all(|(p, n)| p.len() == n && p.chars().all(|c| c.is_ascii_hexdigit()))
}

/// Flattens Markdown to one plain line, cutting between characters.
pub fn one_line(text: &str, limit: usize) -> String {
    static MARK: OnceLock<regex_lite::Regex> = OnceLock::new();
    let mark = MARK.get_or_init(|| regex_lite::Regex::new(r"^\s*(#{1,6}|[-*>])\s+").unwrap());
    let joined: Vec<String> = text
        .split(['\n', '\r', '\u{2028}', '\u{2029}', '\u{0B}', '\u{0C}', '\u{85}'])
        .filter(|l| !l.is_empty())
        .map(|l| mark.replace(l, "").into_owned())
        .collect();
    let joined = joined.join(" ").replace("**", "").replace('`', "");
    let clean: Vec<&str> = joined.split_whitespace().collect();
    let clean = clean.join(" ");
    let count = clean.chars().count();
    if count > limit {
        let cut: String = clean.chars().take(limit.saturating_sub(1)).collect();
        format!("{cut}…")
    } else {
        clean
    }
}

/// ISO 8601 with or without fractional seconds.
pub fn iso_date(text: &str) -> Option<Time> {
    chrono::DateTime::parse_from_rfc3339(text).ok().map(|d| d.timestamp_micros() as f64 / 1_000_000.0)
}

/// Is a process alive? A process we may not signal still counts.
#[cfg(unix)]
pub fn process_alive(pid: i64) -> bool {
    if pid <= 0 || pid > i32::MAX as i64 {
        return false;
    }
    let r = unsafe { libc::kill(pid as libc::pid_t, 0) };
    r == 0 || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(windows)]
pub fn process_alive(pid: i64) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ACCESS_DENIED, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    if pid <= 0 || pid > u32::MAX as i64 {
        return false;
    }
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid as u32);
        if handle.is_null() {
            return GetLastError() == ERROR_ACCESS_DENIED;
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(handle, &mut code) != 0;
        CloseHandle(handle);
        ok && code == STILL_ACTIVE as u32
    }
}

/// Walk JSONL records backwards until `body` returns false. A record can span any number of blocks.
pub fn read_lines_backwards(
    file: &mut File,
    size: u64,
    limit: u64,
    mut body: impl FnMut(&[u8]) -> io::Result<bool>,
) -> io::Result<()> {
    let mut offset = size;
    let mut fragments: Vec<Vec<u8>> = Vec::new();
    let mut block = Vec::new();
    while offset > 0 && size - offset < limit {
        let count = offset.min(64 * 1024);
        offset -= count;
        file.seek(SeekFrom::Start(offset))?;
        block.resize(count as usize, 0);
        file.read_exact(&mut block)?;
        let mut end = block.len();
        while end > 0 {
            let newline = block[..end].iter().rposition(|&b| b == b'\n');
            let start = newline.map_or(0, |n| n + 1);
            if newline.is_none() && offset > 0 {
                fragments.push(block[start..end].to_vec());
                break;
            }
            let mut line = block[start..end].to_vec();
            for f in fragments.iter().rev() {
                line.extend_from_slice(f);
            }
            fragments.clear();
            if !body(&line)? {
                return Ok(());
            }
            end = newline.unwrap_or(0);
            if newline.is_none() {
                break;
            }
        }
    }
    Ok(())
}

pub fn find(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

pub fn join(base: &Path, relative: &str) -> PathBuf {
    let mut p = base.to_path_buf();
    for part in relative.split('/') {
        p.push(part);
    }
    p
}

/// Finds a program on PATH, then where installers put agent tools: an app started from the
/// desktop menu often has a shorter PATH than a terminal.
pub fn find_program(name: &str, home: &std::path::Path) -> Option<std::path::PathBuf> {
    use std::path::PathBuf;
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    dirs.push(home.join(".local").join("bin"));
    dirs.push(home.join(".claude").join("local"));
    dirs.push(home.join(".npm-global").join("bin"));
    dirs.push(home.join(".bun").join("bin"));
    dirs.push(PathBuf::from("/usr/local/bin"));
    dirs.push(PathBuf::from("/usr/bin"));
    dirs.push(PathBuf::from("/opt/homebrew/bin"));
    if let Ok(versions) = std::fs::read_dir(home.join(".nvm").join("versions").join("node")) {
        dirs.extend(versions.flatten().map(|v| v.path().join("bin")));
    }
    if cfg!(windows) {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            dirs.push(PathBuf::from(appdata).join("npm"));
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            dirs.push(PathBuf::from(local).join("Programs").join(name));
        }
    }
    let names: Vec<String> = if cfg!(windows) { vec![format!("{name}.exe"), format!("{name}.cmd")] } else { vec![name.to_string()] };
    dirs.iter().flat_map(|d| names.iter().map(move |n| d.join(n))).find(|p| p.is_file())
}

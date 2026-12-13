//! Filename and path sanitization helpers to prevent traversal and unsafe paths.

use std::path::{Path, PathBuf};

/// Maximum sanitized filename length in bytes.
pub const MAX_FILENAME_BYTES: usize = 200;

/// Maximum Android package name length in bytes.
pub const MAX_PACKAGE_NAME_BYTES: usize = 255;

/// Maximum PNG icon payload accepted per Android app (256 KiB).
pub const MAX_APP_ICON_BYTES: usize = 256 * 1024;

const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

/// Validates an Android application package name (`com.example.app`) strictly so it can be
/// safely passed to `scrcpy`, `.desktop` entries, and icon filenames without traversal or injection.
pub fn validate_package_name(raw: &str) -> Result<&str, &'static str> {
    if raw.is_empty() || raw.len() > MAX_PACKAGE_NAME_BYTES {
        return Err("package name must be 1..=255 bytes");
    }
    let segments: Vec<&str> = raw.split('.').collect();
    if segments.len() < 2 {
        return Err("package name must have at least two dot-separated segments");
    }
    for seg in segments {
        let mut chars = seg.chars();
        let Some(first) = chars.next() else {
            return Err("package name contains an empty segment");
        };
        if !(first.is_ascii_alphabetic() || first == '_') {
            return Err("package segment must start with ASCII letter or '_'");
        }
        if !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err("package segment contains unsupported characters");
        }
    }
    Ok(raw)
}

/// Sanitizes untrusted display strings written into `.desktop` keys or window titles.
pub fn sanitize_desktop_text(raw: &str, fallback: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !c.is_control() && *c != '\0' && *c != '%')
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::new();
    for ch in collapsed.chars() {
        if out.len() + ch.len_utf8() > 120 {
            break;
        }
        out.push(ch);
    }
    if out.is_empty() {
        fallback.to_string()
    } else {
        out
    }
}

/// Verifies an icon payload is a non-empty PNG image within [`MAX_APP_ICON_BYTES`].
pub fn is_valid_png_icon(bytes: &[u8]) -> bool {
    !bytes.is_empty() && bytes.len() <= MAX_APP_ICON_BYTES && bytes.starts_with(PNG_MAGIC)
}

/// Validates and strips formatting punctuation from a dial/SMS phone number (`+`, digits, `*`, `#`).
pub fn sanitize_dial_number(raw: &str) -> Result<String, &'static str> {
    let mut out = String::new();
    for ch in raw.trim().chars() {
        if matches!(ch, ' ' | '-' | '.' | '(' | ')') {
            continue;
        }
        if ch == '+' && out.is_empty() {
            out.push(ch);
        } else if ch.is_ascii_digit() || matches!(ch, '*' | '#') {
            out.push(ch);
        } else {
            return Err("phone number contains invalid characters");
        }
    }
    let has_digit = out.chars().any(|c| c.is_ascii_digit());
    if !has_digit || out.len() > 32 {
        return Err("phone number must have 1..=32 dial characters");
    }
    Ok(out)
}

/// Validates DTMF tone characters (`0-9`, `*`, `#`, `A-D`).
pub fn sanitize_dtmf_tones(raw: &str) -> Result<String, &'static str> {
    let mut out = String::new();
    for ch in raw.trim().chars() {
        let up = ch.to_ascii_uppercase();
        if up.is_ascii_digit() || matches!(up, '*' | '#' | 'A' | 'B' | 'C' | 'D') {
            out.push(up);
        } else {
            return Err("DTMF tones may only contain 0-9, *, #, A-D");
        }
    }
    if out.is_empty() || out.len() > 32 {
        return Err("DTMF tone string must be 1..=32 characters");
    }
    Ok(out)
}

/// Returns true when two phone numbers refer to the same subscriber (matching exact digits or
/// trailing subscriber suffix of at least 7..=10 digits so country/trunk prefixes match cleanly).
pub fn phone_numbers_match(a: &str, b: &str) -> bool {
    let da: String = a.chars().filter(|c| c.is_ascii_digit()).collect();
    let db: String = b.chars().filter(|c| c.is_ascii_digit()).collect();
    if da.is_empty() || db.is_empty() {
        return false;
    }
    if da == db {
        return true;
    }
    let suffix_len = da.len().min(db.len()).min(10);
    if suffix_len < 7 {
        return false;
    }
    da[da.len() - suffix_len..] == db[db.len() - suffix_len..]
}

/// Sanitizes an untrusted remote filename into a safe single path component.
pub fn sanitize_filename(raw: &str) -> Result<String, &'static str> {
    let stripped = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = stripped
        .chars()
        .filter(|c| !c.is_control() && *c != '\0' && *c != '/' && *c != '\\')
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return Err("filename is empty or invalid");
    }

    let mut out = String::new();
    for ch in trimmed.chars() {
        if out.len() + ch.len_utf8() > MAX_FILENAME_BYTES {
            break;
        }
        out.push(ch);
    }
    if out.is_empty() {
        return Err("filename is empty after sanitization");
    }
    Ok(out)
}

/// Sanitizes a remote relative path (`/`-separated, no leading slash) into a
/// safe nested relative path. Rejects traversal (`..`), absolute paths, and
/// empty results. Used to jail sync/FUSE paths under a transfer root.
pub fn sanitize_rel_path(raw: &str) -> Result<PathBuf, &'static str> {
    if raw.is_empty() {
        return Ok(PathBuf::new());
    }
    if raw.starts_with('/') || raw.starts_with('\\') {
        return Err("path must be relative");
    }
    let mut out = PathBuf::new();
    for comp in raw.split('/') {
        if comp.is_empty() || comp == "." {
            continue;
        }
        if comp == ".." {
            return Err("path traversal not allowed");
        }
        out.push(sanitize_filename(comp)?);
    }
    if out.as_os_str().is_empty() {
        return Err("path is empty");
    }
    Ok(out)
}

/// Joins `rel` (already sanitized) under `root`, verifying the result stays inside.
pub fn jail_join(root: &Path, rel: &Path) -> PathBuf {
    let joined = root.join(rel);
    debug_assert!(joined.starts_with(root));
    joined
}

/// Allocates a non-clobbering path inside `dest_dir` for an already-sanitized filename.
pub fn unique_dest_path(dest_dir: &Path, safe_name: &str) -> PathBuf {
    let candidate = dest_dir.join(safe_name);
    if !candidate.exists() {
        return candidate;
    }
    let path = Path::new(safe_name);
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(safe_name);
    let ext = path.extension().and_then(|e| e.to_str());
    for idx in 1..10_000u32 {
        let name = match ext {
            Some(ext) if !ext.is_empty() => format!("{stem} ({idx}).{ext}"),
            _ => format!("{stem} ({idx})"),
        };
        let p = dest_dir.join(name);
        if !p.exists() {
            return p;
        }
    }
    dest_dir.join(format!("{safe_name}.recv"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_traversal_and_strips_control_chars() {
        assert_eq!(sanitize_filename("../../etc/passwd").unwrap(), "passwd");
        assert_eq!(sanitize_filename("..").is_err(), true);
        assert_eq!(sanitize_filename("...").is_err(), true);
        assert_eq!(sanitize_filename("a\0b\nc.txt").unwrap(), "abc.txt");
        assert_eq!(sanitize_filename("C:\\Users\\evil\\photo.jpg").unwrap(), "photo.jpg");
    }

    #[test]
    fn sanitizes_relative_paths_and_blocks_traversal() {
        assert_eq!(sanitize_rel_path("a/b.txt").unwrap(), PathBuf::from("a/b.txt"));
        assert_eq!(sanitize_rel_path("").unwrap(), PathBuf::new());
        assert_eq!(sanitize_rel_path("./a//b.txt").unwrap(), PathBuf::from("a/b.txt"));
        assert!(sanitize_rel_path("../etc/passwd").is_err());
        assert!(sanitize_rel_path("a/../../b").is_err());
        assert!(sanitize_rel_path("/abs/path").is_err());
        assert_eq!(sanitize_rel_path("DCIM/Camera/IMG 1.jpg").unwrap(), PathBuf::from("DCIM/Camera/IMG 1.jpg"));
    }

    #[test]
    fn validates_android_package_names_strictly() {
        assert_eq!(validate_package_name("com.android.settings").unwrap(), "com.android.settings");
        assert_eq!(validate_package_name("org.mozilla.firefox_beta").unwrap(), "org.mozilla.firefox_beta");
        assert!(validate_package_name("").is_err());
        assert!(validate_package_name("settings").is_err());
        assert!(validate_package_name("com..settings").is_err());
        assert!(validate_package_name("../com.evil").is_err());
        assert!(validate_package_name("com.evil/app").is_err());
        assert!(validate_package_name("com.evil;id").is_err());
        assert!(validate_package_name("com.1bad").is_err());
        assert!(validate_package_name("com.bad space").is_err());
    }

    #[test]
    fn sanitizes_desktop_text_and_validates_png() {
        assert_eq!(sanitize_desktop_text("Foo\nExec=sh %u\r\n  Bar\0", "App"), "Foo Exec=sh u Bar");
        assert_eq!(sanitize_desktop_text("   \n\t ", "Android App"), "Android App");
        assert!(is_valid_png_icon(b"\x89PNG\r\n\x1a\nrest"));
        assert!(!is_valid_png_icon(b"not-a-png"));
        assert!(!is_valid_png_icon(&[]));
    }

    #[test]
    fn validates_dial_numbers_dtmf_and_contact_matching() {
        assert_eq!(sanitize_dial_number("+91 (987) 654-3210").unwrap(), "+919876543210");
        assert_eq!(sanitize_dial_number("*#06#").unwrap(), "*#06#");
        assert!(sanitize_dial_number("<1234>").is_err());
        assert!(sanitize_dial_number("").is_err());
        assert_eq!(sanitize_dtmf_tones("12#a").unwrap(), "12#A");
        assert!(sanitize_dtmf_tones("12x").is_err());
        assert!(phone_numbers_match("+91 98765 43210", "09876543210"));
        assert!(!phone_numbers_match("1234567", "7654321"));
    }
}


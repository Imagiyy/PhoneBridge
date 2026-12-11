//! Filename and path sanitization helpers to prevent traversal and unsafe paths.

use std::path::{Path, PathBuf};

/// Maximum sanitized filename length in bytes.
pub const MAX_FILENAME_BYTES: usize = 200;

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
}


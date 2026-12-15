//! File name sanitisation.
//!
//! Names that come from remote servers (`Content-Disposition`, URL paths) or from
//! media titles are untrusted. They are reduced to a single, safe path component that
//! is valid on Windows, macOS and Linux: no separators, no reserved device names, no
//! control or bidirectional-override characters, bounded length.

use std::path::{Path, PathBuf};
use uuid::Uuid;

/// Maximum number of characters in a file name we produce. NTFS allows 255 UTF-16
/// code units per component; staying well below leaves room for " (1)" suffixes and
/// for long destination folders.
pub const MAX_FILENAME_CHARS: usize = 180;

/// Characters that are illegal in Windows file names.
const ILLEGAL: &[char] = &['<', '>', ':', '"', '/', '\\', '|', '?', '*'];

/// Zero-width, bidi-override and soft-hyphen characters. These can be used to make a
/// file look like it has a different extension than it really has.
fn is_invisible(ch: char) -> bool {
    matches!(
        ch,
        '\u{00AD}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2069}'
            | '\u{FEFF}'
    )
}

/// Reserved DOS device names. A file called `CON.mp4` cannot be created on Windows.
pub fn is_reserved_windows_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").trim().to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit()
            && stem.as_bytes()[3] != b'0')
}

/// Splits a file name into its stem and extension (without the dot).
pub fn split_extension(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(0) | None => (name, ""),
        Some(pos) => (&name[..pos], &name[pos + 1..]),
    }
}

/// Shortens a name to `max_chars` characters while keeping its extension.
pub fn truncate_filename(name: &str, max_chars: usize) -> String {
    if name.chars().count() <= max_chars {
        return name.to_string();
    }
    let (stem, ext) = split_extension(name);
    let ext_len = if ext.is_empty() { 0 } else { ext.chars().count() + 1 };
    let keep = max_chars.saturating_sub(ext_len).max(1);
    let mut out: String = stem.chars().take(keep).collect();
    while out.ends_with([' ', '.']) {
        out.pop();
    }
    if out.is_empty() {
        out.push('f');
    }
    if ext.is_empty() {
        out
    } else {
        format!("{out}.{ext}")
    }
}

/// Converts arbitrary text into a safe single-component file name.
///
/// Illegal characters become underscores, runs of spaces collapse, leading/trailing
/// dots and spaces are removed, reserved device names are prefixed, and the result is
/// truncated. `fallback` is used (and itself sanitised) when nothing usable remains.
pub fn sanitize_filename(input: &str, fallback: &str) -> String {
    let mut replaced = String::with_capacity(input.len());
    for ch in input.chars() {
        if ch.is_control() || ILLEGAL.contains(&ch) || is_invisible(ch) {
            replaced.push('_');
        } else {
            replaced.push(ch);
        }
    }

    let mut collapsed = String::with_capacity(replaced.len());
    let mut prev_space = false;
    for ch in replaced.chars() {
        let is_space = ch == ' ';
        if is_space && prev_space {
            continue;
        }
        collapsed.push(ch);
        prev_space = is_space;
    }

    let trimmed = collapsed.trim_matches(|c: char| c == ' ' || c == '.');
    let mut name = if trimmed.is_empty() {
        let mut fb: String = fallback
            .chars()
            .map(|ch| if ch.is_control() || ILLEGAL.contains(&ch) || is_invisible(ch) { '_' } else { ch })
            .collect();
        fb = fb.trim_matches(|c: char| c == ' ' || c == '.').to_string();
        if fb.is_empty() {
            "download".to_string()
        } else {
            fb
        }
    } else {
        trimmed.to_string()
    };

    if is_reserved_windows_name(&name) {
        name.insert(0, '_');
    }
    truncate_filename(&name, MAX_FILENAME_CHARS)
}

/// Extracts a file name from a `Content-Disposition` header value.
///
/// Supports RFC 5987 (`filename*=UTF-8''…`) and the classic quoted or token form.
/// The returned name is *not* sanitised; callers must pass it through
/// [`sanitize_filename`].
pub fn filename_from_content_disposition(header: &str) -> Option<String> {
    let mut classic: Option<String> = None;
    for part in split_header_params(header) {
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim();
        if key == "filename*" {
            if let Some(decoded) = decode_ext_value(value) {
                if !decoded.is_empty() {
                    return Some(decoded);
                }
            }
        } else if key == "filename" {
            let unquoted = unquote(value);
            if !unquoted.is_empty() {
                classic = Some(unquoted);
            }
        }
    }
    classic
}

/// Splits on `;` while respecting quoted strings.
fn split_header_params(header: &str) -> impl Iterator<Item = &str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut in_quotes = false;
    for (idx, ch) in header.char_indices() {
        match ch {
            '"' => in_quotes = !in_quotes,
            ';' if !in_quotes => {
                parts.push(&header[start..idx]);
                start = idx + 1;
            }
            _ => {}
        }
    }
    parts.push(&header[start..]);
    parts.into_iter()
}

fn unquote(value: &str) -> String {
    let value = value.trim();
    if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
        value[1..value.len() - 1].replace("\\\"", "\"").replace("\\\\", "\\")
    } else {
        value.to_string()
    }
}

/// Decodes `charset'language'percent-encoded` (RFC 5987).
fn decode_ext_value(value: &str) -> Option<String> {
    let mut pieces = value.splitn(3, '\'');
    let charset = pieces.next()?.to_ascii_lowercase();
    let _language = pieces.next()?;
    let encoded = pieces.next()?;
    let bytes = percent_encoding::percent_decode_str(encoded).collect::<Vec<u8>>();
    match charset.as_str() {
        "utf-8" | "utf8" | "" => String::from_utf8(bytes).ok(),
        "iso-8859-1" | "latin1" | "windows-1252" => Some(bytes.iter().map(|b| *b as char).collect()),
        _ => None,
    }
}

/// Extracts a file name candidate from the last path segment of a URL.
pub fn filename_from_url(url: &url::Url) -> Option<String> {
    let last = url.path_segments()?.next_back()?;
    if last.is_empty() {
        return None;
    }
    let decoded = percent_encoding::percent_decode_str(last).decode_utf8().ok()?.into_owned();
    if decoded.is_empty() || decoded == "." || decoded == ".." {
        None
    } else {
        Some(decoded)
    }
}

/// Returns the conventional extension for a `Content-Type` value, if known.
pub fn extension_for_content_type(content_type: &str) -> Option<&'static str> {
    let mime = content_type.split(';').next()?.trim().to_ascii_lowercase();
    let known: &'static str = match mime.as_str() {
        // Generic binary: no meaningful extension can be inferred.
        "application/octet-stream" | "binary/octet-stream" => return None,
        "video/mp4" => "mp4",
        "video/x-matroska" => "mkv",
        "video/webm" => "webm",
        "video/quicktime" => "mov",
        "video/x-msvideo" | "video/avi" => "avi",
        "video/x-flv" => "flv",
        "video/mpeg" => "mpg",
        "video/x-ms-wmv" => "wmv",
        "video/3gpp" => "3gp",
        "video/mp2t" => "ts",
        "audio/mpeg" | "audio/mp3" => "mp3",
        "audio/mp4" | "audio/x-m4a" | "audio/m4a" => "m4a",
        "audio/aac" | "audio/x-aac" => "aac",
        "audio/ogg" | "application/ogg" => "ogg",
        "audio/opus" => "opus",
        "audio/wav" | "audio/x-wav" | "audio/wave" | "audio/vnd.wave" => "wav",
        "audio/flac" | "audio/x-flac" => "flac",
        "audio/x-ms-wma" => "wma",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/png" => "png",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/svg+xml" => "svg",
        "image/bmp" => "bmp",
        "image/tiff" => "tif",
        "image/x-icon" | "image/vnd.microsoft.icon" => "ico",
        "image/avif" => "avif",
        "application/pdf" => "pdf",
        "application/zip" | "application/x-zip-compressed" => "zip",
        "application/x-7z-compressed" => "7z",
        "application/vnd.rar" | "application/x-rar-compressed" => "rar",
        "application/x-tar" => "tar",
        "application/gzip" | "application/x-gzip" => "gz",
        "application/x-bzip2" => "bz2",
        "application/x-xz" => "xz",
        "application/zstd" => "zst",
        "application/x-iso9660-image" => "iso",
        "application/x-msdownload" | "application/x-msdos-program" => "exe",
        "application/x-msi" => "msi",
        "application/vnd.android.package-archive" => "apk",
        "application/x-debian-package" => "deb",
        "application/x-rpm" => "rpm",
        "application/x-bittorrent" => "torrent",
        "application/epub+zip" => "epub",
        "application/json" => "json",
        "application/xml" | "text/xml" => "xml",
        "text/plain" => "txt",
        "text/csv" => "csv",
        "text/html" => "html",
        "text/vtt" => "vtt",
        "application/x-subrip" | "application/srt" => "srt",
        "font/ttf" => "ttf",
        "font/otf" => "otf",
        "font/woff" => "woff",
        "font/woff2" => "woff2",
        _ => {
            let guess = mime_guess::get_mime_extensions_str(&mime)?;
            return guess.first().copied();
        }
    };
    Some(known)
}

/// True when a path, or one of the partial-download side files that belong to it, exists.
pub fn path_taken(path: &Path) -> bool {
    if std::fs::symlink_metadata(path).is_ok() {
        return true;
    }
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let taken = |suffix: &str| {
        let side = path.with_file_name(format!("{name}{suffix}"));
        std::fs::symlink_metadata(side).is_ok()
    };
    taken(".part") || taken(".gsdl")
}

/// Returns a path in `dir` that does not collide with an existing file by appending
/// ` (1)`, ` (2)`, … before the extension. Never overwrites.
pub fn unique_path(dir: &Path, filename: &str) -> PathBuf {
    let first = dir.join(filename);
    if !path_taken(&first) {
        return first;
    }
    let (stem, ext) = split_extension(filename);
    let suffix_budget = 7; // " (999)" plus margin
    let stem = truncate_filename(stem, MAX_FILENAME_CHARS - suffix_budget - if ext.is_empty() { 0 } else { ext.len() + 1 });
    for n in 1..=999u32 {
        let name = if ext.is_empty() {
            format!("{stem} ({n})")
        } else {
            format!("{stem} ({n}).{ext}")
        };
        let candidate = dir.join(name);
        if !path_taken(&candidate) {
            return candidate;
        }
    }
    dir.join(format!("{stem} ({})", Uuid::new_v4().simple()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_illegal_and_invisible_characters() {
        assert_eq!(sanitize_filename("a/b\\c:d*e?f\"g<h>i|j", "x"), "a_b_c_d_e_f_g_h_i_j");
        assert_eq!(sanitize_filename("evil\u{202E}cod.exe", "x"), "evil_cod.exe");
        assert_eq!(sanitize_filename("zero\u{200B}width", "x"), "zero_width");
        assert_eq!(sanitize_filename("tab\there", "x"), "tab_here");
    }

    #[test]
    fn strips_traversal_and_separators() {
        for input in ["../../etc/passwd", "..\\..\\Windows\\System32\\evil.dll", "/absolute/path", "C:\\Users\\x\\file"] {
            let name = sanitize_filename(input, "fallback");
            assert!(!name.contains('/') && !name.contains('\\') && !name.contains(':'), "{name}");
            assert!(!name.split('.').any(|p| p == ".."), "{name}");
        }
        assert_eq!(sanitize_filename("../../etc/passwd", "fb"), "_.._etc_passwd");
    }

    #[test]
    fn handles_empty_and_dot_only_names() {
        assert_eq!(sanitize_filename("", "download"), "download");
        assert_eq!(sanitize_filename("...", "video"), "video");
        assert_eq!(sanitize_filename("   . .  ", ""), "download");
        assert_eq!(sanitize_filename("..", "fb"), "fb");
    }

    #[test]
    fn avoids_reserved_device_names() {
        assert_eq!(sanitize_filename("CON", "x"), "_CON");
        assert_eq!(sanitize_filename("nul.mp4", "x"), "_nul.mp4");
        assert_eq!(sanitize_filename("com1.txt", "x"), "_com1.txt");
        assert_eq!(sanitize_filename("COM0.txt", "x"), "COM0.txt");
        assert_eq!(sanitize_filename("console.mp4", "x"), "console.mp4");
    }

    #[test]
    fn truncates_but_keeps_extension() {
        let long = format!("{}.mp4", "é".repeat(400));
        let name = sanitize_filename(&long, "x");
        assert!(name.chars().count() <= MAX_FILENAME_CHARS);
        assert!(name.ends_with(".mp4"));
        assert!(name.trim_end_matches(".mp4").chars().all(|c| c == 'é'));
    }

    #[test]
    fn parses_content_disposition() {
        assert_eq!(
            filename_from_content_disposition("attachment; filename=\"My Video (1).mp4\"").as_deref(),
            Some("My Video (1).mp4")
        );
        assert_eq!(
            filename_from_content_disposition("attachment; filename=report.pdf").as_deref(),
            Some("report.pdf")
        );
        assert_eq!(
            filename_from_content_disposition("attachment; filename*=UTF-8''caf%C3%A9%20no%C3%ABl.mkv").as_deref(),
            Some("café noël.mkv")
        );
        assert_eq!(
            filename_from_content_disposition("attachment; filename=\"fallback.bin\"; filename*=UTF-8''better.bin").as_deref(),
            Some("better.bin")
        );
        assert_eq!(
            filename_from_content_disposition("attachment; filename=\"a;b.txt\"").as_deref(),
            Some("a;b.txt")
        );
        assert_eq!(filename_from_content_disposition("inline"), None);
        assert_eq!(filename_from_content_disposition("attachment; filename=\"\""), None);
    }

    #[test]
    fn content_disposition_names_are_sanitised_by_callers() {
        let raw = filename_from_content_disposition("attachment; filename=\"../../evil.exe\"").unwrap();
        assert_eq!(sanitize_filename(&raw, "download"), "_.._evil.exe");
    }

    #[test]
    fn extracts_names_from_urls() {
        let url = url::Url::parse("https://example.com/dir/My%20File.zip?x=1").unwrap();
        assert_eq!(filename_from_url(&url).as_deref(), Some("My File.zip"));
        let url = url::Url::parse("https://example.com/").unwrap();
        assert_eq!(filename_from_url(&url), None);
        let url = url::Url::parse("https://example.com/a/..").unwrap();
        assert_eq!(filename_from_url(&url), None);
    }

    #[test]
    fn maps_content_types() {
        assert_eq!(extension_for_content_type("video/mp4"), Some("mp4"));
        assert_eq!(extension_for_content_type("audio/mpeg; charset=binary"), Some("mp3"));
        assert_eq!(extension_for_content_type("application/octet-stream"), None);
    }

    #[test]
    fn unique_path_appends_counter() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("clip.mp4"), b"x").unwrap();
        assert_eq!(unique_path(dir.path(), "clip.mp4"), dir.path().join("clip (1).mp4"));
        std::fs::write(dir.path().join("clip (1).mp4"), b"x").unwrap();
        assert_eq!(unique_path(dir.path(), "clip.mp4"), dir.path().join("clip (2).mp4"));
        assert_eq!(unique_path(dir.path(), "other.mp4"), dir.path().join("other.mp4"));
    }

    #[test]
    fn unique_path_respects_partial_files() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("clip.mp4.part"), b"x").unwrap();
        assert_eq!(unique_path(dir.path(), "clip.mp4"), dir.path().join("clip (1).mp4"));
    }
}

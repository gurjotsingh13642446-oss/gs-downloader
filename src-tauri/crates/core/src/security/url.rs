//! URL validation and classification.
//!
//! Only public `http`/`https` URLs are ever accepted. Schemes that can reach the local
//! machine or execute code (`file:`, `javascript:`, `data:`, …) are rejected outright,
//! as are URLs carrying embedded credentials.

use crate::error::{AppError, AppResult, ErrorCode};
use url::Url;

/// Upper bound on the length of a URL we will even try to parse.
pub const MAX_URL_LENGTH: usize = 4096;

/// Schemes that are recognised without a `://` separator so they can be rejected
/// explicitly instead of being mistaken for `host:port`.
const OPAQUE_SCHEMES: &[&str] = &[
    "javascript", "data", "mailto", "magnet", "file", "ftp", "ftps", "sftp", "tel", "sms", "blob",
    "about", "chrome", "edge", "view-source", "intent", "ws", "wss", "rtmp", "rtsp", "mms",
];

/// Extensions that identify a link as a directly downloadable file.
const DIRECT_FILE_EXTENSIONS: &[&str] = &[
    // archives & disk images
    "zip", "rar", "7z", "tar", "gz", "tgz", "bz2", "xz", "zst", "iso", "dmg", "img", "cab",
    // installers & packages
    "exe", "msi", "msix", "apk", "deb", "rpm", "pkg", "appimage", "jar", "war",
    // documents
    "pdf", "epub", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", "csv", "rtf",
    // audio
    "mp3", "flac", "wav", "m4a", "aac", "ogg", "oga", "opus", "wma", "aiff", "alac", "mid",
    // video
    "mp4", "mkv", "webm", "mov", "avi", "wmv", "flv", "m4v", "mpg", "mpeg", "ts", "m2ts", "ogv",
    "3gp", "vob", "divx",
    // images & fonts
    "jpg", "jpeg", "png", "gif", "webp", "svg", "bmp", "tif", "tiff", "ico", "avif", "heic",
    "ttf", "otf", "woff", "woff2",
    // data
    "json", "xml", "txt", "yaml", "yml", "sql", "sqlite", "db", "bin", "dat", "torrent",
];

/// What kind of resource a URL most likely points to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UrlKind {
    /// A file that can be fetched directly (the extension is lower-case, without a dot).
    DirectFile { extension: String },
    /// An HTML page or a bare site address.
    Webpage,
    /// Anything else: handed to the media extractor.
    Media,
}

/// Parses and validates a URL typed or pasted by the user.
///
/// A missing scheme is tolerated for plain `host/path` input (`example.com/file.zip`
/// becomes `https://example.com/file.zip`); everything else must be explicit.
pub fn validate_url(input: &str) -> AppResult<Url> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(AppError::invalid_url("Enter a URL to continue."));
    }
    if trimmed.len() > MAX_URL_LENGTH {
        return Err(AppError::invalid_url("This link is too long to be a valid URL."));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(AppError::invalid_url("The link contains invalid characters."));
    }

    let candidate = if has_explicit_scheme(trimmed) {
        trimmed.to_string()
    } else {
        prepend_scheme(trimmed)?
    };

    let mut url = Url::parse(&candidate)
        .map_err(|err| AppError::invalid_url("The link is not a valid URL.").with_details(err.to_string()))?;

    let scheme = url.scheme().to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err(AppError::new(
            ErrorCode::InvalidUrl,
            format!("Links starting with “{scheme}:” are not supported."),
        )
        .with_suggestion("Only http:// and https:// links can be downloaded."));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(AppError::new(
            ErrorCode::InvalidUrl,
            "Links with embedded credentials are not supported.",
        )
        .with_suggestion("Remove the username and password from the link, then try again."));
    }
    match url.host_str() {
        Some(host) if !host.is_empty() => {}
        _ => return Err(AppError::invalid_url("The link is missing a website address.")),
    }
    // Fragments are never sent to servers and are not part of the resource identity.
    url.set_fragment(None);
    Ok(url)
}

/// Accepts either a bare URL or a snippet of text containing one (e.g. a message that
/// was copied together with a link) and returns the first valid URL in it.
pub fn parse_user_input(input: &str) -> AppResult<Url> {
    let trimmed = input.trim();
    if let Ok(url) = validate_url(trimmed) {
        return Ok(url);
    }
    if let Some(candidate) = find_embedded_url(trimmed) {
        if let Ok(url) = validate_url(candidate) {
            return Ok(url);
        }
    }
    // A bare "host/path" token inside a short snippet.
    for token in trimmed.split_whitespace() {
        let token = token.trim_matches(|c: char| matches!(c, '"' | '\'' | '(' | ')' | '[' | ']' | '<' | '>' | ',' | ';'));
        if let Ok(url) = validate_url(token) {
            return Ok(url);
        }
    }
    // Nothing worked: return the error for the input as a whole.
    validate_url(trimmed)
}

fn has_explicit_scheme(input: &str) -> bool {
    if let Some(pos) = input.find("://") {
        let scheme = &input[..pos];
        return !scheme.is_empty()
            && scheme.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
            && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    }
    if let Some(pos) = input.find(':') {
        let scheme = input[..pos].to_ascii_lowercase();
        return OPAQUE_SCHEMES.contains(&scheme.as_str());
    }
    false
}

fn prepend_scheme(input: &str) -> AppResult<String> {
    let authority_end = input.find(['/', '?', '#']).unwrap_or(input.len());
    let authority = &input[..authority_end];
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    let host = host_port.split(':').next().unwrap_or("");
    let is_local = host.eq_ignore_ascii_case("localhost")
        || host.starts_with('[')
        || host.parse::<std::net::Ipv4Addr>().is_ok();
    let looks_like_host = !host.is_empty() && (host.contains('.') || is_local);
    if !looks_like_host {
        return Err(AppError::invalid_url("The link is not a valid URL.")
            .with_suggestion("Include the full address, for example https://example.com/video."));
    }
    let scheme = if is_local { "http://" } else { "https://" };
    Ok(format!("{scheme}{input}"))
}

fn find_embedded_url(text: &str) -> Option<&str> {
    let lower = text.to_ascii_lowercase();
    let mut from = 0;
    while let Some(pos) = lower[from..].find("http") {
        let start = from + pos;
        let rest = &text[start..];
        let head = rest.as_bytes();
        let is_http = head.len() > 7 && head[..7].eq_ignore_ascii_case(b"http://");
        let is_https = head.len() > 8 && head[..8].eq_ignore_ascii_case(b"https://");
        if is_http || is_https {
            let end = rest
                .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'' | '`'))
                .unwrap_or(rest.len());
            let mut candidate = &rest[..end];
            while let Some(last) = candidate.chars().last() {
                if matches!(last, '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}' | '\'' | '"') {
                    candidate = &candidate[..candidate.len() - last.len_utf8()];
                } else {
                    break;
                }
            }
            if candidate.len() > 8 {
                return Some(candidate);
            }
        }
        from = start + 4;
    }
    None
}

/// Returns the lower-case extension of the URL's last path segment, if it has one.
pub fn path_extension(url: &Url) -> Option<String> {
    let last = url.path_segments()?.next_back()?;
    let ext = last.rsplit_once('.')?.1;
    if ext.is_empty() || ext.len() > 10 || !ext.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    Some(ext.to_ascii_lowercase())
}

/// Returns the direct-file extension of a URL, if the path ends with a known one.
pub fn direct_file_extension(url: &Url) -> Option<String> {
    let ext = path_extension(url)?;
    DIRECT_FILE_EXTENSIONS.contains(&ext.as_str()).then_some(ext)
}

/// Classifies a URL by its path. This is only a routing hint: the desktop layer may
/// override it (the user can always choose "direct file" explicitly) and the actual
/// content type is confirmed with the server.
pub fn classify_url(url: &Url) -> UrlKind {
    if let Some(extension) = direct_file_extension(url) {
        return UrlKind::DirectFile { extension };
    }
    let path = url.path();
    let last = path.rsplit('/').next().unwrap_or("");
    if path == "/" || last.is_empty() || matches!(last.to_ascii_lowercase().as_str(), "index.html" | "index.htm" | "index.php" | "default.aspx") {
        return UrlKind::Webpage;
    }
    UrlKind::Media
}

/// Returns a log-safe form of a URL: the query string (which may contain tokens) is
/// replaced with an ellipsis.
pub fn redact_url(url: &Url) -> String {
    let mut copy = url.clone();
    if copy.query().is_some() {
        copy.set_query(Some("…"));
    }
    copy.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_http_and_https() {
        assert_eq!(validate_url("https://example.com/a?b=1#frag").unwrap().as_str(), "https://example.com/a?b=1");
        assert_eq!(validate_url("  http://example.com  ").unwrap().as_str(), "http://example.com/");
    }

    #[test]
    fn rejects_dangerous_schemes() {
        for input in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,<script>alert(1)</script>",
            "ftp://example.com/file.zip",
            "magnet:?xt=urn:btih:abc",
            "\\\\server\\share\\file",
        ] {
            let err = validate_url(input).unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidUrl, "input {input}");
        }
    }

    #[test]
    fn rejects_credentials_and_control_characters() {
        assert!(validate_url("https://user:pass@example.com/x").is_err());
        assert!(validate_url("https://example.com/\u{0000}x").is_err());
        assert!(validate_url("https://example.com/a\nb").is_err());
    }

    #[test]
    fn rejects_empty_and_overlong_input() {
        assert!(validate_url("").is_err());
        assert!(validate_url("   ").is_err());
        let long = format!("https://example.com/{}", "a".repeat(MAX_URL_LENGTH));
        assert!(validate_url(&long).is_err());
    }

    #[test]
    fn adds_missing_scheme() {
        assert_eq!(validate_url("example.com/file.zip").unwrap().as_str(), "https://example.com/file.zip");
        assert_eq!(validate_url("localhost:8080/x").unwrap().as_str(), "http://localhost:8080/x");
        assert_eq!(validate_url("192.168.1.5:9000/a.iso").unwrap().as_str(), "http://192.168.1.5:9000/a.iso");
        assert!(validate_url("hello world").is_err());
        assert!(validate_url("just-a-word").is_err());
    }

    #[test]
    fn extracts_url_from_text() {
        let url = parse_user_input("Look at this: https://example.com/watch?v=abc123, it's great!").unwrap();
        assert_eq!(url.as_str(), "https://example.com/watch?v=abc123");
        let url = parse_user_input("see (https://example.com/a_(b).mp4) now").unwrap();
        assert_eq!(url.as_str(), "https://example.com/a_(b).mp4");
        let url = parse_user_input("no scheme here example.org/file.zip").unwrap();
        assert_eq!(url.as_str(), "https://example.org/file.zip");
        assert!(parse_user_input("nothing to see here").is_err());
    }

    #[test]
    fn classifies_urls() {
        let kind = classify_url(&Url::parse("https://example.com/archive.zip").unwrap());
        assert_eq!(kind, UrlKind::DirectFile { extension: "zip".into() });
        assert_eq!(classify_url(&Url::parse("https://example.com/").unwrap()), UrlKind::Webpage);
        assert_eq!(classify_url(&Url::parse("https://example.com/watch?v=1").unwrap()), UrlKind::Media);
        assert_eq!(classify_url(&Url::parse("https://example.com/index.html").unwrap()), UrlKind::Webpage);
    }

    #[test]
    fn redaction_hides_query_values() {
        let url = Url::parse("https://example.com/a?token=secret&x=1").unwrap();
        let redacted = redact_url(&url);
        assert!(!redacted.contains("secret"));
        assert!(redacted.starts_with("https://example.com/a?"));
    }
}

//! Input validation and filesystem safety.
//!
//! Everything that crosses a trust boundary — URLs typed or pasted by the user, file
//! names supplied by remote servers, paths chosen in dialogs — is validated here before
//! any network or filesystem operation uses it.

pub mod filename;
pub mod path;
pub mod url;

pub use filename::{
    extension_for_content_type, filename_from_content_disposition, filename_from_url,
    is_reserved_windows_name, path_taken, sanitize_filename, split_extension, truncate_filename,
    unique_path,
};
pub use path::{is_within, normalize_lexically, safe_join};
pub use url::{
    classify_url, parse_user_input, redact_url, validate_url, UrlKind, MAX_URL_LENGTH,
};

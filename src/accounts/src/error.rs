use std::fmt;

use serde::Deserialize;

/// Errors returned by HikariSub account sign-in, token storage, and API operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountError {
    SignedOut,
    Unauthorized,
    Forbidden(String),
    NotFound(String),
    PreconditionFailed {
        current_etag: Option<String>,
        message: String,
    },
    PreconditionRequired(String),
    PayloadTooLarge(String),
    CloudStyleLimitReached,
    RateLimited {
        retry_after_secs: Option<u64>,
        message: String,
    },
    BadRequest {
        code: String,
        message: String,
    },
    Server {
        status: u16,
        message: String,
    },
    Network(String),
    LocalStorage(String),
    Timeout,
    Cancelled,
    StateMismatch,
    InvalidResponse(String),
    CredentialStore(String),
    InvalidConfig(String),
}

impl fmt::Display for AccountError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SignedOut => f.write_str("not signed in"),
            Self::Unauthorized => f.write_str("session expired or unauthorized"),
            Self::Forbidden(msg) => f.write_str(msg),
            Self::NotFound(msg) => f.write_str(msg),
            Self::PreconditionFailed { message, .. } => f.write_str(message),
            Self::PreconditionRequired(msg) => f.write_str(msg),
            Self::PayloadTooLarge(msg) => f.write_str(msg),
            Self::CloudStyleLimitReached => f.write_str("cloud style limit reached (100 of 100)"),
            Self::RateLimited { message, .. } => f.write_str(message),
            Self::BadRequest { message, .. } => f.write_str(message),
            Self::Server { status, message } => write!(f, "server error ({status}): {message}"),
            Self::Network(msg) => f.write_str(msg),
            Self::LocalStorage(msg) => f.write_str(msg),
            Self::Timeout => f.write_str("operation timed out"),
            Self::Cancelled => f.write_str("operation cancelled"),
            Self::StateMismatch => f.write_str("OAuth state verification failed"),
            Self::InvalidResponse(msg) => f.write_str(msg),
            Self::CredentialStore(msg) => f.write_str(msg),
            Self::InvalidConfig(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for AccountError {}

#[derive(Deserialize)]
struct ErrorEnvelope {
    error: ErrorBody,
}

#[derive(Deserialize)]
struct ErrorBody {
    #[serde(default)]
    code: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    current_etag: Option<String>,
}

/// Strips optional surrounding HTTP ETag quotes.
pub fn normalize_etag(raw: &str) -> String {
    let trimmed = raw.trim();
    let trimmed = trimmed.strip_prefix("W/").unwrap_or(trimmed);
    trimmed
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(trimmed)
        .to_owned()
}

/// Formats an ETag value as a strong quoted HTTP entity-tag.
pub fn quote_etag(etag: &str) -> String {
    let bare = normalize_etag(etag);
    format!("\"{bare}\"")
}

/// Parses an HTTP error status and optional JSON error envelope into [`AccountError`].
pub fn parse_error_response(
    status: u16,
    etag_header: Option<&str>,
    retry_after_secs: Option<u64>,
    body: &[u8],
) -> AccountError {
    let parsed = serde_json::from_slice::<ErrorEnvelope>(body)
        .ok()
        .map(|e| e.error);
    let (code, message, body_etag) = match parsed {
        Some(err) => (err.code, err.message, err.current_etag),
        None => (String::new(), format!("HTTP {status}"), None),
    };
    let message = if message.is_empty() {
        format!("HTTP {status}")
    } else {
        message
    };

    match status {
        401 => AccountError::Unauthorized,
        403 => AccountError::Forbidden(message),
        404 => AccountError::NotFound(message),
        412 => {
            let current_etag = body_etag
                .filter(|s| !s.is_empty())
                .or_else(|| etag_header.map(normalize_etag))
                .filter(|s| !s.is_empty());
            AccountError::PreconditionFailed {
                current_etag,
                message,
            }
        }
        413 => AccountError::PayloadTooLarge(message),
        422 if code == "cloud_style_limit_reached" => AccountError::CloudStyleLimitReached,
        428 => AccountError::PreconditionRequired(message),
        429 => AccountError::RateLimited {
            retry_after_secs,
            message,
        },
        400 | 422 => AccountError::BadRequest { code, message },
        _ => AccountError::Server { status, message },
    }
}

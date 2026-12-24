use shared::failure::FailureCode;
use thiserror::Error;

pub type CoreResult<T> = Result<T, CoreError>;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("database error: {0}")]
    Db(#[from] sqlx::Error),

    #[error("migration error: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),

    #[error("http error: {0}")]
    Http(reqwest::Error),

    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("audio storage limit reached")]
    AudioStorageFull,

    #[error("url parse error: {0}")]
    Url(#[from] url::ParseError),

    #[error("websocket error: {0}")]
    WebSocket(String),

    #[error("not configured: {0}")]
    NotConfigured(&'static str),

    #[error("offline mode active and resource not cached: {0}")]
    Offline(String),

    #[error("subsonic error {code}: {message}")]
    Subsonic { code: i64, message: String },

    #[error("server returned HTTP {status}: {body}")]
    ServerHttp { status: u16, body: String },

    /// `gone` when the server keeps nothing of the download any more.
    #[error("the server refused: {reason:?}")]
    TransferRefused {
        reason: shared::transfers::TransferRefusal,
        gone: bool,
    },

    /// It takes no download for a reason of its own.
    #[error("the server refused the download: {}", .0.code.as_str())]
    DownloadRefused(Box<shared::failure::Failure>),

    #[error("invalid input: {0}")]
    InvalidInput(String),
}

impl CoreError {
    /// Nobody answered, or a proxy said so.
    pub fn server_is_away(&self) -> bool {
        match self {
            Self::Http(err) => err.is_request() || err.is_connect() || err.is_timeout(),
            Self::ServerHttp { status, .. } => shared::failure::is_from_a_proxy(*status),
            _ => false,
        }
    }

    /// The server, or a proxy before it, gave no clear answer, or knows nothing of what it was asked
    /// about any more: what was asked for can be done or not.
    pub fn leaves_open_what_happened(&self) -> bool {
        matches!(self, Self::Http(_) | Self::ServerHttp { status: 404 | 410 | 500.., .. })
            || self.failure_code() == Some(FailureCode::UnknownHandle)
    }

    /// Why the server refused, if it was the server that answered.
    pub fn failure_code(&self) -> Option<FailureCode> {
        let Self::ServerHttp { body, .. } = self else {
            return None;
        };
        serde_json::from_value(crate::transfers::error_details(body)?.get("code")?.clone()).ok()
    }

    /// For the log: the full text can carry an address or the name of a song.
    pub fn kind(&self) -> String {
        match self {
            Self::ServerHttp { status, .. } => format!("HTTP {status}"),
            Self::Subsonic { code, .. } => format!("Subsonic code {code}"),
            Self::Http(error) if error.is_connect() => "no connection".into(),
            Self::Http(error) if error.is_timeout() => "timeout".into(),
            Self::Db(_) | Self::Migrate(_) | Self::Io(_) => "own files".into(),
            _ => "no usable answer".into(),
        }
    }
}

impl From<reqwest::Error> for CoreError {
    fn from(err: reqwest::Error) -> Self {
        // Always strip request URLs (which carry Subsonic `t=`/`s=` auth query parameters)
        // so credentials never leak into logs, `mutation_outbox.last_error`, or `FfiError`.
        Self::Http(err.without_url())
    }
}

#[cfg(test)]
mod tests {
    use super::CoreError;

    #[test]
    fn a_server_behind_a_proxy_is_away_whatever_the_proxy_calls_it() {
        let away = |status| {
            CoreError::ServerHttp { status, body: String::new() }.server_is_away()
        };
        assert_eq!([502, 504, 408, 524].map(away), [true; 4]);
        assert_eq!([401, 404, 500].map(away), [false; 3]);
    }

    #[test]
    fn the_kind_of_an_error_names_no_address_and_no_song() {
        let body = "Night Prowler at https://music.example.net".to_string();
        let kinds = [
            CoreError::ServerHttp {
                status: 502,
                body: body.clone(),
            },
            CoreError::Subsonic {
                code: 40,
                message: body.clone(),
            },
            CoreError::Io(std::io::Error::other(body.clone())),
            CoreError::Offline(body),
        ]
        .map(|error| error.kind());
        let known = "HTTP 502, Subsonic code 40, own files, no usable answer";
        assert_eq!(kinds.join(", "), known);
    }
}

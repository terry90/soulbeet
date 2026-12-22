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

    #[error("invalid input: {0}")]
    InvalidInput(String),
}

impl CoreError {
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

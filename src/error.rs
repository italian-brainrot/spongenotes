use std::path::PathBuf;

/// Errors produced by the note store and the desktop application.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("I/O error{context}: {source}", context = .context.as_ref().map(|c| format!(" while {c}")).unwrap_or_default())]
    Io {
        context: Option<String>,
        #[source]
        source: std::io::Error,
    },

    #[error("notebook folder cannot be empty")]
    EmptyFolder,

    #[error("the vault has not been initialized in {0}")]
    VaultNotInitialized(PathBuf),

    #[error("the vault in {0} is already initialized")]
    VaultAlreadyInitialized(PathBuf),

    #[error("incorrect password or damaged vault")]
    WrongPassword,

    #[error("the vault metadata is invalid: {0}")]
    InvalidVault(String),

    #[error(
        "could not decrypt note {name:?}: the file is damaged or was not encrypted for this vault"
    )]
    Decryption { name: String },

    #[error("could not encrypt note {name:?}")]
    Encryption { name: String },

    #[error("invalid note name {name:?}: {reason}")]
    InvalidNoteName { name: String, reason: String },

    #[error("note {0:?} does not exist")]
    NoteNotFound(String),

    #[error("a note named {0:?} already exists")]
    NoteAlreadyExists(String),

    #[error("invalid asset name {name:?}: {reason}")]
    InvalidAssetName { name: String, reason: String },

    #[error("the asset {0} is outside the notebook folder")]
    AssetOutsideNotebook(String),

    #[error("could not decode Markdown: {0}")]
    Markdown(String),

    #[error("could not render LaTeX: {0}")]
    Latex(String),

    #[error("clipboard error: {0}")]
    Clipboard(String),
}

impl Error {
    pub(crate) fn io(context: impl Into<String>, source: std::io::Error) -> Self {
        Self::Io {
            context: Some(context.into()),
            source,
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(source: std::io::Error) -> Self {
        Self::Io {
            context: None,
            source,
        }
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

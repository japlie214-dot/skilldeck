use thiserror::Error;

/// Exit codes defined by the Skilldeck CLI specification (Part 4 §3.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum ExitCode {
    Ok = 0,
    GeneralError = 1,
    InvalidArgs = 2,
    NetworkOrGit = 3,
    NotFound = 4,
    BlockedByPolicy = 5,
}

impl ExitCode {
    pub fn as_i32(self) -> i32 {
        self as i32
    }
}

/// Core error type shared across all Skilldeck crates.
#[derive(Debug, Error)]
pub enum SkillError {
    #[error("invalid argument: {0}")]
    InvalidArgs(String),

    #[error("not found: {0}")]
    NotFound(String),

    #[error("blocked by policy: {0}")]
    BlockedByPolicy(String),

    #[error("network or git error: {0}")]
    NetworkOrGit(String),

    #[error("unsupported symlink: {0}")]
    UnsupportedSymlink(String),

    #[error("archive security violation: {0}")]
    ZipSecurity(String),

    #[error("frontmatter error: {0}")]
    Frontmatter(String),

    #[error("config error: {0}")]
    Config(String),

    #[error("database error: {0}")]
    Database(#[from] rusqlite::Error),

    #[error("migration error: {0}")]
    Migration(#[from] rusqlite_migration::Error),

    #[error("serialization error: {0}")]
    Serialization(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

impl SkillError {
    pub fn exit_code(&self) -> ExitCode {
        match self {
            Self::InvalidArgs(_) | Self::Frontmatter(_) | Self::Config(_) => ExitCode::InvalidArgs,
            Self::NotFound(_) => ExitCode::NotFound,
            Self::BlockedByPolicy(_) | Self::UnsupportedSymlink(_) | Self::ZipSecurity(_) => {
                ExitCode::BlockedByPolicy
            }
            Self::NetworkOrGit(_) => ExitCode::NetworkOrGit,
            Self::Database(_) | Self::Migration(_) | Self::Serialization(_) | Self::Io(_) => {
                ExitCode::GeneralError
            }
        }
    }

    pub fn code_str(&self) -> &'static str {
        match self {
            Self::InvalidArgs(_) => "INVALID_ARGS",
            Self::NotFound(_) => "NOT_FOUND",
            Self::BlockedByPolicy(_) => "BLOCKED_BY_POLICY",
            Self::NetworkOrGit(_) => "NETWORK_OR_GIT",
            Self::UnsupportedSymlink(_) => "UNSUPPORTED_SYMLINK",
            Self::ZipSecurity(_) => "ZIP_SECURITY",
            Self::Frontmatter(_) => "FRONTMATTER_ERROR",
            Self::Config(_) => "CONFIG_ERROR",
            Self::Database(_) | Self::Migration(_) => "DATABASE_ERROR",
            Self::Serialization(_) => "SERIALIZATION_ERROR",
            Self::Io(_) => "IO_ERROR",
        }
    }
}

pub type Result<T> = std::result::Result<T, SkillError>;

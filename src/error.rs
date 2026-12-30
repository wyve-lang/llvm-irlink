use std::{fmt, io, path::PathBuf};

/// What went wrong, in words that say what to do about it where that is known.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// No Rust toolchain: `rustc` could not be asked where it is.
    NoRust(String),
    /// The toolchain is there, but not this part of it. `install` is the command that adds it.
    Missing { path: PathBuf, install: String },
    /// A target that this crate does not know, or knows only as far as object files.
    Target(String),
    /// A tool ran and refused. `stderr` is all that it said.
    Tool { tool: &'static str, stderr: String },
    /// A file or a process.
    Io { what: String, source: io::Error },
}

impl Error {
    pub(crate) fn io(what: impl Into<String>, source: io::Error) -> Error {
        Error::Io { what: what.into(), source }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NoRust(why) => write!(f, "no Rust toolchain found: {why}"),
            Error::Missing { path, install } => {
                write!(f, "{} is missing. To add it: {install}", path.display())
            }
            Error::Target(why) => f.write_str(why),
            Error::Tool { tool, stderr } => write!(f, "{tool} failed:\n{}", stderr.trim_end()),
            Error::Io { what, source } => write!(f, "{what}: {source}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

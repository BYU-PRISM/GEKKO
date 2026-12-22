//! Errors returned by this crate.

use std::fmt;
use std::io;
use std::path::PathBuf;

/// Every way a GEKKO call can fail.
#[derive(Debug)]
pub enum GekkoError {
    /// APMonitor reported an error. Holds the output from `@error` on.
    Apm(String),
    /// No `apm` executable was found. Holds the places that were searched.
    ApmNotFound(Vec<PathBuf>),
    /// The run took longer than `options.max_time` seconds.
    Timeout(f64),
    /// The APMonitor server could not be reached or answered with an error.
    Remote(String),
    /// The model or its data is not valid.
    Model(String),
    /// The request is not available in this build or for this run.
    Unsupported(String),
    /// A file could not be read or written.
    Io(io::Error),
    /// A file from APMonitor could not be read as expected.
    Parse(String),
}

impl fmt::Display for GekkoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GekkoError::Apm(text) => write!(f, "{}", text.trim_end()),
            GekkoError::ApmNotFound(searched) => {
                write!(
                    f,
                    "apm executable not found. Set GEKKO_APM_EXE to its path or call set_apm_exe()."
                )?;
                for path in searched {
                    write!(f, "\n  searched: {}", path.display())?;
                }
                Ok(())
            }
            GekkoError::Timeout(seconds) => write!(f, "Time Limit Exceeded: {}", crate::num::float_repr(*seconds)),
            GekkoError::Remote(text) => write!(f, "{text}"),
            GekkoError::Model(text) => write!(f, "{text}"),
            GekkoError::Unsupported(text) => write!(f, "{text}"),
            GekkoError::Io(err) => write!(f, "{err}"),
            GekkoError::Parse(text) => write!(f, "{text}"),
        }
    }
}

impl std::error::Error for GekkoError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            GekkoError::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<io::Error> for GekkoError {
    fn from(err: io::Error) -> GekkoError {
        GekkoError::Io(err)
    }
}

/// Result type of this crate.
pub type Result<T> = std::result::Result<T, GekkoError>;

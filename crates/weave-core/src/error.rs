//! Error type used across Weave. No panics on malformed input: every failure
//! path returns an [`Error`] with a stable kind and a human-readable message.

use crate::node::NodeId;
use std::fmt;

/// Stable error categories. These are part of the JSON API contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ErrorKind {
    /// A documented resource limit was exceeded.
    Limit,
    /// A value failed validation (wrong type, non-finite float, bad encoding).
    InvalidValue,
    /// A node or label does not exist.
    NotFound,
    /// A label or id already exists.
    Duplicate,
    /// The operation would create a dependency cycle.
    Cycle,
    /// A recipe could not be evaluated.
    Eval,
    /// The transaction was invalid as a whole.
    Transaction,
    /// A requested operation is not supported.
    Unsupported,
    /// On-disk data failed integrity validation.
    Corrupt,
    /// An I/O operation failed.
    Io,
}

impl ErrorKind {
    /// Lowercase identifier used in API responses and documentation.
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorKind::Limit => "limit",
            ErrorKind::InvalidValue => "invalid_value",
            ErrorKind::NotFound => "not_found",
            ErrorKind::Duplicate => "duplicate",
            ErrorKind::Cycle => "cycle",
            ErrorKind::Eval => "eval",
            ErrorKind::Transaction => "transaction",
            ErrorKind::Unsupported => "unsupported",
            ErrorKind::Corrupt => "corrupt",
            ErrorKind::Io => "io",
        }
    }
}

/// A Weave error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    kind: ErrorKind,
    message: String,
    node: Option<NodeId>,
    path: Vec<NodeId>,
}

impl Error {
    /// Create a new error.
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        let mut message = message.into();
        if message.len() > 2048 {
            message.truncate(2048);
        }
        Self {
            kind,
            message,
            node: None,
            path: Vec::new(),
        }
    }

    /// Attach the node responsible for the failure.
    pub fn at(mut self, node: NodeId) -> Self {
        self.node = Some(node);
        self
    }

    /// Attach a dependency path (e.g. the nodes of a cycle).
    pub fn with_path(mut self, path: Vec<NodeId>) -> Self {
        let mut bounded = path;
        if bounded.len() > crate::limits::MAX_NODES {
            bounded.truncate(crate::limits::MAX_NODES);
        }
        self.path = bounded;
        self
    }

    /// Error category.
    pub fn kind(&self) -> ErrorKind {
        self.kind
    }

    /// Human-readable detail.
    pub fn message(&self) -> &str {
        &self.message
    }

    /// Node associated with the error, if any.
    pub fn node(&self) -> Option<NodeId> {
        self.node
    }

    /// Dependency path associated with the error, if any.
    pub fn path(&self) -> &[NodeId] {
        &self.path
    }

    /// Add context to the front of the message.
    pub fn context(mut self, prefix: &str) -> Self {
        if self.message.len() + prefix.len() < 2000 {
            self.message = format!("{prefix}: {}", self.message);
        }
        self
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.kind.as_str(), self.message)?;
        if let Some(node) = self.node {
            write!(f, " (node {})", node.get())?;
        }
        if !self.path.is_empty() {
            let rendered: Vec<String> = self.path.iter().map(|id| id.get().to_string()).collect();
            write!(f, " [{}]", rendered.join(" -> "))?;
        }
        Ok(())
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(value: std::io::Error) -> Self {
        Error::new(ErrorKind::Io, value.to_string())
    }
}

/// Convenient result alias.
pub type Result<T> = std::result::Result<T, Error>;

/// Construct an [`ErrorKind::Limit`] error.
pub fn limit(what: &str, max: usize) -> Error {
    Error::new(
        ErrorKind::Limit,
        format!("{what} exceeds the limit of {max}"),
    )
}

/// Construct an [`ErrorKind::InvalidValue`] error.
pub fn invalid(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidValue, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_includes_kind_and_message() {
        let err = Error::new(ErrorKind::Eval, "bad input").at(NodeId::from_raw(7));
        assert_eq!(err.kind(), ErrorKind::Eval);
        assert_eq!(err.node(), Some(NodeId::from_raw(7)));
        assert!(err.to_string().contains("eval: bad input"));
        assert!(err.to_string().contains("node 7"));
    }

    #[test]
    fn long_messages_are_truncated() {
        let err = Error::new(ErrorKind::Io, "x".repeat(9000));
        assert!(err.message().len() <= 2048);
    }

    #[test]
    fn io_errors_convert() {
        let io = std::io::Error::new(std::io::ErrorKind::Other, "disk");
        let err: Error = io.into();
        assert_eq!(err.kind(), ErrorKind::Io);
    }
}

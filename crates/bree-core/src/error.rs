use std::fmt;

use serde::{Deserialize, Serialize};

/// Why an evaluation produced no decision. The same codes appear in the Rust
/// API, `bree run`, the HTTP API and every client.
///
/// A decision such as `{ "eligible": false }` is not an error: it is a
/// successful evaluation whose answer is no.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// The request itself is malformed: not JSON, or not an object where one is needed.
    InvalidRequest,
    /// No rule with that name is loaded.
    RuleNotFound,
    /// The caller was compiled against different `Input` or `Output` types
    /// than the loaded rule declares.
    TypesMismatch,
    /// The input does not match the rule's `Input` type, or the rule called
    /// `invalid(field, message)`.
    InvalidInput,
    /// The rule returned something its `Output` type does not allow.
    InvalidOutput,
    /// The rule raised an error.
    RuleError,
    /// The rule ran past its step or time limit.
    ExecutionLimitExceeded,
    /// The rule tried to allocate past its memory limit.
    MemoryLimitExceeded,
}

impl ErrorCode {
    pub const ALL: [ErrorCode; 8] = [
        ErrorCode::InvalidRequest,
        ErrorCode::RuleNotFound,
        ErrorCode::TypesMismatch,
        ErrorCode::InvalidInput,
        ErrorCode::InvalidOutput,
        ErrorCode::RuleError,
        ErrorCode::ExecutionLimitExceeded,
        ErrorCode::MemoryLimitExceeded,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            ErrorCode::InvalidRequest => "invalid_request",
            ErrorCode::RuleNotFound => "rule_not_found",
            ErrorCode::TypesMismatch => "types_mismatch",
            ErrorCode::InvalidInput => "invalid_input",
            ErrorCode::InvalidOutput => "invalid_output",
            ErrorCode::RuleError => "rule_error",
            ErrorCode::ExecutionLimitExceeded => "execution_limit_exceeded",
            ErrorCode::MemoryLimitExceeded => "memory_limit_exceeded",
        }
    }

    pub fn parse(s: &str) -> Option<ErrorCode> {
        ErrorCode::ALL.into_iter().find(|c| c.as_str() == s)
    }

    /// The HTTP status `bree serve` answers with. 4xx means the caller sent
    /// something wrong; 5xx means the rule failed.
    pub fn http_status(self) -> u16 {
        match self {
            ErrorCode::InvalidRequest => 400,
            ErrorCode::RuleNotFound => 404,
            ErrorCode::TypesMismatch => 409,
            ErrorCode::InvalidInput => 422,
            ErrorCode::InvalidOutput
            | ErrorCode::RuleError
            | ErrorCode::ExecutionLimitExceeded
            | ErrorCode::MemoryLimitExceeded => 500,
        }
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One thing wrong with an input or output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Violation {
    /// The field, as a dotted path such as `service_limits.0.max_weight_grams`
    /// (array positions count from 0). Empty for the value as a whole.
    pub field: String,
    pub message: String,
}

impl fmt::Display for Violation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.field.is_empty() {
            f.write_str(&self.message)
        } else {
            write!(f, "{}: {}", self.field, self.message)
        }
    }
}

/// An evaluation that produced no decision.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, thiserror::Error)]
#[error("{code}: {message}")]
pub struct EvalError {
    pub code: ErrorCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub violations: Vec<Violation>,
}

impl EvalError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        EvalError {
            code,
            message: message.into(),
            violations: Vec::new(),
        }
    }

    pub fn with_violations(
        code: ErrorCode,
        message: impl Into<String>,
        violations: Vec<Violation>,
    ) -> Self {
        EvalError {
            code,
            message: message.into(),
            violations,
        }
    }
}

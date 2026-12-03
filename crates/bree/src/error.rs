use serde::{Deserialize, Serialize};

use crate::schema::Violation;

/// Why an evaluation produced no decision. The same codes appear in the Rust
/// API, `bree run`, the HTTP API and every client.
///
/// A decision such as `{ "eligible": false }` is not an error: it is a
/// successful evaluation whose answer is no.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// The request itself is malformed (not JSON, no `input`, bad parameters).
    InvalidRequest,
    /// The input does not satisfy the policy's input contract.
    InvalidInput,
    /// No policy with that name is loaded.
    PolicyNotFound,
    /// The requested revision does not exist.
    RevisionNotFound,
    /// The caller pinned a contract version the evaluated revision does not implement.
    ContractMismatch,
    /// The policy returned something its output contract does not allow.
    InvalidOutput,
    /// The policy raised an error or did not return a function's result.
    PolicyError,
    /// The policy ran past its step or time limit.
    ExecutionLimitExceeded,
    /// The policy tried to allocate past its memory limit.
    MemoryLimitExceeded,
}

impl ErrorCode {
    pub const ALL: [ErrorCode; 9] = [
        ErrorCode::InvalidRequest,
        ErrorCode::InvalidInput,
        ErrorCode::PolicyNotFound,
        ErrorCode::RevisionNotFound,
        ErrorCode::ContractMismatch,
        ErrorCode::InvalidOutput,
        ErrorCode::PolicyError,
        ErrorCode::ExecutionLimitExceeded,
        ErrorCode::MemoryLimitExceeded,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            ErrorCode::InvalidRequest => "invalid_request",
            ErrorCode::InvalidInput => "invalid_input",
            ErrorCode::PolicyNotFound => "policy_not_found",
            ErrorCode::RevisionNotFound => "revision_not_found",
            ErrorCode::ContractMismatch => "contract_mismatch",
            ErrorCode::InvalidOutput => "invalid_output",
            ErrorCode::PolicyError => "policy_error",
            ErrorCode::ExecutionLimitExceeded => "execution_limit_exceeded",
            ErrorCode::MemoryLimitExceeded => "memory_limit_exceeded",
        }
    }

    /// The HTTP status the server answers with. 4xx means the caller sent
    /// something wrong; 5xx means the policy failed.
    pub fn http_status(self) -> u16 {
        match self {
            ErrorCode::InvalidRequest => 400,
            ErrorCode::PolicyNotFound | ErrorCode::RevisionNotFound => 404,
            ErrorCode::ContractMismatch => 409,
            ErrorCode::InvalidInput => 422,
            ErrorCode::InvalidOutput
            | ErrorCode::PolicyError
            | ErrorCode::ExecutionLimitExceeded
            | ErrorCode::MemoryLimitExceeded => 500,
        }
    }
}

impl std::fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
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
        EvalError { code, message: message.into(), violations: Vec::new() }
    }

    pub fn with_violations(code: ErrorCode, message: impl Into<String>, violations: Vec<Violation>) -> Self {
        EvalError { code, message: message.into(), violations }
    }
}

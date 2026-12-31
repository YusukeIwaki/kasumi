//! WebDriver BiDi error codes (https://w3c.github.io/webdriver-bidi/#errors).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCode {
    InvalidArgument,
    InvalidSelector,
    InvalidSessionId,
    MoveTargetOutOfBounds,
    NoSuchFrame,
    NoSuchHandle,
    NoSuchHistoryEntry,
    NoSuchNode,
    NoSuchUserContext,
    SessionNotCreated,
    UnableToCaptureScreen,
    UnknownCommand,
    UnableToSetCookie,
    UnknownError,
    UnsupportedOperation,
}

impl ErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorCode::InvalidArgument => "invalid argument",
            ErrorCode::InvalidSelector => "invalid selector",
            ErrorCode::InvalidSessionId => "invalid session id",
            ErrorCode::MoveTargetOutOfBounds => "move target out of bounds",
            ErrorCode::NoSuchFrame => "no such frame",
            ErrorCode::NoSuchHandle => "no such handle",
            ErrorCode::NoSuchHistoryEntry => "no such history entry",
            ErrorCode::NoSuchNode => "no such node",
            ErrorCode::NoSuchUserContext => "no such user context",
            ErrorCode::SessionNotCreated => "session not created",
            ErrorCode::UnableToCaptureScreen => "unable to capture screen",
            ErrorCode::UnknownCommand => "unknown command",
            ErrorCode::UnableToSetCookie => "unable to set cookie",
            ErrorCode::UnknownError => "unknown error",
            ErrorCode::UnsupportedOperation => "unsupported operation",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct BidiError {
    pub code: ErrorCode,
    pub message: String,
}

impl BidiError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        BidiError { code, message: message.into() }
    }

    pub fn invalid_argument(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidArgument, message)
    }
}

impl From<kasumi_engine::EngineError> for BidiError {
    fn from(error: kasumi_engine::EngineError) -> Self {
        let code = match error {
            kasumi_engine::EngineError::NoSuchContext(_) => ErrorCode::NoSuchFrame,
            kasumi_engine::EngineError::InvalidUrl(_) => ErrorCode::InvalidArgument,
            kasumi_engine::EngineError::DocumentUnloaded => ErrorCode::UnknownError,
            kasumi_engine::EngineError::NoSuchNode(_) => ErrorCode::NoSuchNode,
            kasumi_engine::EngineError::CookieRefused(_) => ErrorCode::UnableToSetCookie,
            kasumi_engine::EngineError::NoSuchHistoryEntry(_) => ErrorCode::NoSuchHistoryEntry,
            kasumi_engine::EngineError::OutOfBounds => ErrorCode::MoveTargetOutOfBounds,
            kasumi_engine::EngineError::NothingToCapture => ErrorCode::UnableToCaptureScreen,
            kasumi_engine::EngineError::NavigationFailed(_)
            | kasumi_engine::EngineError::NavigationAborted
            | kasumi_engine::EngineError::Stopped => ErrorCode::UnknownError,
        };
        BidiError::new(code, error.to_string())
    }
}

pub type CommandResult = Result<serde_json::Value, BidiError>;

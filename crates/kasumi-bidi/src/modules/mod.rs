//! One file per BiDi module. Each exposes `dispatch(session, command, params)`
//! where `command` is the part of the method name after the module prefix.

pub mod browser;
pub mod browsing_context;
pub mod input;
pub mod kasumi_accessibility;
pub mod kasumi_agent;
pub mod script;
pub mod session;
pub mod storage;

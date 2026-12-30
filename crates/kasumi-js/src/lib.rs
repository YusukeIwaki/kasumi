//! Safe wrapper around JavaScriptCore.
//!
//! This is the only crate in the workspace that may contain `unsafe`. Nothing
//! JavaScriptCore-specific (raw pointers, `JSValueRef`, ...) leaks out of it, so
//! the JS engine stays replaceable.

mod ffi;

use std::ptr;

/// A JavaScript value copied out of the engine.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Undefined,
    Null,
    Boolean(bool),
    Number(f64),
    String(String),
    /// Anything that is not a primitive above. Carries its `String(value)` form
    /// until object handles are implemented.
    Other(String),
}

/// An exception thrown by a script.
#[derive(Debug, Clone, PartialEq)]
pub struct Exception {
    /// `String(exception)`, e.g. `"ReferenceError: Can't find variable: x"`.
    pub text: String,
}

/// One JavaScript global context (one realm).
///
/// Not `Send`: a context lives on the thread that created it.
pub struct Context {
    raw: ffi::JSGlobalContextRef,
}

impl Context {
    pub fn new() -> Self {
        // SAFETY: a null class asks JSC for a default global object.
        let raw = unsafe { ffi::JSGlobalContextCreate(ptr::null_mut()) };
        assert!(!raw.is_null(), "JSGlobalContextCreate failed");
        Context { raw }
    }

    /// Evaluates `source` as a classic script and returns its completion value.
    pub fn evaluate(&mut self, source: &str) -> Result<Value, Exception> {
        let script = JsString::new(source);
        let mut exception: ffi::JSValueRef = ptr::null();
        // SAFETY: `self.raw` and `script` are valid for the duration of the call.
        let result = unsafe {
            ffi::JSEvaluateScript(
                self.raw,
                script.raw,
                ptr::null_mut(),
                ptr::null_mut(),
                1,
                &mut exception,
            )
        };
        if result.is_null() {
            return Err(Exception {
                text: self.stringify(exception),
            });
        }
        Ok(self.copy_out(result))
    }

    fn copy_out(&self, value: ffi::JSValueRef) -> Value {
        // SAFETY: `value` was just produced by this context and is still reachable
        // from the C stack, which JSC scans conservatively.
        unsafe {
            match ffi::JSValueGetType(self.raw, value) {
                ffi::kJSTypeUndefined => Value::Undefined,
                ffi::kJSTypeNull => Value::Null,
                ffi::kJSTypeBoolean => Value::Boolean(ffi::JSValueToBoolean(self.raw, value)),
                ffi::kJSTypeNumber => {
                    Value::Number(ffi::JSValueToNumber(self.raw, value, ptr::null_mut()))
                }
                ffi::kJSTypeString => Value::String(self.stringify(value)),
                _ => Value::Other(self.stringify(value)),
            }
        }
    }

    fn stringify(&self, value: ffi::JSValueRef) -> String {
        if value.is_null() {
            return String::new();
        }
        // SAFETY: `value` belongs to this context. A null result means the
        // conversion itself threw (e.g. a Symbol), which we report as empty.
        let string = unsafe { ffi::JSValueToStringCopy(self.raw, value, ptr::null_mut()) };
        if string.is_null() {
            return String::new();
        }
        JsString { raw: string }.to_string()
    }
}

impl Default for Context {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        // SAFETY: `raw` was created by `JSGlobalContextCreate` and is released once.
        unsafe { ffi::JSGlobalContextRelease(self.raw) }
    }
}

/// Owned `JSStringRef`.
struct JsString {
    raw: ffi::JSStringRef,
}

impl JsString {
    fn new(text: &str) -> Self {
        let utf16: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: JSC copies `utf16` before returning.
        let raw = unsafe { ffi::JSStringCreateWithCharacters(utf16.as_ptr(), utf16.len()) };
        JsString { raw }
    }
}

impl std::fmt::Display for JsString {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // SAFETY: the buffer is as large as JSC says the string can need, and the
        // returned length includes the trailing NUL.
        let bytes = unsafe {
            let capacity = ffi::JSStringGetMaximumUTF8CStringSize(self.raw);
            let mut buffer = vec![0u8; capacity];
            let written =
                ffi::JSStringGetUTF8CString(self.raw, buffer.as_mut_ptr().cast(), capacity);
            buffer.truncate(written.saturating_sub(1));
            buffer
        };
        f.write_str(&String::from_utf8_lossy(&bytes))
    }
}

impl Drop for JsString {
    fn drop(&mut self) {
        // SAFETY: `raw` is an owned reference.
        unsafe { ffi::JSStringRelease(self.raw) }
    }
}

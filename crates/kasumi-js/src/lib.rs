//! Safe wrapper around JavaScriptCore.
//!
//! This is the only crate in the workspace that may contain `unsafe`. Nothing
//! JavaScriptCore-specific (raw pointers, `JSValueRef`, ...) leaks out of it, so
//! the JS engine stays replaceable.

mod ffi;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ptr;

/// A function the embedder exposes to scripts: receives the arguments of a
/// call, returns its result or the message of an exception to throw.
pub type HostFunction = Box<dyn FnMut(&[Value]) -> Result<Returned, String>>;

thread_local! {
    /// The scripts of `evaluate_shared`, by the address of their text.
    static SHARED_SCRIPTS: RefCell<HashMap<usize, ffi::JSScriptRef>> = RefCell::new(HashMap::new());

    /// Host functions by the address of the global context they belong to.
    static HOST_FUNCTIONS: RefCell<HashMap<usize, HostFunction>> = RefCell::new(HashMap::new());

    /// The context group (JSC's VM: heap, compiled code, garbage collector)
    /// shared by every context created on this thread. Sharing it makes a
    /// context cost a global object instead of a whole VM. It lives as long as
    /// the thread.
    /// Contexts alive on this thread, and contexts released since the last collection.
    static COUNTS: Cell<(usize, usize)> = const { Cell::new((0, 0)) };

    static GROUP: ffi::JSContextGroupRef = {
        // SAFETY: creating a context group has no preconditions.
        unsafe { ffi::JSContextGroupCreate() }
    };
}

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

/// What a host function answers with.
pub enum Returned {
    Value(Value),
    /// The global object of a context of this thread.
    Global(Global),
    /// Evaluate a static script in the caller's realm and return its value
    /// directly, so a lazy factory need not cross the primitive value bridge.
    Shared(&'static str),
}

impl From<Value> for Returned {
    fn from(value: Value) -> Self {
        Returned::Value(value)
    }
}

/// The global object of a context, which a host function of another context
/// of the thread may hand to its scripts: the contexts of a thread share a
/// heap, so objects can cross between them. The handle keeps the context
/// alive, so what it names stays valid however long it is kept.
pub struct Global {
    raw: ffi::JSGlobalContextRef,
}

impl Clone for Global {
    fn clone(&self) -> Self {
        // SAFETY: `raw` is a live context: this handle retains it.
        Global { raw: unsafe { ffi::JSGlobalContextRetain(self.raw) } }
    }
}

impl Drop for Global {
    fn drop(&mut self) {
        // SAFETY: balances the retain that made this handle.
        unsafe { ffi::JSGlobalContextRelease(self.raw) }
    }
}

impl PartialEq for Global {
    fn eq(&self, other: &Self) -> bool {
        self.raw == other.raw
    }
}

impl std::fmt::Debug for Global {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Global({:p})", self.raw)
    }
}

/// An exception thrown by a script.
#[derive(Debug, Clone, PartialEq)]
pub struct Exception {
    /// `String(exception)`, e.g. `"ReferenceError: Can't find variable: x"`.
    pub text: String,
}

/// One JavaScript global context (one realm).
///
/// Not `Send`: a context lives on the thread that created it, and shares that
/// thread's VM with the other contexts created there. Contexts do not see each
/// other's objects, unless a host function hands one the [`Global`] of another.
pub struct Context {
    raw: ffi::JSGlobalContextRef,
    /// The functions `call_helper` has compiled, by the address of their
    /// source. Protected from collection until the context is dropped.
    helpers: HashMap<usize, ffi::JSObjectRef>,
}

impl Context {
    pub fn new() -> Self {
        // An explicit class gives the global a prototype of its own, on which
        // the prelude can expose named properties without changing Object.prototype.
        // SAFETY: JSC owns the definition and retains the class for the context.
        let raw = GROUP.with(|group| unsafe {
            let class = ffi::JSClassCreate(&raw const ffi::kJSClassDefinitionEmpty);
            let context = ffi::JSGlobalContextCreateInGroup(*group, class);
            ffi::JSClassRelease(class);
            context
        });
        assert!(!raw.is_null(), "JSGlobalContextCreateInGroup failed");
        COUNTS.with(|counts| counts.set((counts.get().0 + 1, counts.get().1)));
        Context { raw, helpers: HashMap::new() }
    }

    /// A handle to the global object, for a host function of another context
    /// to answer with.
    pub fn global(&self) -> Global {
        // SAFETY: `raw` is a live context.
        Global { raw: unsafe { ffi::JSGlobalContextRetain(self.raw) } }
    }

    /// Installs `function` as the global function `name`. A context has at most
    /// one host function; scripts build their APIs on top of it.
    ///
    /// The function must not evaluate script in this context while it runs.
    pub fn set_host_function(&mut self, name: &str, function: HostFunction) {
        HOST_FUNCTIONS.with(|functions| functions.borrow_mut().insert(self.raw as usize, function));
        let name = JsString::new(name);
        // SAFETY: `self.raw` and `name` are valid; the callback has the signature JSC expects.
        unsafe {
            let object =
                ffi::JSObjectMakeFunctionWithCallback(self.raw, name.raw, call_host_function);
            let global = ffi::JSContextGetGlobalObject(self.raw);
            ffi::JSObjectSetProperty(self.raw, global, name.raw, object, 0, ptr::null_mut());
        }
    }

    /// Evaluates `source` as a classic script and returns its completion value.
    pub fn evaluate(&mut self, source: &str) -> Result<Value, Exception> {
        self.evaluate_at(source, None, 1)
    }

    /// Evaluate a classic script with its source location for JSC stack frames.
    pub fn evaluate_at(
        &mut self,
        source: &str,
        url: Option<&str>,
        line: i32,
    ) -> Result<Value, Exception> {
        match self.run(source, url, line) {
            // SAFETY: `result` was just produced by this context and is still
            // reachable from the C stack, which JSC scans conservatively.
            Ok(result) => Ok(unsafe { copy_out(self.raw, result) }),
            Err(thrown) => Err(Exception { text: self.stringify(thrown) }),
        }
    }

    /// Evaluates a classic script like [`Context::evaluate_at`], and gives
    /// what it throws to a function inside this context: the exception is an
    /// object there, with its stack. `reporter` is a script whose completion
    /// value is that function, as for [`Context::call_helper`].
    pub fn evaluate_reporting(
        &mut self,
        source: &str,
        url: Option<&str>,
        line: i32,
        reporter: &'static str,
    ) -> Result<(), Exception> {
        let Err(thrown) = self.run(source, url, line) else { return Ok(()) };
        let function = self.helper(reporter)?;
        let mut exception: ffi::JSValueRef = ptr::null();
        // SAFETY: `function` is a function of this context and `thrown` a
        // live value of it, which the C stack refers to.
        let result = unsafe {
            ffi::JSObjectCallAsFunction(
                self.raw,
                function,
                ptr::null_mut(),
                1,
                &thrown,
                &mut exception,
            )
        };
        if result.is_null() {
            return Err(Exception { text: self.stringify(exception) });
        }
        Ok(())
    }

    /// Calls a function of the embedder's inside this context, where it can
    /// work with values that cannot leave: objects, and what a script produced.
    ///
    /// `helper` is a script whose completion value is the function. It is
    /// evaluated once per context, so the function can keep state. The
    /// function receives `arguments` and, when `script` is given, two more:
    /// the completion value of that classic script, or what it threw, and
    /// whether it threw.
    pub fn call_helper(
        &mut self,
        helper: &'static str,
        arguments: &[Value],
        script: Option<&str>,
    ) -> Result<Value, Exception> {
        // Values are only safe from collection while the C stack refers to
        // them, so they go in an array here and not in a `Vec`.
        const MOST: usize = 6;
        assert!(arguments.len() + 2 <= MOST, "too many arguments for a helper");
        let function = self.helper(helper)?;
        let mut values: [ffi::JSValueRef; MOST] = [ptr::null(); MOST];
        let mut count = 0;
        for argument in arguments {
            // SAFETY: `self.raw` is a live context.
            values[count] = unsafe { copy_in(self.raw, argument) };
            count += 1;
        }
        if let Some(script) = script {
            let (value, threw) = match self.run(script, None, 1) {
                Ok(value) => (value, false),
                Err(thrown) => (thrown, true),
            };
            values[count] = value;
            // SAFETY: `self.raw` is a live context.
            values[count + 1] = unsafe { ffi::JSValueMakeBoolean(self.raw, threw) };
            count += 2;
        }
        let mut exception: ffi::JSValueRef = ptr::null();
        // SAFETY: `function` is a function of this context, and `values`
        // holds `count` live values of it.
        let result = unsafe {
            ffi::JSObjectCallAsFunction(
                self.raw,
                function,
                ptr::null_mut(),
                count,
                values.as_ptr(),
                &mut exception,
            )
        };
        if result.is_null() {
            return Err(Exception { text: self.stringify(exception) });
        }
        // SAFETY: `result` was just produced by this context.
        Ok(unsafe { copy_out(self.raw, result) })
    }

    /// The function `source` evaluates to, compiled on first use.
    fn helper(&mut self, source: &'static str) -> Result<ffi::JSObjectRef, Exception> {
        let key = source.as_ptr() as usize;
        if let Some(function) = self.helpers.get(&key) {
            return Ok(*function);
        }
        // Every context that uses the helper evaluates the same text.
        let value = self.run_shared(source)?;
        // SAFETY: `value` is a live value of this context; a null exception
        // pointer is allowed. The function is protected for as long as it is
        // in `helpers`.
        let function = unsafe {
            let object = ffi::JSValueToObject(self.raw, value, ptr::null_mut());
            if object.is_null() || !ffi::JSObjectIsFunction(self.raw, object) {
                return Err(Exception { text: "the helper is not a function".into() });
            }
            ffi::JSValueProtect(self.raw, object);
            object
        };
        self.helpers.insert(key, function);
        Ok(function)
    }

    /// Evaluates a script that every context of this thread evaluates, such
    /// as the one that sets a context up. It is parsed once, and the contexts
    /// share its source text instead of each keeping a copy.
    pub fn evaluate_shared(&mut self, source: &'static str) -> Result<Value, Exception> {
        let result = self.run_shared(source)?;
        // SAFETY: as in `evaluate`.
        Ok(unsafe { copy_out(self.raw, result) })
    }

    fn run_shared(&mut self, source: &'static str) -> Result<ffi::JSValueRef, Exception> {
        let script = shared_script(source)?;
        let mut exception: ffi::JSValueRef = ptr::null();
        // SAFETY: `script` belongs to this context's group; a null `this` means the global object.
        let result =
            unsafe { ffi::JSScriptEvaluate(self.raw, script, ptr::null(), &mut exception) };
        if result.is_null() {
            return Err(Exception { text: self.stringify(exception) });
        }
        Ok(result)
    }

    /// Evaluates a classic script. `Err` carries the value it threw.
    fn run(
        &mut self,
        source: &str,
        url: Option<&str>,
        line: i32,
    ) -> Result<ffi::JSValueRef, ffi::JSValueRef> {
        let script = JsString::new(source);
        let url = url.map(JsString::new);
        let mut exception: ffi::JSValueRef = ptr::null();
        // SAFETY: `self.raw` and `script` are valid for the duration of the call.
        let result = unsafe {
            ffi::JSEvaluateScript(
                self.raw,
                script.raw,
                ptr::null_mut(),
                url.as_ref().map_or(ptr::null_mut(), |s| s.raw),
                line,
                &mut exception,
            )
        };
        if result.is_null() { Err(exception) } else { Ok(result) }
    }

    fn stringify(&self, value: ffi::JSValueRef) -> String {
        // SAFETY: `value` is null or belongs to this context.
        unsafe { stringify(self.raw, value) }
    }
}

/// The compiled script belongs to the thread's context group. The result
/// of evaluating it (including any JS objects) belongs to the calling realm.
fn shared_script(source: &'static str) -> Result<ffi::JSScriptRef, Exception> {
    SHARED_SCRIPTS.with(|scripts| {
        let mut scripts = scripts.borrow_mut();
        if let Some(script) = scripts.get(&(source.as_ptr() as usize)) {
            return Ok(*script);
        }
        let text = JsString::new(source);
        let mut message: ffi::JSStringRef = ptr::null_mut();
        // SAFETY: the group and `text` are valid, a null URL is allowed, and
        // `message` is a valid out-pointer. The script is kept for as long
        // as the thread lives, like the group it belongs to.
        let script = GROUP.with(|group| unsafe {
            ffi::JSScriptCreateFromString(
                *group,
                ptr::null_mut(),
                1,
                text.raw,
                &mut message,
                ptr::null_mut(),
            )
        });
        if script.is_null() {
            // A script that does not parse comes with the reason.
            let text = if message.is_null() {
                "the script does not parse".to_owned()
            } else {
                JsString { raw: message }.to_string()
            };
            return Err(Exception { text });
        }
        scripts.insert(source.as_ptr() as usize, script);
        Ok(script)
    })
}

/// Copies a JS value into a [`Value`].
///
/// # Safety
/// `value` must be a live value of the context `ctx`.
unsafe fn copy_out(ctx: ffi::JSContextRef, value: ffi::JSValueRef) -> Value {
    unsafe {
        match ffi::JSValueGetType(ctx, value) {
            ffi::kJSTypeUndefined => Value::Undefined,
            ffi::kJSTypeNull => Value::Null,
            ffi::kJSTypeBoolean => Value::Boolean(ffi::JSValueToBoolean(ctx, value)),
            ffi::kJSTypeNumber => Value::Number(ffi::JSValueToNumber(ctx, value, ptr::null_mut())),
            ffi::kJSTypeString => Value::String(stringify(ctx, value)),
            _ => Value::Other(stringify(ctx, value)),
        }
    }
}

/// `String(value)`. Empty for null pointers and for values that cannot be converted.
///
/// # Safety
/// `value` must be null or a live value of the context `ctx`.
unsafe fn stringify(ctx: ffi::JSContextRef, value: ffi::JSValueRef) -> String {
    if value.is_null() {
        return String::new();
    }
    // A null result means the conversion itself threw (e.g. a Symbol).
    let string = unsafe { ffi::JSValueToStringCopy(ctx, value, ptr::null_mut()) };
    if string.is_null() {
        return String::new();
    }
    JsString { raw: string }.to_string()
}

/// Creates a JS value from a [`Value`]. `Other` becomes undefined.
///
/// # Safety
/// `ctx` must be a live context.
unsafe fn copy_in(ctx: ffi::JSContextRef, value: &Value) -> ffi::JSValueRef {
    unsafe {
        match value {
            Value::Undefined | Value::Other(_) => ffi::JSValueMakeUndefined(ctx),
            Value::Null => ffi::JSValueMakeNull(ctx),
            Value::Boolean(boolean) => ffi::JSValueMakeBoolean(ctx, *boolean),
            Value::Number(number) => ffi::JSValueMakeNumber(ctx, *number),
            Value::String(string) => ffi::JSValueMakeString(ctx, JsString::new(string).raw),
        }
    }
}

/// The JSC callback behind every host function.
unsafe extern "C" fn call_host_function(
    ctx: ffi::JSContextRef,
    _function: ffi::JSObjectRef,
    _this: ffi::JSObjectRef,
    argument_count: usize,
    arguments: *const ffi::JSValueRef,
    exception: *mut ffi::JSValueRef,
) -> ffi::JSValueRef {
    // SAFETY: JSC passes `argument_count` live values of `ctx`, and a valid
    // out-pointer for the exception.
    unsafe {
        let arguments: Vec<Value> =
            (0..argument_count).map(|i| copy_out(ctx, *arguments.add(i))).collect();
        let key = ffi::JSContextGetGlobalContext(ctx) as usize;
        // Taken out of the table while it runs, so that a nested call fails
        // cleanly instead of aliasing the closure.
        let function = HOST_FUNCTIONS.with(|functions| functions.borrow_mut().remove(&key));
        let result = match function {
            Some(mut function) => {
                let result = function(&arguments);
                HOST_FUNCTIONS.with(|functions| functions.borrow_mut().insert(key, function));
                result
            }
            None => Err("host function is not available".to_owned()),
        };
        match result {
            Ok(Returned::Value(value)) => copy_in(ctx, &value),
            Ok(Returned::Shared(source)) => match shared_script(source) {
                Ok(script) => {
                    // The callback's context belongs to this thread's group.
                    // Forward exceptions through JSC's callback out-pointer.
                    let value = ffi::JSScriptEvaluate(ctx, script, ptr::null(), exception);
                    if value.is_null() { ffi::JSValueMakeUndefined(ctx) } else { value }
                }
                Err(error) => {
                    *exception = copy_in(ctx, &Value::String(error.text));
                    ffi::JSValueMakeUndefined(ctx)
                }
            },
            // An object of the shared heap: valid in any context of the group.
            Ok(Returned::Global(global)) => {
                ffi::JSContextGetGlobalObject(global.raw) as ffi::JSValueRef
            }
            Err(message) => {
                *exception = copy_in(ctx, &Value::String(message));
                ffi::JSValueMakeUndefined(ctx)
            }
        }
    }
}

impl Default for Context {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        HOST_FUNCTIONS.with(|functions| functions.borrow_mut().remove(&(self.raw as usize)));
        // A released context is only garbage in the shared heap until the next
        // collection, and JSC's own timer-driven collections never run without a
        // run loop. Collect once enough contexts have been released that the
        // garbage is a fixed fraction of what is alive; collecting on every
        // release would cost a full pass over the heap each time.
        let collect = COUNTS.with(|counts| {
            let (live, released) = counts.get();
            let due = released + 1 >= live / 4 + 8;
            counts.set((live.saturating_sub(1), if due { 0 } else { released + 1 }));
            due
        });
        // SAFETY: `raw` was created by this type and is released once. The
        // collection runs while it is still valid. Each helper was protected once.
        unsafe {
            for function in self.helpers.values() {
                ffi::JSValueUnprotect(self.raw, *function);
            }
            if collect {
                ffi::JSSynchronousGarbageCollectForDebugging(self.raw);
            }
            ffi::JSGlobalContextRelease(self.raw);
        }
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

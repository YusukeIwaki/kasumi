//! Raw declarations for the subset of the JavaScriptCore C API that kasumi uses.
//! Add declarations here only when a safe wrapper in `lib.rs` needs them.

#![allow(non_camel_case_types, non_snake_case, non_upper_case_globals)]

use std::ffi::{c_char, c_int, c_uint, c_void};

pub type JSContextRef = *const c_void;
pub type JSGlobalContextRef = *mut c_void;
pub type JSContextGroupRef = *const c_void;
pub type JSClassRef = *mut c_void;
pub type JSStringRef = *mut c_void;
pub type JSValueRef = *const c_void;
pub type JSObjectRef = *mut c_void;
pub type JSScriptRef = *mut c_void;

pub const kJSTypeUndefined: c_uint = 0;
pub const kJSTypeNull: c_uint = 1;
pub const kJSTypeBoolean: c_uint = 2;
pub const kJSTypeNumber: c_uint = 3;
pub const kJSTypeString: c_uint = 4;

pub type JSObjectCallAsFunctionCallback = unsafe extern "C" fn(
    ctx: JSContextRef,
    function: JSObjectRef,
    thisObject: JSObjectRef,
    argumentCount: usize,
    arguments: *const JSValueRef,
    exception: *mut JSValueRef,
) -> JSValueRef;

unsafe extern "C" {
    // Only the address of the library's empty definition is used.
    pub static kJSClassDefinitionEmpty: c_void;
    pub fn JSClassCreate(definition: *const c_void) -> JSClassRef;
    pub fn JSClassRelease(class: JSClassRef);
    pub fn JSContextGetGlobalObject(ctx: JSContextRef) -> JSObjectRef;
    pub fn JSContextGetGlobalContext(ctx: JSContextRef) -> JSGlobalContextRef;
    pub fn JSObjectMakeFunctionWithCallback(
        ctx: JSContextRef,
        name: JSStringRef,
        callAsFunction: JSObjectCallAsFunctionCallback,
    ) -> JSObjectRef;
    pub fn JSObjectSetProperty(
        ctx: JSContextRef,
        object: JSObjectRef,
        propertyName: JSStringRef,
        value: JSValueRef,
        attributes: c_uint,
        exception: *mut JSValueRef,
    );
    pub fn JSValueMakeUndefined(ctx: JSContextRef) -> JSValueRef;
    pub fn JSValueMakeNull(ctx: JSContextRef) -> JSValueRef;
    pub fn JSValueMakeBoolean(ctx: JSContextRef, boolean: bool) -> JSValueRef;
    pub fn JSValueMakeNumber(ctx: JSContextRef, number: f64) -> JSValueRef;
    pub fn JSValueMakeString(ctx: JSContextRef, string: JSStringRef) -> JSValueRef;

    pub fn JSContextGroupCreate() -> JSContextGroupRef;
    /// Declared in JSBasePrivate.h. Unlike `JSGarbageCollect`, which only
    /// schedules a collection on a run loop that kasumi does not have, this
    /// collects before returning.
    pub fn JSSynchronousGarbageCollectForDebugging(ctx: JSContextRef);
    pub fn JSGlobalContextCreateInGroup(
        group: JSContextGroupRef,
        globalObjectClass: JSClassRef,
    ) -> JSGlobalContextRef;
    pub fn JSGlobalContextRelease(ctx: JSGlobalContextRef);
    pub fn JSGlobalContextRetain(ctx: JSGlobalContextRef) -> JSGlobalContextRef;

    pub fn JSStringCreateWithCharacters(chars: *const u16, numChars: usize) -> JSStringRef;
    pub fn JSStringRelease(string: JSStringRef);
    pub fn JSStringGetMaximumUTF8CStringSize(string: JSStringRef) -> usize;
    pub fn JSStringGetUTF8CString(
        string: JSStringRef,
        buffer: *mut c_char,
        bufferSize: usize,
    ) -> usize;

    pub fn JSEvaluateScript(
        ctx: JSContextRef,
        script: JSStringRef,
        thisObject: JSObjectRef,
        sourceURL: JSStringRef,
        startingLineNumber: c_int,
        exception: *mut JSValueRef,
    ) -> JSValueRef;

    pub fn JSValueProtect(ctx: JSContextRef, value: JSValueRef);
    pub fn JSValueUnprotect(ctx: JSContextRef, value: JSValueRef);
    pub fn JSValueToObject(
        ctx: JSContextRef,
        value: JSValueRef,
        exception: *mut JSValueRef,
    ) -> JSObjectRef;
    pub fn JSObjectIsFunction(ctx: JSContextRef, object: JSObjectRef) -> bool;
    pub fn JSObjectCallAsFunction(
        ctx: JSContextRef,
        object: JSObjectRef,
        thisObject: JSObjectRef,
        argumentCount: usize,
        arguments: *const JSValueRef,
        exception: *mut JSValueRef,
    ) -> JSValueRef;

    /// Declared in JSScriptRefPrivate.h. A script that is parsed once and can
    /// be evaluated in every context of its group. `JSEvaluateScript` copies
    /// the source text for each evaluation, and the context keeps that copy.
    pub fn JSScriptCreateFromString(
        contextGroup: JSContextGroupRef,
        url: JSStringRef,
        startingLineNumber: c_int,
        source: JSStringRef,
        errorMessage: *mut JSStringRef,
        errorLine: *mut c_int,
    ) -> JSScriptRef;
    pub fn JSScriptEvaluate(
        ctx: JSContextRef,
        script: JSScriptRef,
        thisValue: JSValueRef,
        exception: *mut JSValueRef,
    ) -> JSValueRef;

    pub fn JSValueGetType(ctx: JSContextRef, value: JSValueRef) -> c_uint;
    pub fn JSValueToBoolean(ctx: JSContextRef, value: JSValueRef) -> bool;
    pub fn JSValueToNumber(ctx: JSContextRef, value: JSValueRef, exception: *mut JSValueRef)
    -> f64;
    pub fn JSValueToStringCopy(
        ctx: JSContextRef,
        value: JSValueRef,
        exception: *mut JSValueRef,
    ) -> JSStringRef;
}

//! Moving strings across the C boundary.

use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char};
use std::sync::Mutex;

use crate::sys;

/// A C string for libobs. An embedded NUL (impossible in normal text) becomes a space rather
/// than an error.
pub fn cstring(s: &str) -> CString {
    CString::new(s.replace('\0', " ")).unwrap_or_default()
}

/// Copies a string owned by libobs. Null becomes an empty string; invalid UTF-8 is replaced.
///
/// # Safety
/// `ptr` is null or points to a NUL-terminated string that stays valid during the call.
pub unsafe fn to_string(ptr: *const c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    // SAFETY: non-null and NUL-terminated (caller's contract).
    unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned()
}

/// Copies and frees a string that libobs allocated with `bmalloc` (for example the result of
/// `obs_module_get_config_path`). Returns `None` for null.
///
/// # Safety
/// `ptr` is null or a `bmalloc`'d NUL-terminated string that the caller owns.
pub unsafe fn take_bstr(ptr: *mut c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    // SAFETY: valid string (caller's contract); freed exactly once, after the copy.
    unsafe {
        let text = to_string(ptr);
        sys::bfree(ptr.cast());
        Some(text)
    }
}

/// A C string that lives until the process ends, for callbacks whose result OBS keeps without
/// copying (`get_name`, `obs_module_name`). Each distinct text is stored once, and there are only
/// a handful of them (one per language at most), so the memory is bounded.
pub fn intern(text: String) -> &'static CStr {
    static TEXTS: Mutex<Option<HashMap<String, &'static CStr>>> = Mutex::new(None);
    let mut texts = TEXTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let texts = texts.get_or_insert_with(HashMap::new);
    if let Some(stored) = texts.get(&text) {
        return stored;
    }
    let stored: &'static CStr = Box::leak(cstring(&text).into_boxed_c_str());
    texts.insert(text, stored);
    stored
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interned_texts_are_stable_and_shared() {
        let a = intern("Stream Chat".to_string());
        let b = intern("Stream Chat".to_string());
        assert_eq!(a.as_ptr(), b.as_ptr());
        assert_eq!(a.to_str().unwrap(), "Stream Chat");
        assert_eq!(cstring("a\0b").to_str().unwrap(), "a b");
        assert_eq!(unsafe { to_string(std::ptr::null()) }, "");
    }
}

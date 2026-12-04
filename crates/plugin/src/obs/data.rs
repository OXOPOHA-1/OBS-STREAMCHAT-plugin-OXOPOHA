//! `obs_data_t` (settings objects) and `obs_data_array_t`.

use std::ptr::NonNull;

use super::text::{cstring, to_string};
use crate::sys;

/// One reference to a settings object.
pub struct Data(NonNull<sys::obs_data_t>);

// SAFETY: obs_data reference counting is atomic; this plugin never mutates one object from two
// threads at once.
unsafe impl Send for Data {}

impl Data {
    /// A new, empty object.
    pub fn new() -> Option<Data> {
        // SAFETY: no preconditions; the result carries one reference.
        unsafe { Data::from_raw(sys::obs_data_create()) }
    }

    /// Parses JSON; `None` if libobs rejects it.
    pub fn from_json(json: &str) -> Option<Data> {
        let json = cstring(json);
        // SAFETY: NUL-terminated input; the result carries one reference or is null.
        unsafe { Data::from_raw(sys::obs_data_create_from_json(json.as_ptr())) }
    }

    /// Takes over a reference the caller owns (for example from `obs_source_get_settings`).
    ///
    /// # Safety
    /// `ptr` is null or a valid `obs_data_t*` carrying a reference that is now ours.
    pub unsafe fn from_raw(ptr: *mut sys::obs_data_t) -> Option<Data> {
        NonNull::new(ptr).map(Data)
    }

    /// Adds a reference to an object that libobs lent to a callback.
    ///
    /// # Safety
    /// `ptr` is null or a valid `obs_data_t*` for the duration of the call.
    pub unsafe fn from_borrowed(ptr: *mut sys::obs_data_t) -> Option<Data> {
        let data = NonNull::new(ptr)?;
        // SAFETY: valid object (caller's contract).
        unsafe { sys::obs_data_addref(data.as_ptr()) };
        Some(Data(data))
    }

    pub fn as_ptr(&self) -> *mut sys::obs_data_t {
        self.0.as_ptr()
    }

    /// The string at `key`; empty when missing or not a string.
    pub fn string(&self, key: &str) -> String {
        let key = cstring(key);
        // SAFETY: valid object and key; the returned pointer is copied before anything else runs.
        unsafe { to_string(sys::obs_data_get_string(self.as_ptr(), key.as_ptr())) }
    }

    /// The integer at `key`; 0 when missing.
    pub fn int(&self, key: &str) -> i64 {
        let key = cstring(key);
        // SAFETY: valid object and key.
        unsafe { sys::obs_data_get_int(self.as_ptr(), key.as_ptr()) }
    }

    /// The boolean at `key` (or its default); false when missing.
    pub fn bool(&self, key: &str) -> bool {
        let key = cstring(key);
        // SAFETY: valid object and key.
        unsafe { sys::obs_data_get_bool(self.as_ptr(), key.as_ptr()) }
    }

    pub fn set_string(&self, key: &str, value: &str) {
        let (key, value) = (cstring(key), cstring(value));
        // SAFETY: valid object; libobs copies both strings.
        unsafe { sys::obs_data_set_string(self.as_ptr(), key.as_ptr(), value.as_ptr()) };
    }

    pub fn set_int(&self, key: &str, value: i64) {
        let key = cstring(key);
        // SAFETY: valid object; libobs copies the key.
        unsafe { sys::obs_data_set_int(self.as_ptr(), key.as_ptr(), value) };
    }

    pub fn set_default_string(&self, key: &str, value: &str) {
        let (key, value) = (cstring(key), cstring(value));
        // SAFETY: valid object; libobs copies both strings.
        unsafe { sys::obs_data_set_default_string(self.as_ptr(), key.as_ptr(), value.as_ptr()) };
    }

    pub fn set_default_bool(&self, key: &str, value: bool) {
        let key = cstring(key);
        // SAFETY: valid object; libobs copies the key.
        unsafe { sys::obs_data_set_default_bool(self.as_ptr(), key.as_ptr(), value) };
    }

    pub fn set_default_int(&self, key: &str, value: i64) {
        let key = cstring(key);
        // SAFETY: valid object; libobs copies the key.
        unsafe { sys::obs_data_set_default_int(self.as_ptr(), key.as_ptr(), value) };
    }

    /// Stores `array` at `key` (libobs adds its own reference).
    pub fn set_array(&self, key: &str, array: &DataArray) {
        let key = cstring(key);
        // SAFETY: valid object and array.
        unsafe { sys::obs_data_set_array(self.as_ptr(), key.as_ptr(), array.as_ptr()) };
    }

    /// The array at `key`, if there is one.
    pub fn array(&self, key: &str) -> Option<DataArray> {
        let key = cstring(key);
        // SAFETY: valid object; the result carries one reference or is null.
        unsafe { DataArray::from_raw(sys::obs_data_get_array(self.as_ptr(), key.as_ptr())) }
    }
}

impl Drop for Data {
    fn drop(&mut self) {
        // SAFETY: we own exactly one reference.
        unsafe { sys::obs_data_release(self.as_ptr()) };
    }
}

/// One reference to an array of settings objects.
pub struct DataArray(NonNull<sys::obs_data_array_t>);

impl DataArray {
    /// # Safety
    /// `ptr` is null or a valid `obs_data_array_t*` carrying a reference that is now ours.
    pub unsafe fn from_raw(ptr: *mut sys::obs_data_array_t) -> Option<DataArray> {
        NonNull::new(ptr).map(DataArray)
    }

    pub fn as_ptr(&self) -> *mut sys::obs_data_array_t {
        self.0.as_ptr()
    }
}

impl Drop for DataArray {
    fn drop(&mut self) {
        // SAFETY: we own exactly one reference.
        unsafe { sys::obs_data_array_release(self.as_ptr()) };
    }
}

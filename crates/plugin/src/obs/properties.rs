//! Property sheets (`obs_properties_t`): what OBS shows in a source's Properties window.

use std::ffi::c_void;
use std::ptr::NonNull;

use super::text::cstring;
use crate::sys;

/// How an information line is highlighted.
#[derive(Clone, Copy, Debug)]
pub enum InfoKind {
    Warning,
    Error,
}

/// A property sheet this plugin owns until it hands it to OBS with [`Properties::into_raw`].
pub struct Properties(NonNull<sys::obs_properties_t>);

impl Properties {
    pub fn new() -> Option<Properties> {
        // SAFETY: no preconditions.
        unsafe { Properties::from_raw(sys::obs_properties_create()) }
    }

    /// # Safety
    /// `ptr` is null or a property sheet the caller owns (for example from
    /// `obs_source_properties`).
    pub unsafe fn from_raw(ptr: *mut sys::obs_properties_t) -> Option<Properties> {
        NonNull::new(ptr).map(Properties)
    }

    /// Gives the sheet to OBS, which destroys it.
    pub fn into_raw(self) -> *mut sys::obs_properties_t {
        let ptr = self.0.as_ptr();
        std::mem::forget(self);
        ptr
    }

    fn ptr(&self) -> *mut sys::obs_properties_t {
        self.0.as_ptr()
    }

    /// A checkbox.
    pub fn add_bool(&self, name: &str, label: &str) {
        let (name, label) = (cstring(name), cstring(label));
        // SAFETY: valid sheet; libobs copies the strings.
        unsafe { sys::obs_properties_add_bool(self.ptr(), name.as_ptr(), label.as_ptr()) };
    }

    pub fn add_int(&self, name: &str, label: &str, min: i32, max: i32, step: i32) {
        let (name, label) = (cstring(name), cstring(label));
        // SAFETY: valid sheet; libobs copies the strings.
        unsafe { sys::obs_properties_add_int(self.ptr(), name.as_ptr(), label.as_ptr(), min, max, step) };
    }

    /// A slider with a number box, its value followed by `suffix` (" %").
    pub fn add_int_slider(&self, name: &str, label: &str, min: i32, max: i32, step: i32, suffix: &str) {
        let (name, label, suffix) = (cstring(name), cstring(label), cstring(suffix));
        // SAFETY: valid sheet; libobs copies the strings; the property belongs to the sheet.
        unsafe {
            let p = sys::obs_properties_add_int_slider(self.ptr(), name.as_ptr(), label.as_ptr(), min, max, step);
            if !p.is_null() {
                sys::obs_property_int_set_suffix(p, suffix.as_ptr());
            }
        }
    }

    /// A read-only, word-wrapped line of text.
    pub fn add_info(&self, name: &str, text: &str, kind: InfoKind) {
        let (name, text) = (cstring(name), cstring(text));
        let info_type = match kind {
            InfoKind::Warning => sys::OBS_TEXT_INFO_WARNING,
            InfoKind::Error => sys::OBS_TEXT_INFO_ERROR,
        };
        // SAFETY: valid sheet; libobs copies the strings; the property belongs to the sheet.
        unsafe {
            let p = sys::obs_properties_add_text(self.ptr(), name.as_ptr(), text.as_ptr(), sys::OBS_TEXT_INFO);
            if !p.is_null() {
                sys::obs_property_text_set_info_type(p, info_type);
                sys::obs_property_text_set_info_word_wrap(p, true);
            }
        }
    }

    /// A drop-down list of `(label, value)` items storing a string.
    pub fn add_string_list<'a>(&self, name: &str, label: &str, items: impl IntoIterator<Item = (&'a str, &'a str)>) {
        let (name, label) = (cstring(name), cstring(label));
        // SAFETY: valid sheet; libobs copies the strings; the property belongs to the sheet.
        unsafe {
            let p = sys::obs_properties_add_list(
                self.ptr(),
                name.as_ptr(),
                label.as_ptr(),
                sys::OBS_COMBO_TYPE_LIST,
                sys::OBS_COMBO_FORMAT_STRING,
            );
            if p.is_null() {
                return;
            }
            for (item_label, value) in items {
                let (item_label, value) = (cstring(item_label), cstring(value));
                sys::obs_property_list_add_string(p, item_label.as_ptr(), value.as_ptr());
            }
        }
    }

    /// A button. OBS passes the source's private data to `callback` as its third argument.
    pub fn add_button(&self, name: &str, text: &str, callback: sys::obs_property_clicked_t) {
        let (name, text) = (cstring(name), cstring(text));
        // SAFETY: valid sheet; libobs copies the strings; a null `priv` makes libobs pass the
        // source's data pointer instead.
        unsafe {
            sys::obs_properties_add_button2(self.ptr(), name.as_ptr(), text.as_ptr(), callback, std::ptr::null_mut())
        };
    }

    /// Presses the button `name` as if on behalf of the source `owner`; false if there is none.
    ///
    /// # Safety
    /// `owner` is the live `obs_source_t*` whose properties these are.
    pub unsafe fn click(&self, name: &str, owner: *mut sys::obs_source_t) -> bool {
        let name = cstring(name);
        // SAFETY: valid sheet; `owner` is valid (caller's contract).
        unsafe {
            let p = sys::obs_properties_get(self.ptr(), name.as_ptr());
            if p.is_null() {
                return false;
            }
            // The result only says whether the sheet wants a refresh.
            sys::obs_property_button_clicked(p, owner.cast::<c_void>());
            true
        }
    }
}

impl Drop for Properties {
    fn drop(&mut self) {
        // SAFETY: we own the sheet.
        unsafe { sys::obs_properties_destroy(self.ptr()) };
    }
}

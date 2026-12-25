//! The Properties window of a chat source. It stays small on purpose: how the chat looks is
//! edited in the style gallery inside the dock, and a source only picks a style by id.

use std::ffi::c_void;

use streamchat_core::t;

use crate::chat_source::ChatSource;
use crate::logging::guard;
use crate::obs::{InfoKind, Properties};
use crate::startup::Stage;
use crate::view::{KEY_HEIGHT, KEY_PARTS, KEY_RESIZE, KEY_STYLE, KEY_WIDTH, KEY_ZOOM, MAX_SIZE, MIN_SIZE, style_items};
use crate::{dock, state, sys};

/// Builds the sheet. `this` is `None` when OBS asks for the type's properties without a source.
pub fn build(this: Option<&ChatSource>) -> *mut sys::obs_properties_t {
    let Some(props) = Properties::new() else { return std::ptr::null_mut() };
    let Some(backend) = state::backend() else {
        // Built again when the start is over (`chat_source::engine_decided`).
        if state::startup().stage() == Stage::Failed {
            props.add_info("no_engine", &t!("Plugin.Prop.NoEngine"), InfoKind::Error);
        } else {
            props.add_info("starting", &t!("Plugin.Prop.Starting"), InfoKind::Note);
        }
        return props.into_raw();
    };
    let current = this.map(ChatSource::stored_style).unwrap_or_default();
    let follow = t!("Plugin.Prop.StyleFollow");
    let items = style_items(&backend.styles(), &current, &follow, |id| t!("Plugin.Prop.StyleMissing", id = id));
    props.add_string_list(KEY_STYLE, &t!("Plugin.Prop.Style"), items.iter().map(|(l, v)| (l.as_str(), v.as_str())));
    if this.is_some_and(ChatSource::misses_browser) {
        props.add_info("no_browser", &t!("Plugin.Prop.NoBrowser"), InfoKind::Warning);
    }
    let label = |p: &str| match p {
        "chat" => t!("Plugin.Prop.Parts.chat"),
        "cards" => t!("Plugin.Prop.Parts.cards"),
        _ => t!("Plugin.Prop.Parts.all"),
    };
    let parts: Vec<(String, &str)> = streamchat_core::PARTS.iter().map(|p| (label(p), *p)).collect();
    props.add_string_list(KEY_PARTS, &t!("Plugin.Prop.Parts"), parts.iter().map(|(l, v)| (l.as_str(), *v)));
    let zoom = |n: u32| i32::try_from(n).unwrap_or(100);
    props.add_int_slider(
        KEY_ZOOM,
        &t!("Plugin.Prop.TextSize"),
        zoom(streamchat_core::TEXT_ZOOM_MIN),
        zoom(streamchat_core::TEXT_ZOOM_MAX),
        5,
        " %",
    );
    let (min, max) = (i32::try_from(MIN_SIZE).unwrap_or(1), i32::try_from(MAX_SIZE).unwrap_or(i32::MAX));
    props.add_int(KEY_WIDTH, &t!("Plugin.Prop.Width"), min, max, 1);
    props.add_int(KEY_HEIGHT, &t!("Plugin.Prop.Height"), min, max, 1);
    props.add_bool(KEY_RESIZE, &t!("Plugin.Prop.Resize"));
    props.add_button("customize_styles", &t!("Plugin.Prop.Customize"), on_customize);
    if this.is_some() {
        props.add_button("reload", &t!("Plugin.Prop.Reload"), on_reload);
    }
    props.into_raw()
}

/// "Customize styles…": opens the style gallery in the dock.
unsafe extern "C" fn on_customize(
    _props: *mut sys::obs_properties_t,
    _property: *mut sys::obs_property_t,
    _data: *mut c_void,
) -> bool {
    guard!(false, {
        if let Some(backend) = state::backend() {
            backend.action("open-styles");
        }
        dock::show();
        false
    })
}

/// "Refresh": starts the chat of this source from the beginning.
unsafe extern "C" fn on_reload(
    _props: *mut sys::obs_properties_t,
    _property: *mut sys::obs_property_t,
    data: *mut c_void,
) -> bool {
    guard!(false, {
        // SAFETY: libobs passes the source's private data (our `ChatSource`), alive while its
        // Properties window is open.
        if let Some(this) = unsafe { data.cast::<ChatSource>().as_ref() } {
            this.begin_anew();
        }
        // The sheet is built again: what it said about the browser may be over.
        true
    })
}

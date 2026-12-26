//! Hand-written bindings to the parts of libobs and the OBS Studio frontend API this plugin uses.
//!
//! No SDK is needed to build. On Windows the functions are imported straight from `obs.dll` and
//! `obs-frontend-api.dll` (`raw-dylib`); elsewhere they stay undefined in the shared library and
//! resolve against the running OBS process.
//!
//! Every function imported here exists in OBS 30.0 (checked against the 30.0.0 headers): one
//! missing import would make Windows refuse to load the whole plugin, without a reason in the
//! log. Newer or non-exported functions are looked up at run time instead, see [`late`].
//!
//! Prototypes are copied from OBS 33.0.3 (`libobs/obs.h`, `obs-source.h`, `obs-data.h`,
//! `obs-properties.h`, `obs-hotkey.h`, `callback/signal.h`, `graphics/graphics.h`, `util/bmem.h`,
//! `frontend/api/obs-frontend-api.h`).
#![allow(non_camel_case_types)]

use std::ffi::{c_char, c_int, c_void};

macro_rules! opaque {
    ($($name:ident),* $(,)?) => {$(
        #[repr(C)]
        pub struct $name {
            _private: [u8; 0],
        }
    )*};
}
opaque!(
    obs_module_t,
    obs_source_t,
    obs_scene_t,
    obs_sceneitem_t,
    obs_data_t,
    obs_data_array_t,
    obs_properties_t,
    obs_property_t,
    obs_hotkey_t,
    gs_effect_t,
    gs_eparam_t,
    gs_texture_t,
    gs_texrender_t,
    gs_zstencil_t,
    gs_vertbuffer_t,
    gs_indexbuffer_t,
    signal_handler_t,
    calldata_t,
);

pub const LOG_ERROR: c_int = 100;
pub const LOG_WARNING: c_int = 200;
pub const LOG_INFO: c_int = 300;
pub const LOG_DEBUG: c_int = 400;

/// `enum obs_source_type`.
pub const OBS_SOURCE_TYPE_INPUT: c_int = 0;
pub const OBS_SOURCE_TYPE_SCENE: c_int = 3;

/// `enum obs_bounds_type`: no bounding box, the item is sized by its scale.
pub const OBS_BOUNDS_NONE: c_int = 0;

/// `OBS_ALIGN_*`: which side of a scene item stands at its position. Neither of two: the middle.
pub const OBS_ALIGN_LEFT: u32 = 1 << 0;
pub const OBS_ALIGN_RIGHT: u32 = 1 << 1;
pub const OBS_ALIGN_TOP: u32 = 1 << 2;
pub const OBS_ALIGN_BOTTOM: u32 = 1 << 3;

pub const OBS_SOURCE_VIDEO: u32 = 1 << 0;
pub const OBS_SOURCE_CUSTOM_DRAW: u32 = 1 << 3;
pub const OBS_SOURCE_SRGB: u32 = 1 << 15;

/// `enum obs_base_effect`.
pub const OBS_EFFECT_DEFAULT: c_int = 0;

/// `gs_get_device_type`. Metal came after OBS 30.
pub const GS_DEVICE_METAL: c_int = 3;

/// `enum gs_color_format`. `GS_RGBA` and `GS_BGRA` can be read and written with and without the
/// sRGB curve.
pub const GS_R8: c_int = 2;
pub const GS_RGBA: c_int = 3;
pub const GS_BGRA: c_int = 5;
pub const GS_RGBA16F: c_int = 9;

/// `enum gs_color_space`: this one is no HDR.
pub const GS_CS_SRGB: c_int = 0;

/// `enum gs_zstencil_format`, `gs_index_type`, `gs_draw_mode`, `gs_cull_mode`.
pub const GS_ZS_NONE: c_int = 0;
pub const GS_UNSIGNED_LONG: c_int = 1;
pub const GS_TRIS: c_int = 3;
pub const GS_NEITHER: c_int = 2;

/// `enum gs_blend_type` and `enum gs_blend_op_type`.
pub const GS_BLEND_ONE: c_int = 1;
pub const GS_BLEND_INVSRCALPHA: c_int = 5;
pub const GS_BLEND_OP_ADD: c_int = 0;

/// Flags for textures and buffers, and for `gs_clear`.
pub const GS_DYNAMIC: u32 = 1 << 1;
pub const GS_RENDER_TARGET: u32 = 1 << 2;
pub const GS_CLEAR_COLOR: u32 = 1 << 0;

/// `enum obs_icon_type`.
pub const OBS_ICON_TYPE_BROWSER: c_int = 12;

/// `enum obs_task_type`.
pub const OBS_TASK_UI: c_int = 0;
pub const OBS_TASK_GRAPHICS: c_int = 1;
pub const OBS_TASK_DESTROY: c_int = 3;

/// `enum obs_text_type` and `enum obs_text_info_type`.
pub const OBS_TEXT_INFO: c_int = 3;
pub const OBS_TEXT_INFO_NORMAL: c_int = 0;
pub const OBS_TEXT_INFO_WARNING: c_int = 1;
pub const OBS_TEXT_INFO_ERROR: c_int = 2;

/// `enum obs_combo_type` and `enum obs_combo_format`.
pub const OBS_COMBO_TYPE_LIST: c_int = 2;
pub const OBS_COMBO_FORMAT_STRING: c_int = 3;

/// `OBS_INVALID_HOTKEY_ID`.
pub const OBS_INVALID_HOTKEY_ID: usize = usize::MAX;

/// `enum obs_frontend_event` values this plugin reacts to. Values 0–40 have never changed.
pub const OBS_FRONTEND_EVENT_STREAMING_STARTED: c_int = 1;
pub const OBS_FRONTEND_EVENT_STREAMING_STOPPED: c_int = 3;
pub const OBS_FRONTEND_EVENT_SCENE_CHANGED: c_int = 8;
pub const OBS_FRONTEND_EVENT_SCENE_COLLECTION_CHANGED: c_int = 13;
pub const OBS_FRONTEND_EVENT_EXIT: c_int = 17;
pub const OBS_FRONTEND_EVENT_STUDIO_MODE_ENABLED: c_int = 22;
pub const OBS_FRONTEND_EVENT_STUDIO_MODE_DISABLED: c_int = 23;
pub const OBS_FRONTEND_EVENT_PREVIEW_SCENE_CHANGED: c_int = 24;
pub const OBS_FRONTEND_EVENT_SCENE_COLLECTION_CLEANUP: c_int = 25;
pub const OBS_FRONTEND_EVENT_FINISHED_LOADING: c_int = 26;
pub const OBS_FRONTEND_EVENT_SCENE_COLLECTION_CHANGING: c_int = 34;
pub const OBS_FRONTEND_EVENT_THEME_CHANGED: c_int = 39;

pub type obs_source_enum_proc_t =
    Option<unsafe extern "C" fn(parent: *mut obs_source_t, child: *mut obs_source_t, param: *mut c_void)>;
pub type obs_task_t = unsafe extern "C" fn(param: *mut c_void);
pub type obs_property_clicked_t =
    unsafe extern "C" fn(props: *mut obs_properties_t, property: *mut obs_property_t, data: *mut c_void) -> bool;
pub type signal_callback_t = unsafe extern "C" fn(data: *mut c_void, cd: *mut calldata_t);
pub type obs_hotkey_func = unsafe extern "C" fn(data: *mut c_void, id: usize, hotkey: *mut obs_hotkey_t, pressed: bool);
pub type obs_frontend_cb = unsafe extern "C" fn(private_data: *mut c_void);
pub type obs_frontend_event_cb = unsafe extern "C" fn(event: c_int, private_data: *mut c_void);
pub type obs_frontend_save_cb =
    unsafe extern "C" fn(save_data: *mut obs_data_t, saving: bool, private_data: *mut c_void);
pub type undo_redo_cb = unsafe extern "C" fn(data: *const c_char);
pub type obs_enum_sources_proc = unsafe extern "C" fn(param: *mut c_void, source: *mut obs_source_t) -> bool;

pub type obs_scene_enum_items_proc =
    unsafe extern "C" fn(scene: *mut obs_scene_t, item: *mut obs_sceneitem_t, param: *mut c_void) -> bool;

/// A callback slot this plugin never fills. Only its size matters.
pub type Unused = Option<unsafe extern "C" fn()>;

/// `struct obs_source_info` up to and including `filter_add`: the layout every OBS from 30.0 to
/// 32.1 knows. OBS 32.2 appended `get_dark_icon` and `get_light_icon`; libobs copies only as
/// many bytes as it is told, and rejects a size larger than its own, so registering this shorter
/// struct works on every version from 30.0 on.
#[repr(C)]
pub struct obs_source_info {
    pub id: *const c_char,
    pub type_: c_int,
    pub output_flags: u32,
    pub get_name: Option<unsafe extern "C" fn(type_data: *mut c_void) -> *const c_char>,
    pub create: Option<unsafe extern "C" fn(settings: *mut obs_data_t, source: *mut obs_source_t) -> *mut c_void>,
    pub destroy: Option<unsafe extern "C" fn(data: *mut c_void)>,
    pub get_width: Option<unsafe extern "C" fn(data: *mut c_void) -> u32>,
    pub get_height: Option<unsafe extern "C" fn(data: *mut c_void) -> u32>,
    pub get_defaults: Option<unsafe extern "C" fn(settings: *mut obs_data_t)>,
    pub get_properties: Option<unsafe extern "C" fn(data: *mut c_void) -> *mut obs_properties_t>,
    pub update: Option<unsafe extern "C" fn(data: *mut c_void, settings: *mut obs_data_t)>,
    pub activate: Unused,
    pub deactivate: Unused,
    pub show: Unused,
    pub hide: Unused,
    pub video_tick: Option<unsafe extern "C" fn(data: *mut c_void, seconds: f32)>,
    pub video_render: Option<unsafe extern "C" fn(data: *mut c_void, effect: *mut gs_effect_t)>,
    pub filter_video: Unused,
    pub filter_audio: Unused,
    pub enum_active_sources:
        Option<unsafe extern "C" fn(data: *mut c_void, cb: obs_source_enum_proc_t, param: *mut c_void)>,
    pub save: Unused,
    pub load: Unused,
    pub mouse_click: Unused,
    pub mouse_move: Unused,
    pub mouse_wheel: Unused,
    pub focus: Unused,
    pub key_click: Unused,
    pub filter_remove: Unused,
    pub type_data: *mut c_void,
    pub free_type_data: Unused,
    pub audio_render: Unused,
    pub enum_all_sources:
        Option<unsafe extern "C" fn(data: *mut c_void, cb: obs_source_enum_proc_t, param: *mut c_void)>,
    pub transition_start: Unused,
    pub transition_stop: Unused,
    pub get_defaults2: Unused,
    pub get_properties2: Unused,
    pub audio_mix: Unused,
    pub icon_type: c_int,
    pub media_play_pause: Unused,
    pub media_restart: Unused,
    pub media_stop: Unused,
    pub media_next: Unused,
    pub media_previous: Unused,
    pub media_get_duration: Unused,
    pub media_get_time: Unused,
    pub media_set_time: Unused,
    pub media_get_state: Unused,
    pub version: u32,
    pub unversioned_id: *const c_char,
    pub missing_files: Unused,
    pub video_get_color_space: Unused,
    pub filter_add: Unused,
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<obs_source_info>() == 408, "obs_source_info must have the OBS 30.0-32.1 size");

/// `struct obs_video_info`.
#[repr(C)]
#[derive(Default)]
pub struct obs_video_info {
    /// `const char *graphics_module`; never read here, kept as an integer so the struct is `Default`.
    pub graphics_module: usize,
    pub fps_num: u32,
    pub fps_den: u32,
    pub base_width: u32,
    pub base_height: u32,
    pub output_width: u32,
    pub output_height: u32,
    pub output_format: c_int,
    pub adapter: u32,
    pub gpu_conversion: bool,
    pub colorspace: c_int,
    pub range: c_int,
    pub scale_type: c_int,
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<obs_video_info>() == 56);

/// `struct vec2`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct vec2 {
    pub x: f32,
    pub y: f32,
}

/// `struct vec3`: libobs keeps four numbers in it, and a vertex buffer uploads all of them.
/// `struct vec4` looks the same.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct vec4 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub w: f32,
}

/// `struct matrix4`: a place becomes `x * its x + y * its y + z * its z + t`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct matrix4 {
    pub x: vec4,
    pub y: vec4,
    pub z: vec4,
    pub t: vec4,
}

/// `struct gs_rect`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct gs_rect {
    pub x: c_int,
    pub y: c_int,
    pub cx: c_int,
    pub cy: c_int,
}

/// `struct gs_tvertarray`.
#[repr(C)]
pub struct gs_tvertarray {
    pub width: usize,
    pub array: *mut c_void,
}

/// `struct gs_vb_data`. It and all its arrays belong to libobs, which frees them with `bfree`.
#[repr(C)]
pub struct gs_vb_data {
    pub num: usize,
    pub points: *mut vec4,
    pub normals: *mut vec4,
    pub tangents: *mut vec4,
    pub colors: *mut u32,
    pub num_tex: usize,
    pub tvarray: *mut gs_tvertarray,
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<gs_vb_data>() == 56 && size_of::<gs_tvertarray>() == 16);

/// `struct gs_device_loss`. Direct3D calls both without asking whether they are there.
#[cfg(windows)]
#[repr(C)]
pub struct gs_device_loss {
    pub device_loss_release: unsafe extern "C" fn(data: *mut c_void),
    pub device_loss_rebuild: unsafe extern "C" fn(device: *mut c_void, data: *mut c_void),
    pub data: *mut c_void,
}

/// `struct obs_sceneitem_crop`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct obs_sceneitem_crop {
    pub left: c_int,
    pub top: c_int,
    pub right: c_int,
    pub bottom: c_int,
}

#[cfg_attr(windows, link(name = "obs", kind = "raw-dylib"))]
unsafe extern "C" {
    // util
    pub fn blog(level: c_int, format: *const c_char, ...);
    pub fn bmalloc(size: usize) -> *mut c_void;
    pub fn bfree(ptr: *mut c_void);
    pub fn os_dlsym(module: *mut c_void, func: *const c_char) -> *mut c_void;
    /// The clock of [`obs_get_video_frame_time`].
    pub fn os_gettime_ns() -> u64;
    /// Both get the same pointer, which stays good until OBS has written its log.
    pub fn profile_start(name: *const c_char);
    pub fn profile_end(name: *const c_char);

    // core and modules
    pub fn obs_get_version_string() -> *const c_char;
    pub fn obs_get_locale() -> *const c_char;
    pub fn obs_get_module(name: *const c_char) -> *mut obs_module_t;
    pub fn obs_get_module_lib(module: *mut obs_module_t) -> *mut c_void;
    pub fn obs_module_get_config_path(module: *mut obs_module_t, file: *const c_char) -> *mut c_char;
    pub fn obs_queue_task(task_type: c_int, task: obs_task_t, param: *mut c_void, wait: bool);
    pub fn obs_in_task_thread(task_type: c_int) -> bool;
    pub fn obs_get_video_info(ovi: *mut obs_video_info) -> bool;
    /// When the frame that is being made belongs on the screen, in nanoseconds. From one frame to the
    /// next it goes on by exactly one [`obs_get_frame_interval_ns`], or by several if OBS was late.
    pub fn obs_get_video_frame_time() -> u64;
    pub fn obs_get_frame_interval_ns() -> u64;
    pub fn obs_get_signal_handler() -> *mut signal_handler_t;
    /// The private data of a source (what its `create` returned).
    pub fn obs_obj_get_data(obj: *mut c_void) -> *mut c_void;
    pub fn calldata_get_data(data: *const calldata_t, name: *const c_char, out: *mut c_void, size: usize) -> bool;

    // obs_data
    pub fn obs_data_create() -> *mut obs_data_t;
    pub fn obs_data_create_from_json(json_string: *const c_char) -> *mut obs_data_t;
    pub fn obs_data_addref(data: *mut obs_data_t);
    pub fn obs_data_release(data: *mut obs_data_t);
    pub fn obs_data_set_string(data: *mut obs_data_t, name: *const c_char, val: *const c_char);
    pub fn obs_data_set_int(data: *mut obs_data_t, name: *const c_char, val: i64);
    pub fn obs_data_set_default_string(data: *mut obs_data_t, name: *const c_char, val: *const c_char);
    pub fn obs_data_set_default_int(data: *mut obs_data_t, name: *const c_char, val: i64);
    pub fn obs_data_get_string(data: *mut obs_data_t, name: *const c_char) -> *const c_char;
    pub fn obs_data_get_int(data: *mut obs_data_t, name: *const c_char) -> i64;
    pub fn obs_data_set_default_bool(data: *mut obs_data_t, name: *const c_char, val: bool);
    pub fn obs_data_get_bool(data: *mut obs_data_t, name: *const c_char) -> bool;
    pub fn obs_data_set_array(data: *mut obs_data_t, name: *const c_char, array: *mut obs_data_array_t);
    pub fn obs_data_get_array(data: *mut obs_data_t, name: *const c_char) -> *mut obs_data_array_t;
    pub fn obs_data_array_release(array: *mut obs_data_array_t);

    // properties
    pub fn obs_properties_create() -> *mut obs_properties_t;
    pub fn obs_properties_destroy(props: *mut obs_properties_t);
    pub fn obs_properties_add_int(
        props: *mut obs_properties_t,
        name: *const c_char,
        description: *const c_char,
        min: c_int,
        max: c_int,
        step: c_int,
    ) -> *mut obs_property_t;
    pub fn obs_properties_add_int_slider(
        props: *mut obs_properties_t,
        name: *const c_char,
        description: *const c_char,
        min: c_int,
        max: c_int,
        step: c_int,
    ) -> *mut obs_property_t;
    pub fn obs_property_int_set_suffix(p: *mut obs_property_t, suffix: *const c_char);
    pub fn obs_properties_add_bool(
        props: *mut obs_properties_t,
        name: *const c_char,
        description: *const c_char,
    ) -> *mut obs_property_t;
    pub fn obs_properties_add_text(
        props: *mut obs_properties_t,
        name: *const c_char,
        description: *const c_char,
        text_type: c_int,
    ) -> *mut obs_property_t;
    pub fn obs_properties_add_list(
        props: *mut obs_properties_t,
        name: *const c_char,
        description: *const c_char,
        combo_type: c_int,
        format: c_int,
    ) -> *mut obs_property_t;
    pub fn obs_properties_add_button2(
        props: *mut obs_properties_t,
        name: *const c_char,
        text: *const c_char,
        callback: obs_property_clicked_t,
        priv_: *mut c_void,
    ) -> *mut obs_property_t;
    pub fn obs_property_list_add_string(p: *mut obs_property_t, name: *const c_char, val: *const c_char) -> usize;
    pub fn obs_property_text_set_info_type(p: *mut obs_property_t, info_type: c_int);
    pub fn obs_property_text_set_info_word_wrap(p: *mut obs_property_t, word_wrap: bool);

    // sources
    pub fn obs_register_source_s(info: *const obs_source_info, size: usize);
    pub fn obs_source_get_display_name(id: *const c_char) -> *const c_char;
    pub fn obs_source_create(
        id: *const c_char,
        name: *const c_char,
        settings: *mut obs_data_t,
        hotkey_data: *mut obs_data_t,
    ) -> *mut obs_source_t;
    pub fn obs_source_create_private(
        id: *const c_char,
        name: *const c_char,
        settings: *mut obs_data_t,
    ) -> *mut obs_source_t;
    pub fn obs_source_removed(source: *const obs_source_t) -> bool;
    /// Whether the source is in something that is on a screen, as of the last tick.
    pub fn obs_source_showing(source: *const obs_source_t) -> bool;
    pub fn obs_source_active(source: *const obs_source_t) -> bool;
    pub fn obs_source_get_ref(source: *mut obs_source_t) -> *mut obs_source_t;
    pub fn obs_source_release(source: *mut obs_source_t);
    pub fn obs_source_update(source: *mut obs_source_t, settings: *mut obs_data_t);
    pub fn obs_source_video_render(source: *mut obs_source_t);
    pub fn obs_source_get_settings(source: *const obs_source_t) -> *mut obs_data_t;
    pub fn obs_source_get_name(source: *const obs_source_t) -> *const c_char;
    pub fn obs_source_get_uuid(source: *const obs_source_t) -> *const c_char;
    pub fn obs_source_get_unversioned_id(source: *const obs_source_t) -> *const c_char;
    pub fn obs_source_get_type(source: *const obs_source_t) -> c_int;
    pub fn obs_source_get_signal_handler(source: *const obs_source_t) -> *mut signal_handler_t;
    pub fn obs_source_update_properties(source: *mut obs_source_t);
    pub fn obs_source_get_texcoords_centered(source: *mut obs_source_t) -> bool;
    pub fn obs_source_add_active_child(parent: *mut obs_source_t, child: *mut obs_source_t) -> bool;
    pub fn obs_source_remove_active_child(parent: *mut obs_source_t, child: *mut obs_source_t);
    pub fn obs_enum_sources(enum_proc: obs_enum_sources_proc, param: *mut c_void);
    pub fn obs_get_source_by_name(name: *const c_char) -> *mut obs_source_t;
    pub fn obs_get_source_by_uuid(uuid: *const c_char) -> *mut obs_source_t;
    pub fn obs_enum_scenes(enum_proc: obs_enum_sources_proc, param: *mut c_void);
    pub fn signal_handler_connect(
        handler: *mut signal_handler_t,
        signal: *const c_char,
        callback: signal_callback_t,
        data: *mut c_void,
    );
    pub fn signal_handler_disconnect(
        handler: *mut signal_handler_t,
        signal: *const c_char,
        callback: signal_callback_t,
        data: *mut c_void,
    );

    // scenes
    pub fn obs_scene_from_source(source: *const obs_source_t) -> *mut obs_scene_t;
    pub fn obs_group_from_source(source: *const obs_source_t) -> *mut obs_scene_t;
    pub fn obs_scene_get_source(scene: *const obs_scene_t) -> *mut obs_source_t;
    pub fn obs_scene_add(scene: *mut obs_scene_t, source: *mut obs_source_t) -> *mut obs_sceneitem_t;
    pub fn obs_scene_enum_items(scene: *mut obs_scene_t, callback: obs_scene_enum_items_proc, param: *mut c_void);
    pub fn obs_sceneitem_addref(item: *mut obs_sceneitem_t);
    pub fn obs_sceneitem_release(item: *mut obs_sceneitem_t);
    pub fn obs_sceneitem_get_source(item: *const obs_sceneitem_t) -> *mut obs_source_t;
    pub fn obs_sceneitem_get_id(item: *const obs_sceneitem_t) -> i64;
    pub fn obs_sceneitem_get_scene(item: *const obs_sceneitem_t) -> *mut obs_scene_t;
    pub fn obs_sceneitem_get_pos(item: *const obs_sceneitem_t, pos: *mut vec2);
    pub fn obs_sceneitem_get_rot(item: *const obs_sceneitem_t) -> f32;
    pub fn obs_sceneitem_get_alignment(item: *const obs_sceneitem_t) -> u32;
    pub fn obs_sceneitem_set_pos(item: *mut obs_sceneitem_t, pos: *const vec2);
    pub fn obs_sceneitem_get_scale(item: *const obs_sceneitem_t, scale: *mut vec2);
    pub fn obs_sceneitem_set_scale(item: *mut obs_sceneitem_t, scale: *const vec2);
    pub fn obs_sceneitem_selected(item: *const obs_sceneitem_t) -> bool;
    pub fn obs_sceneitem_get_bounds_type(item: *const obs_sceneitem_t) -> c_int;
    pub fn obs_sceneitem_get_crop(item: *const obs_sceneitem_t, crop: *mut obs_sceneitem_crop);
    pub fn obs_source_duplicate(
        source: *mut obs_source_t,
        new_name: *const c_char,
        create_private: bool,
    ) -> *mut obs_source_t;
    pub fn obs_sceneitem_remove(item: *mut obs_sceneitem_t);
    pub fn obs_sceneitem_select(item: *mut obs_sceneitem_t, select: bool);
    pub fn obs_sceneitem_visible(item: *const obs_sceneitem_t) -> bool;
    pub fn obs_sceneitem_set_visible(item: *mut obs_sceneitem_t, visible: bool) -> bool;
    pub fn obs_sceneitem_locked(item: *const obs_sceneitem_t) -> bool;
    pub fn obs_sceneitem_set_locked(item: *mut obs_sceneitem_t, lock: bool) -> bool;
    pub fn obs_sceneitem_set_rot(item: *mut obs_sceneitem_t, degrees: f32);
    pub fn obs_sceneitem_set_alignment(item: *mut obs_sceneitem_t, alignment: u32);
    pub fn obs_sceneitem_set_bounds_type(item: *mut obs_sceneitem_t, bounds: c_int);
    pub fn obs_sceneitem_get_bounds_alignment(item: *const obs_sceneitem_t) -> u32;
    pub fn obs_sceneitem_set_bounds_alignment(item: *mut obs_sceneitem_t, alignment: u32);
    pub fn obs_sceneitem_get_bounds(item: *const obs_sceneitem_t, bounds: *mut vec2);
    pub fn obs_sceneitem_set_bounds(item: *mut obs_sceneitem_t, bounds: *const vec2);
    pub fn obs_sceneitem_set_crop(item: *mut obs_sceneitem_t, crop: *const obs_sceneitem_crop);
    pub fn obs_sceneitem_get_scale_filter(item: *mut obs_sceneitem_t) -> c_int;
    pub fn obs_sceneitem_set_scale_filter(item: *mut obs_sceneitem_t, filter: c_int);
    pub fn obs_sceneitem_get_blending_mode(item: *mut obs_sceneitem_t) -> c_int;
    pub fn obs_sceneitem_set_blending_mode(item: *mut obs_sceneitem_t, mode: c_int);
    pub fn obs_sceneitem_set_order_position(item: *mut obs_sceneitem_t, position: c_int);

    // hotkeys
    pub fn obs_hotkey_register_frontend(
        name: *const c_char,
        description: *const c_char,
        func: obs_hotkey_func,
        data: *mut c_void,
    ) -> usize;
    pub fn obs_hotkey_unregister(id: usize);
    pub fn obs_hotkey_load(id: usize, data: *mut obs_data_array_t);
    pub fn obs_hotkey_save(id: usize) -> *mut obs_data_array_t;
}

// Graphics. Everything here needs the graphics context: `video_render` has it, elsewhere
// `obs_enter_graphics` gets it.
#[cfg_attr(windows, link(name = "obs", kind = "raw-dylib"))]
unsafe extern "C" {
    /// One lock for the whole program; the thread that has it may take it again.
    pub fn obs_enter_graphics();
    pub fn obs_leave_graphics();
    pub fn obs_get_base_effect(effect: c_int) -> *mut gs_effect_t;
    pub fn gs_get_device_type() -> c_int;

    /// Without a file name the effect belongs to the caller; with one it is kept until OBS ends.
    pub fn gs_effect_create(
        effect_string: *const c_char,
        filename: *const c_char,
        error_string: *mut *mut c_char,
    ) -> *mut gs_effect_t;
    pub fn gs_effect_destroy(effect: *mut gs_effect_t);
    pub fn gs_effect_loop(effect: *mut gs_effect_t, name: *const c_char) -> bool;
    pub fn gs_effect_get_param_by_name(effect: *const gs_effect_t, name: *const c_char) -> *mut gs_eparam_t;
    pub fn gs_effect_set_int(param: *mut gs_eparam_t, val: c_int);
    pub fn gs_effect_set_float(param: *mut gs_eparam_t, val: f32);
    pub fn gs_effect_set_vec2(param: *mut gs_eparam_t, val: *const vec2);
    pub fn gs_effect_set_vec4(param: *mut gs_eparam_t, val: *const vec4);
    pub fn gs_effect_set_texture(param: *mut gs_eparam_t, val: *mut gs_texture_t);
    pub fn gs_effect_set_texture_srgb(param: *mut gs_eparam_t, val: *mut gs_texture_t);

    pub fn gs_texture_create(
        width: u32,
        height: u32,
        color_format: c_int,
        levels: u32,
        data: *const *const u8,
        flags: u32,
    ) -> *mut gs_texture_t;
    pub fn gs_texture_destroy(tex: *mut gs_texture_t);
    pub fn gs_texture_map(tex: *mut gs_texture_t, ptr: *mut *mut u8, linesize: *mut u32) -> bool;
    pub fn gs_texture_unmap(tex: *mut gs_texture_t);
    pub fn gs_texture_get_width(tex: *const gs_texture_t) -> u32;
    pub fn gs_texture_get_height(tex: *const gs_texture_t) -> u32;
    pub fn gs_texture_get_color_format(tex: *const gs_texture_t) -> c_int;
    pub fn gs_copy_texture_region(
        dst: *mut gs_texture_t,
        dst_x: u32,
        dst_y: u32,
        src: *mut gs_texture_t,
        src_x: u32,
        src_y: u32,
        src_w: u32,
        src_h: u32,
    );

    pub fn gs_texrender_create(format: c_int, zsformat: c_int) -> *mut gs_texrender_t;
    pub fn gs_texrender_destroy(texrender: *mut gs_texrender_t);
    pub fn gs_texrender_begin(texrender: *mut gs_texrender_t, cx: u32, cy: u32) -> bool;
    pub fn gs_texrender_end(texrender: *mut gs_texrender_t);
    pub fn gs_texrender_reset(texrender: *mut gs_texrender_t);
    pub fn gs_texrender_get_texture(texrender: *const gs_texrender_t) -> *mut gs_texture_t;

    /// Takes over `data` and its arrays.
    pub fn gs_vertexbuffer_create(data: *mut gs_vb_data, flags: u32) -> *mut gs_vertbuffer_t;
    pub fn gs_vertexbuffer_destroy(vertbuffer: *mut gs_vertbuffer_t);
    pub fn gs_vertexbuffer_flush(vertbuffer: *mut gs_vertbuffer_t);
    pub fn gs_vertexbuffer_get_data(vertbuffer: *const gs_vertbuffer_t) -> *mut gs_vb_data;
    pub fn gs_load_vertexbuffer(vertbuffer: *mut gs_vertbuffer_t);
    /// Takes over `indices`.
    pub fn gs_indexbuffer_create(type_: c_int, indices: *mut c_void, num: usize, flags: u32) -> *mut gs_indexbuffer_t;
    pub fn gs_indexbuffer_destroy(indexbuffer: *mut gs_indexbuffer_t);
    pub fn gs_load_indexbuffer(indexbuffer: *mut gs_indexbuffer_t);
    /// With `num_verts` 0 everything in the buffer is drawn.
    pub fn gs_draw(draw_mode: c_int, start_vert: u32, num_verts: u32);
    pub fn gs_draw_sprite(tex: *mut gs_texture_t, flip: u32, width: u32, height: u32);

    /// Null while OBS draws straight into a window.
    pub fn gs_get_render_target() -> *mut gs_texture_t;
    pub fn gs_get_zstencil_target() -> *mut gs_zstencil_t;
    pub fn gs_get_color_space() -> c_int;
    pub fn gs_set_render_target_with_color_space(tex: *mut gs_texture_t, zstencil: *mut gs_zstencil_t, space: c_int);
    pub fn gs_clear(clear_flags: u32, color: *const vec4, depth: f32, stencil: u8);
    pub fn gs_ortho(left: f32, right: f32, top: f32, bottom: f32, znear: f32, zfar: f32);
    pub fn gs_matrix_push();
    pub fn gs_matrix_pop();
    pub fn gs_matrix_get(dst: *mut matrix4);
    pub fn gs_matrix_translate3f(x: f32, y: f32, z: f32);
    pub fn gs_framebuffer_srgb_enabled() -> bool;
    pub fn gs_enable_framebuffer_srgb(enable: bool);
    pub fn gs_blend_state_push();
    pub fn gs_blend_state_pop();
    pub fn gs_enable_blending(enable: bool);
    pub fn gs_blend_function(src: c_int, dest: c_int);
    pub fn gs_blend_op(op: c_int);
    pub fn gs_get_cull_mode() -> c_int;
    pub fn gs_set_cull_mode(mode: c_int);
    /// Null: no limits.
    pub fn gs_set_scissor_rect(rect: *const gs_rect);
}

// Only the Windows builds of libobs have these; with OpenGL they do nothing.
#[cfg(windows)]
#[link(name = "obs", kind = "raw-dylib")]
unsafe extern "C" {
    /// Copies the struct.
    pub fn gs_register_loss_callbacks(callbacks: *const gs_device_loss);
    pub fn gs_unregister_loss_callbacks(data: *mut c_void);
}

#[cfg_attr(windows, link(name = "obs-frontend-api", kind = "raw-dylib"))]
unsafe extern "C" {
    pub fn obs_frontend_add_dock_by_id(id: *const c_char, title: *const c_char, widget: *mut c_void) -> bool;
    pub fn obs_frontend_remove_dock(id: *const c_char);
    /// The main window (a `QMainWindow*`).
    pub fn obs_frontend_get_main_window() -> *mut c_void;
    pub fn obs_frontend_add_tools_menu_item(name: *const c_char, callback: obs_frontend_cb, private_data: *mut c_void);
    pub fn obs_frontend_add_event_callback(callback: obs_frontend_event_cb, private_data: *mut c_void);
    pub fn obs_frontend_remove_event_callback(callback: obs_frontend_event_cb, private_data: *mut c_void);
    pub fn obs_frontend_add_save_callback(callback: obs_frontend_save_cb, private_data: *mut c_void);
    pub fn obs_frontend_remove_save_callback(callback: obs_frontend_save_cb, private_data: *mut c_void);
    pub fn obs_frontend_get_current_scene() -> *mut obs_source_t;
    pub fn obs_frontend_get_current_preview_scene() -> *mut obs_source_t;
    pub fn obs_frontend_preview_program_mode_active() -> bool;
    pub fn obs_frontend_streaming_active() -> bool;
    /// Adds a step to the undo stack. The frontend copies the strings and keeps the callbacks.
    pub fn obs_frontend_add_undo_redo_action(
        name: *const c_char,
        undo: undo_redo_cb,
        redo: undo_redo_cb,
        undo_data: *const c_char,
        redo_data: *const c_char,
        repeatable: bool,
    );
}

// The C++ helpers in `shim/qcef_shim.cpp`: obs-browser's panel interface is a C++ class.
unsafe extern "C" {
    /// Calls `QCef::init_browser()`: starts OBS's browser engine if it does not run.
    pub fn sc_qcef_start(qcef: *mut c_void);
    /// Calls `QCef::initialized()`: whether the browser engine runs.
    pub fn sc_qcef_started(qcef: *mut c_void) -> bool;
    /// Calls `QCef::create_widget(nullptr, url, nullptr)`; returns a `QWidget*` or null.
    pub fn sc_qcef_create_widget(qcef: *mut c_void, url: *const c_char) -> *mut c_void;
    /// Deletes a `QCef` object through its virtual destructor.
    pub fn sc_qcef_delete(qcef: *mut c_void);
}

/// Functions that are looked up at run time because they are newer than OBS 30.0 or not exported
/// at all in some builds. A missing one only turns a small feature off.
pub mod late {
    use std::ffi::{CStr, c_int, c_void};
    use std::sync::OnceLock;

    use super::obs_source_t;
    use crate::platform::{self, Library};

    pub struct Late {
        /// `bool obs_frontend_is_theme_dark(void)` (frontend API, OBS 29.0+).
        pub is_theme_dark: Option<unsafe extern "C" fn() -> bool>,
        /// `void obs_source_set_texcoords_centered(obs_source_t *, bool)`: internal to libobs and
        /// not exported by the Windows builds, so usually absent.
        pub set_texcoords_centered: Option<unsafe extern "C" fn(source: *mut obs_source_t, centered: bool)>,
        /// `enum obs_nix_platform_type obs_get_nix_platform(void)` (Linux builds only).
        pub nix_platform: Option<unsafe extern "C" fn() -> c_int>,
    }

    fn find(library: Library, name: &CStr) -> *mut c_void {
        platform::find_symbol(library, name)
    }

    /// Casts a looked-up address to a function pointer type.
    ///
    /// # Safety
    /// `F` must be an `extern "C"` function pointer type matching the symbol's real prototype.
    unsafe fn cast<F: Copy>(ptr: *mut c_void) -> Option<F> {
        debug_assert_eq!(size_of::<F>(), size_of::<*mut c_void>());
        // SAFETY: `F` is a function pointer of pointer size (caller's contract); null stays None.
        (!ptr.is_null()).then(|| unsafe { std::mem::transmute_copy::<*mut c_void, F>(&ptr) })
    }

    /// The table, resolved on first use.
    pub fn get() -> &'static Late {
        static LATE: OnceLock<Late> = OnceLock::new();
        LATE.get_or_init(|| {
            // SAFETY: each type below is the prototype from the OBS headers named in its doc.
            unsafe {
                Late {
                    is_theme_dark: cast(find(Library::Frontend, c"obs_frontend_is_theme_dark")),
                    set_texcoords_centered: cast(find(Library::Obs, c"obs_source_set_texcoords_centered")),
                    nix_platform: if cfg!(target_os = "linux") {
                        cast(find(Library::Obs, c"obs_get_nix_platform"))
                    } else {
                        None
                    },
                }
            }
        })
    }
}

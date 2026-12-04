//! Stream Chat for OBS Studio: YouTube, Twitch and Kick chat as a source (what viewers see) and
//! a dock (what the streamer sees).
//!
//! This crate is the OBS module. It is written against the C ABI of libobs and the OBS Studio
//! frontend API with hand-written bindings ([`sys`]), so building it needs no OBS SDK and no Qt;
//! the only C++ is a tiny shim for obs-browser's panel interface. It supports OBS 30.0 and later.
//!
//! Map of the crate:
//! * [`module`]: the exported entry points OBS calls.
//! * [`chat_source`] and [`source_props`]: the "Stream Chat" source and its Properties window.
//! * [`resize`]: dragging a chat source's frame resizes the chat instead of scaling the text.
//! * [`sources`]: the list of chat sources shown in the settings, and changing one from there.
//! * [`dock`] and [`qt`]: the streamer's dock and the few Qt calls it needs.
//! * [`frontend`]: frontend events and hotkeys. [`host`]: OBS as seen by the engine.
//! * [`backend`]: where the chat engine is started.
//! * [`view`]: the pure logic, unit-tested without OBS.
//! * [`obs`], [`sys`], [`platform`], [`ui`], [`logging`], [`state`]: the plumbing.

mod backend;
mod chat_source;
mod dock;
mod frontend;
mod host;
mod locale;
mod logging;
mod module;
mod obs;
mod platform;
mod qt;
mod resize;
mod source_props;
mod sources;
mod state;
mod sys;
mod ui;
mod view;

pub use locale::register_locales;

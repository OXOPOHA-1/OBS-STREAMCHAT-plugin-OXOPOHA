//! Tests: the line vocabulary (`interpret`), the connection lifecycle (`lifecycle`), the
//! translation catalogs (`locales`), shared chat sessions (`shared`) and the room directory
//! (`rooms`).
//!
//! The visible-text tests read Russian, so the process-wide language is switched to Russian once
//! for all of them. English is checked against the catalog files without switching.

mod interpret;
mod lifecycle;
mod locales;
mod rooms;
mod shared;

use std::sync::Once;

use streamchat_core::i18n::{self, Lang};

/// Registers the catalogs and selects Russian. Safe to call from every test.
fn russian() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        crate::register_locales();
        i18n::set_lang(Lang::Ru);
    });
}

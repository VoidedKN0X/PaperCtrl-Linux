// SPDX-License-Identifier: GPL-3.0-only
pub mod away;
pub mod files;
pub mod fprint;
pub mod guard;
pub mod keys;
pub mod lock;
#[allow(dead_code)]
pub mod lockstate;
pub(crate) use crate::intact;
pub mod metadata;
pub mod openwith;
pub mod prefs;
pub mod reset;
pub mod save_as;
pub mod query;
pub mod queue;
pub mod sealed;
pub mod servers;

/// A server was removed from the phone: its queued uploads, cached lists, kept documents and viewed
/// files go too. Everything on the server stays.
pub fn forget_server(id: &str) {
    queue::remove_server(id);
    files::list_clear(id);
    files::offline_clear(id);
    files::clear_viewed();
    metadata::invalidate(id);
    if servers::all().is_empty() {
        // (The copies of a damaged queue have the names of documents.)
        if let Some(d) = queue::index().parent() {
            crate::intact::forget(d);
        }
    }
}

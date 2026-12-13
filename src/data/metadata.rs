// SPDX-License-Identifier: GPL-3.0-only
//! Tags, correspondents, document types and storage paths per server (MetadataRepository.kt), kept
//! for a few minutes so pickers open instantly. A list the account isn't allowed to see just comes
//! back empty.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::api::Client;
use crate::api::models::{NamedObject, Tag};

#[derive(Clone, Debug, Default)]
pub struct Metadata {
    pub tags: Vec<Tag>,
    pub correspondents: Vec<NamedObject>,
    pub document_types: Vec<NamedObject>,
    pub storage_paths: Vec<NamedObject>,
}

impl Metadata {
    pub fn tag(&self, id: i64) -> Option<&Tag> {
        self.tags.iter().find(|t| t.id == id)
    }
    pub fn correspondent(&self, id: Option<i64>) -> Option<&NamedObject> {
        id.and_then(|i| self.correspondents.iter().find(|o| o.id == i))
    }
    pub fn document_type(&self, id: Option<i64>) -> Option<&NamedObject> {
        id.and_then(|i| self.document_types.iter().find(|o| o.id == i))
    }
    pub fn storage_path(&self, id: Option<i64>) -> Option<&NamedObject> {
        id.and_then(|i| self.storage_paths.iter().find(|o| o.id == i))
    }
    pub fn inbox_tags(&self) -> Vec<i64> {
        self.tags.iter().filter(|t| t.is_inbox_tag).map(|t| t.id).collect()
    }
}

static CACHE: Mutex<Option<HashMap<String, (i64, Arc<Metadata>)>>> = Mutex::new(None);
const MAX_AGE_MS: i64 = 5 * 60 * 1000;

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

pub fn cached(server_id: &str) -> Option<Arc<Metadata>> {
    CACHE.lock().ok()?.as_ref()?.get(server_id).map(|(_, m)| m.clone())
}

pub async fn load(client: &Client, force: bool) -> anyhow::Result<Arc<Metadata>> {
    if !force {
        if let Some((at, m)) = CACHE.lock().ok().and_then(|c| c.as_ref().and_then(|m| m.get(&client.server_id).cloned())) {
            if now() - at < MAX_AGE_MS {
                return Ok(m);
            }
        }
    }
    let (t, c, d, s) = tokio::join!(client.tags(), client.correspondents(), client.document_types(), client.storage_paths());
    // Nothing at all came back: the server isn't reachable, so report that instead of empty lists.
    let all_failed = c.is_err() && d.is_err() && s.is_err();
    let t = match t {
        Err(e) if all_failed => return Err(e),
        other => other,
    };
    let sort = |mut v: Vec<NamedObject>| {
        v.sort_by_key(|o| o.name.to_lowercase());
        v
    };
    let mut tags = t.unwrap_or_default();
    tags.sort_by_key(|o| o.name.to_lowercase());
    let m = Arc::new(Metadata { tags, correspondents: sort(c.unwrap_or_default()), document_types: sort(d.unwrap_or_default()), storage_paths: sort(s.unwrap_or_default()) });
    if let Ok(mut g) = CACHE.lock() {
        g.get_or_insert_with(HashMap::new).insert(client.server_id.clone(), (now(), m.clone()));
    }
    Ok(m)
}

pub fn invalidate(server_id: &str) {
    if let Ok(mut g) = CACHE.lock() {
        if let Some(m) = g.as_mut() {
            m.remove(server_id);
        }
    }
}

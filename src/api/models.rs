// SPDX-License-Identifier: GPL-3.0-only
//! What the server sends (Models.kt, Documents.kt, Features.kt), read leniently: unknown fields are
//! ignored, and nulls and missing fields fall back to defaults, so a newer Paperless never breaks the app.

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

/// A field that may be null: null reads as the default.
pub fn nd<'de, D: Deserializer<'de>, T: Default + Deserialize<'de>>(d: D) -> Result<T, D::Error> {
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

/// A number the server may send as a number or a string.
fn num<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    Ok(match Option::<Value>::deserialize(d)? {
        Some(Value::Number(n)) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Some(Value::String(s)) => s.trim().parse().ok(),
        _ => None,
    })
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(bound(deserialize = "T: serde::de::DeserializeOwned"))]
pub struct Page<T> {
    #[serde(default, deserialize_with = "nd")]
    pub count: i64,
    #[serde(default)]
    pub next: Option<String>,
    #[serde(default, deserialize_with = "nd")]
    pub results: Vec<T>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct Tag {
    pub id: i64,
    #[serde(default, deserialize_with = "nd")]
    pub name: String,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub text_color: Option<String>,
    #[serde(default, deserialize_with = "nd")]
    pub is_inbox_tag: bool,
    #[serde(default, deserialize_with = "nd")]
    pub document_count: i64,
}

/// Correspondents, document types and storage paths share these fields.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct NamedObject {
    pub id: i64,
    #[serde(default, deserialize_with = "nd")]
    pub name: String,
    #[serde(default, deserialize_with = "nd")]
    pub document_count: i64,
    /// Storage paths only: the path template.
    #[serde(default)]
    pub path: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct SearchHit {
    #[serde(default)]
    pub score: Option<f64>,
    #[serde(default)]
    pub highlights: Option<String>,
    #[serde(default)]
    pub note_highlights: Option<String>,
    #[serde(default)]
    pub rank: Option<i64>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct CustomFieldValue {
    pub field: i64,
    #[serde(default)]
    pub value: Option<Value>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct DocumentVersion {
    pub id: i64,
    #[serde(default)]
    pub added: Option<String>,
    #[serde(default, rename = "version_label")]
    pub label: Option<String>,
    #[serde(default, deserialize_with = "nd")]
    pub is_root: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct Document {
    pub id: i64,
    #[serde(default, deserialize_with = "nd")]
    pub title: String,
    #[serde(default)]
    pub correspondent: Option<i64>,
    #[serde(default)]
    pub document_type: Option<i64>,
    #[serde(default)]
    pub storage_path: Option<i64>,
    #[serde(default, deserialize_with = "nd")]
    pub tags: Vec<i64>,
    #[serde(default)]
    pub created: Option<String>,
    #[serde(default)]
    pub added: Option<String>,
    #[serde(default)]
    pub modified: Option<String>,
    #[serde(default, rename = "archive_serial_number")]
    pub asn: Option<i64>,
    #[serde(default)]
    pub original_file_name: Option<String>,
    #[serde(default)]
    pub archived_file_name: Option<String>,
    #[serde(default)]
    pub owner: Option<i64>,
    #[serde(default = "yes", deserialize_with = "nd_true")]
    pub user_can_change: bool,
    #[serde(default, deserialize_with = "nd")]
    pub custom_fields: Vec<CustomFieldValue>,
    #[serde(default)]
    pub page_count: Option<i64>,
    #[serde(default)]
    pub mime_type: Option<String>,
    /// OCR text; only on the detail request.
    #[serde(default)]
    pub content: Option<String>,
    /// A list of notes or a count, depending on the request.
    #[serde(default)]
    pub notes: Option<Value>,
    /// View/change users and groups; only with full_perms=true.
    #[serde(default)]
    pub permissions: Option<Value>,
    #[serde(default, rename = "__search_hit__")]
    pub search_hit: Option<SearchHit>,
    /// Paperless-ngx 3: every version of the file, newest first; only on the detail request.
    #[serde(default, deserialize_with = "nd")]
    pub versions: Vec<DocumentVersion>,
}

fn yes() -> bool {
    true
}
fn nd_true<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(Option::<bool>::deserialize(d)?.unwrap_or(true))
}

impl Document {
    pub fn has_archive(&self) -> bool {
        self.archived_file_name.as_deref().is_some_and(|s| !s.trim().is_empty())
    }
    pub fn note_count(&self) -> i64 {
        match &self.notes {
            Some(Value::Array(a)) => a.len() as i64,
            Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
            _ => 0,
        }
    }
    /// yyyy-mm-dd.
    pub fn created_date(&self) -> Option<String> {
        self.created.as_ref().map(|c| c.chars().take(10).collect())
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct CustomField {
    pub id: i64,
    #[serde(default, deserialize_with = "nd")]
    pub name: String,
    #[serde(default = "string_type", deserialize_with = "nd_string_type")]
    pub data_type: String,
    #[serde(default)]
    pub extra_data: Option<Value>,
    #[serde(default, deserialize_with = "nd")]
    pub document_count: i64,
}

fn string_type() -> String {
    "string".into()
}
fn nd_string_type<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(Option::<String>::deserialize(d)?.unwrap_or_else(string_type))
}

impl CustomField {
    /// Select options as (id, label); older servers list plain strings, whose index is the id.
    pub fn select_options(&self) -> Vec<(String, String)> {
        let Some(Value::Array(a)) = self.extra_data.as_ref().and_then(|e| e.get("select_options")) else { return vec![] };
        a.iter()
            .enumerate()
            .filter_map(|(i, e)| match e {
                Value::Object(o) => {
                    let id = match o.get("id")? {
                        Value::String(s) => s.clone(),
                        v => v.to_string(),
                    };
                    let label = o.get("label").and_then(|l| l.as_str()).map(str::to_string).unwrap_or_else(|| id.clone());
                    Some((id, label))
                }
                Value::String(s) => Some((i.to_string(), s.clone())),
                _ => None,
            })
            .collect()
    }
    pub fn default_currency(&self) -> Option<String> {
        self.extra_data.as_ref()?.get("default_currency")?.as_str().map(str::to_string).filter(|s| !s.is_empty())
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct Note {
    pub id: i64,
    #[serde(default, deserialize_with = "nd")]
    pub note: String,
    #[serde(default)]
    pub created: Option<String>,
    #[serde(default)]
    pub user: Option<Value>,
}

impl Note {
    pub fn author(&self) -> Option<String> {
        let u = self.user.as_ref()?.as_object()?;
        let name = [u.get("first_name"), u.get("last_name")].iter().filter_map(|v| v.and_then(|v| v.as_str())).collect::<Vec<_>>().join(" ").trim().to_string();
        if name.is_empty() { u.get("username").and_then(|v| v.as_str()).map(str::to_string) } else { Some(name) }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct HistoryEntry {
    pub id: i64,
    #[serde(default)]
    pub timestamp: Option<String>,
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub changes: Option<Value>,
    #[serde(default)]
    pub actor: Option<Value>,
}

impl HistoryEntry {
    pub fn actor_name(&self) -> Option<String> {
        self.actor.as_ref()?.get("username")?.as_str().map(str::to_string)
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct ShareLink {
    pub id: i64,
    #[serde(default)]
    pub created: Option<String>,
    #[serde(default)]
    pub expiration: Option<String>,
    #[serde(default, deserialize_with = "nd")]
    pub slug: String,
    #[serde(default)]
    pub document: Option<i64>,
    #[serde(default)]
    pub file_version: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct FilterRule {
    pub rule_type: i64,
    #[serde(default)]
    pub value: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct SavedView {
    pub id: i64,
    #[serde(default, deserialize_with = "nd")]
    pub name: String,
    #[serde(default, deserialize_with = "nd")]
    pub show_on_dashboard: bool,
    #[serde(default, deserialize_with = "nd")]
    pub show_in_sidebar: bool,
    #[serde(default)]
    pub sort_field: Option<String>,
    #[serde(default, deserialize_with = "nd")]
    pub sort_reverse: bool,
    #[serde(default, deserialize_with = "nd")]
    pub filter_rules: Vec<FilterRule>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct Suggestions {
    #[serde(default, deserialize_with = "nd")]
    pub correspondents: Vec<i64>,
    #[serde(default, deserialize_with = "nd")]
    pub tags: Vec<i64>,
    #[serde(default, deserialize_with = "nd")]
    pub document_types: Vec<i64>,
    #[serde(default, deserialize_with = "nd")]
    pub storage_paths: Vec<i64>,
    #[serde(default, deserialize_with = "nd")]
    pub dates: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct User {
    pub id: i64,
    #[serde(default, deserialize_with = "nd")]
    pub username: String,
    #[serde(default)]
    pub first_name: Option<String>,
    #[serde(default)]
    pub last_name: Option<String>,
    #[serde(default, deserialize_with = "nd")]
    pub is_staff: bool,
    #[serde(default, deserialize_with = "nd")]
    pub is_superuser: bool,
}

impl User {
    pub fn display_name(&self) -> String {
        let n = [self.first_name.as_deref(), self.last_name.as_deref()].iter().flatten().copied().collect::<Vec<_>>().join(" ").trim().to_string();
        if n.is_empty() { self.username.clone() } else { n }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct Group {
    pub id: i64,
    #[serde(default, deserialize_with = "nd")]
    pub name: String,
}

/// Who may see and change an object.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Permissions {
    pub view_users: Vec<i64>,
    pub view_groups: Vec<i64>,
    pub change_users: Vec<i64>,
    pub change_groups: Vec<i64>,
}

impl Permissions {
    pub fn from(v: Option<&Value>) -> Permissions {
        let ids = |kind: &str, who: &str| -> Vec<i64> {
            v.and_then(|v| v.get(kind)).and_then(|k| k.get(who)).and_then(|a| a.as_array()).map(|a| a.iter().filter_map(|e| e.as_i64().or_else(|| e.get("id").and_then(|i| i.as_i64()))).collect()).unwrap_or_default()
        };
        Permissions { view_users: ids("view", "users"), view_groups: ids("view", "groups"), change_users: ids("change", "users"), change_groups: ids("change", "groups") }
    }
    pub fn to_json(&self) -> Value {
        serde_json::json!({
            "view": {"users": self.view_users, "groups": self.view_groups},
            "change": {"users": self.change_users, "groups": self.change_groups},
        })
    }
}

/// GET /api/ui_settings/: who you are, your permissions and the server's UI settings.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct UiSettings {
    #[serde(default, deserialize_with = "nd")]
    pub user: User,
    #[serde(default, deserialize_with = "nd")]
    pub settings: Value,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct ShareBundle {
    pub id: i64,
    #[serde(default)]
    pub created: Option<String>,
    #[serde(default)]
    pub expiration: Option<String>,
    #[serde(default, deserialize_with = "nd")]
    pub slug: String,
    #[serde(default)]
    pub file_version: Option<String>,
    /// pending, processing, ready or failed.
    #[serde(default, deserialize_with = "nd")]
    pub status: String,
    #[serde(default, deserialize_with = "num")]
    pub size_bytes: Option<i64>,
    #[serde(default)]
    pub last_error: Option<Value>,
    #[serde(default, deserialize_with = "nd")]
    pub documents: Vec<i64>,
    #[serde(default, deserialize_with = "nd")]
    pub document_count: i64,
}

impl ShareBundle {
    pub fn is_ready(&self) -> bool {
        self.status == "ready"
    }
    pub fn is_failed(&self) -> bool {
        self.status == "failed"
    }
    pub fn is_building(&self) -> bool {
        self.status == "pending" || self.status == "processing"
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskState {
    Pending,
    Running,
    Success,
    Failure,
}

/// A consumption task, read the same way from API 9 (upper-case states, "result") and 10 ("result_data").
#[derive(Clone, Debug, PartialEq)]
pub struct TaskStatus {
    pub state: TaskState,
    pub document_id: Option<i64>,
    pub message: Option<String>,
    pub duplicate_of: Option<String>,
    /// The document this file is a copy of is in Paperless' trash.
    pub in_trash: bool,
}

impl TaskStatus {
    /// It wasn't added because Paperless has this very file already, and not in its trash. Holds the number
    /// of that document when it's known.
    pub fn already_there(&self) -> Option<Option<i64>> {
        if self.state != TaskState::Failure || self.in_trash {
            return None;
        }
        if let Some(d) = &self.duplicate_of {
            return Some(d.parse().ok());
        }
        // Paperless 2: "Not consuming a.pdf: It is a duplicate of Some title (#12)."
        let m = self.message.as_deref()?;
        let (_, rest) = m.split_once("It is a duplicate of ")?;
        Some(rest.rsplit_once("(#").and_then(|(_, n)| n.split(')').next()).and_then(|n| n.parse().ok()))
    }
}

fn s(v: &Value, k: &str) -> Option<String> {
    match v.get(k)? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

pub fn parse_task(t: &Value) -> TaskStatus {
    let state = match s(t, "status").map(|x| x.to_lowercase()).as_deref() {
        Some("success") => TaskState::Success,
        Some("failure") | Some("revoked") => TaskState::Failure,
        Some("started") | Some("retry") => TaskState::Running,
        _ => TaskState::Pending,
    };
    let data = t.get("result_data").filter(|d| d.is_object());
    let doc_id = t
        .get("related_document_ids")
        .and_then(|a| a.as_array())
        .and_then(|a| a.first())
        .and_then(|v| v.as_i64())
        .or_else(|| s(t, "related_document").and_then(|x| x.parse().ok()))
        .or_else(|| data.and_then(|d| d.get("document_id")).and_then(|v| v.as_i64()));
    let reason = data.and_then(|d| s(d, "error_message").or_else(|| s(d, "reason")));
    let duplicate_of = if reason.is_none() { data.and_then(|d| s(d, "duplicate_of")) } else { None };
    let message = reason.or_else(|| if duplicate_of.is_none() { s(t, "result") } else { None });
    let in_trash = data.and_then(|d| d.get("duplicate_in_trash")).and_then(|b| b.as_bool()).unwrap_or(false) || message.as_deref().is_some_and(|m| m.contains("is in the trash"));
    TaskStatus { state, document_id: doc_id, message: message.map(|m| m.chars().take(500).collect()), duplicate_of, in_trash }
}

/// A consume task that failed and that nobody has dismissed yet.
#[derive(Clone, Debug, PartialEq)]
pub struct FailedImport {
    pub id: i64,
    pub task_id: String,
    pub file_name: Option<String>,
    pub created: Option<String>,
    pub message: Option<String>,
    pub duplicate_of: Option<String>,
}

pub fn task_file_name(t: &Value) -> Option<String> {
    t.get("input_data").and_then(|d| s(d, "filename")).or_else(|| s(t, "task_file_name"))
}

pub fn parse_failed_import(t: &Value) -> Option<FailedImport> {
    let id = t.get("id")?.as_i64()?;
    let task_id = s(t, "task_id")?;
    let st = parse_task(t);
    if st.state != TaskState::Failure {
        return None;
    }
    Some(FailedImport { id, task_id, file_name: task_file_name(t), created: s(t, "date_created"), message: st.message, duplicate_of: st.duplicate_of })
}

/// What the server's version offers (Features.kt).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ServerFeatures {
    pub versions: bool,
    pub bundles: bool,
    pub remove_password: bool,
    pub duplicates_filter: bool,
    pub barcode_search: bool,
}

pub fn version_numbers(v: Option<&str>) -> Option<Vec<i64>> {
    let v = v?.trim().trim_start_matches('v');
    let n: Vec<i64> = v.split(['.', '-']).filter_map(|x| x.parse().ok()).collect();
    (!n.is_empty()).then_some(n)
}

/// True when `v` is `want` or newer. An unknown version is never "at least" anything.
pub fn version_at_least(v: Option<&str>, want: &[i64]) -> bool {
    let Some(have) = version_numbers(v) else { return false };
    for (i, w) in want.iter().enumerate() {
        let h = have.get(i).copied().unwrap_or(0);
        if h != *w {
            return h > *w;
        }
    }
    true
}

pub fn server_features(api: u32, version: Option<&str>) -> ServerFeatures {
    let three = api >= 10 || version_at_least(version, &[3]);
    ServerFeatures { versions: three, bundles: three, remove_password: three, duplicates_filter: version_at_least(version, &[3, 2]), barcode_search: version_at_least(version, &[3, 3]) }
}

/// What a server can do to a document's pages (PageEdit.kt).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageEditSupport {
    /// edit_pdf is there: reorder and per-page rotation work.
    pub edit_pdf: bool,
    /// Paperless-ngx 3+: every change goes through a consume task (2.x edits the file in place).
    pub consumes_edits: bool,
}

pub fn page_edit_support(api: u32, version: Option<&str>) -> PageEditSupport {
    let three = api >= 10 || version_at_least(version, &[3]);
    PageEditSupport { edit_pdf: three || version_at_least(version, &[2, 18]), consumes_edits: three }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FoundKind {
    Document,
    Tag,
    Correspondent,
    Type,
    Path,
    View,
    Field,
}

/// One thing the server's global search found by name.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub kind: FoundKind,
    pub id: i64,
    pub name: String,
}

pub fn parse_global_search(j: &Value) -> Vec<Found> {
    let list = |key: &str, kind: FoundKind, name_key: &str| -> Vec<Found> {
        j.get(key)
            .and_then(|a| a.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|o| {
                        let id = o.get("id")?.as_i64()?;
                        let name = o.get(name_key)?.as_str()?.trim().to_string();
                        (!name.is_empty()).then_some(Found { kind, id, name })
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut out = list("documents", FoundKind::Document, "title");
    out.extend(list("saved_views", FoundKind::View, "name"));
    out.extend(list("tags", FoundKind::Tag, "name"));
    out.extend(list("correspondents", FoundKind::Correspondent, "name"));
    out.extend(list("document_types", FoundKind::Type, "name"));
    out.extend(list("storage_paths", FoundKind::Path, "name"));
    out.extend(list("custom_fields", FoundKind::Field, "name"));
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct FileTypeCount {
    pub mime_type: String,
    pub count: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Statistics {
    pub documents_total: i64,
    pub documents_inbox: Option<i64>,
    pub inbox_tag: Option<i64>,
    pub file_types: Vec<FileTypeCount>,
    pub character_count: i64,
    pub tag_count: i64,
    pub correspondent_count: i64,
    pub document_type_count: i64,
    pub storage_path_count: i64,
    pub current_asn: Option<i64>,
}

pub fn parse_statistics(j: &Value) -> Statistics {
    let int = |k: &str| -> Option<i64> {
        match j.get(k)? {
            Value::Number(n) => n.as_f64().map(|f| f as i64),
            Value::String(s) => s.parse::<f64>().ok().map(|f| f as i64),
            _ => None,
        }
    };
    let mut types: Vec<FileTypeCount> = j
        .get("document_file_type_counts")
        .and_then(|a| a.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|o| {
                    let mime = o.get("mime_type")?.as_str()?.to_string();
                    let count = match o.get("mime_type_count") {
                        Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
                        Some(Value::String(s)) => s.parse().unwrap_or(0),
                        _ => 0,
                    };
                    Some(FileTypeCount { mime_type: mime, count })
                })
                .collect()
        })
        .unwrap_or_default();
    types.sort_by(|a, b| b.count.cmp(&a.count));
    Statistics {
        documents_total: int("documents_total").unwrap_or(0),
        documents_inbox: int("documents_inbox"),
        inbox_tag: int("inbox_tag"),
        file_types: types,
        character_count: int("character_count").unwrap_or(0),
        tag_count: int("tag_count").unwrap_or(0),
        correspondent_count: int("correspondent_count").unwrap_or(0),
        document_type_count: int("document_type_count").unwrap_or(0),
        storage_path_count: int("storage_path_count").unwrap_or(0),
        current_asn: int("current_asn").filter(|a| *a > 0),
    }
}

/// Metadata a new document can be given when it's uploaded. None / empty = let Paperless decide.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct UploadMeta {
    pub title: Option<String>,
    /// yyyy-mm-dd.
    pub created: Option<String>,
    pub correspondent: Option<i64>,
    #[serde(rename = "documentType")]
    pub document_type: Option<i64>,
    #[serde(rename = "storagePath")]
    pub storage_path: Option<i64>,
    pub tags: Vec<i64>,
    pub asn: Option<i64>,
}

impl UploadMeta {
    pub fn is_empty(&self) -> bool {
        self.title.as_deref().is_none_or(|t| t.trim().is_empty())
            && self.created.is_none()
            && self.correspondent.is_none()
            && self.document_type.is_none()
            && self.storage_path.is_none()
            && self.tags.is_empty()
            && self.asn.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(version_at_least(Some("v3.3.4"), &[3, 3]));
        assert!(!version_at_least(Some("2.20.1"), &[3]));
        assert!(version_at_least(Some("2.18.0"), &[2, 18]));
        assert!(!version_at_least(None, &[1]));
        let f = server_features(9, Some("3.2.0"));
        assert!(f.versions && f.duplicates_filter && !f.barcode_search);
    }

    #[test]
    fn tasks() {
        let t = serde_json::json!({"status": "FAILURE", "result": "boom", "task_id": "x", "id": 4, "task_file_name": "a.pdf"});
        let f = parse_failed_import(&t).unwrap();
        assert_eq!(f.message.as_deref(), Some("boom"));
        assert_eq!(f.file_name.as_deref(), Some("a.pdf"));
        let t = serde_json::json!({"status": "failure", "result_data": {"duplicate_of": 12}});
        assert_eq!(parse_task(&t).duplicate_of.as_deref(), Some("12"));
        let t = serde_json::json!({"status": "SUCCESS", "related_document": "42"});
        assert_eq!(parse_task(&t).document_id, Some(42));
    }

    #[test]
    fn already_in_paperless() {
        let failed = |v: Value| parse_task(&serde_json::json!({"status": "FAILURE", "result": v})).already_there();
        assert_eq!(failed("a.pdf: Not consuming a.pdf: It is a duplicate of Bill (#3) of May (#12).".into()), Some(Some(12)));
        assert_eq!(failed("Not consuming a.pdf: It is a duplicate of Bill (#12). Note: existing document is in the trash.".into()), None);
        assert_eq!(failed("Not consuming a.pdf: It is a duplicate of Bill".into()), Some(None));
        assert_eq!(failed("boom".into()), None);
        let new = |d: Value| parse_task(&serde_json::json!({"status": "failure", "result_data": d})).already_there();
        assert_eq!(new(serde_json::json!({"duplicate_of": 12})), Some(Some(12)));
        assert_eq!(new(serde_json::json!({"duplicate_of": 12, "duplicate_in_trash": true})), None);
        let ok = parse_task(&serde_json::json!({"status": "success", "result_data": {"duplicate_of": 12, "document_id": 13}}));
        assert_eq!((ok.already_there(), ok.document_id), (None, Some(13)));
    }

    #[test]
    fn lenient_document() {
        let d: Document = serde_json::from_value(serde_json::json!({"id": 1, "title": null, "tags": null, "user_can_change": null})).unwrap();
        assert_eq!(d.title, "");
        assert!(d.user_can_change);
    }
}

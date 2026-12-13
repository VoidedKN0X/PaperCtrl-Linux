// SPDX-License-Identifier: GPL-3.0-only
//! The Paperless-ngx calls PaperCtrl makes (PaperlessApi.kt, Documents.kt, Features.kt, PageEdit.kt).

use std::path::Path;

use anyhow::Result;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::models::*;
use super::{Client, Kind, PaperlessError};

/// Fields the lists need; leaving out the OCR text keeps pages small.
const LIST_FIELDS: &str = "id,title,correspondent,document_type,storage_path,tags,created,added,modified,archive_serial_number,original_file_name,archived_file_name,owner,user_can_change,custom_fields,page_count,mime_type,notes";

fn from<T: DeserializeOwned>(v: Value) -> Result<T> {
    serde_json::from_value(v).map_err(|_| PaperlessError::new(Kind::NotPaperless).into())
}

fn list_of(v: &Value) -> Option<&Vec<Value>> {
    match v {
        Value::Array(a) => Some(a),
        Value::Object(o) => o.get("results").and_then(|r| r.as_array()),
        _ => None,
    }
}

impl Client {
    /// Reads every page of a list endpoint. Page numbers are used rather than "next", whose host may be
    /// the proxy's internal one.
    pub async fn list_all<T: DeserializeOwned>(&self, path: &str, page_size: usize) -> Result<Vec<T>> {
        let mut all = vec![];
        let mut page = 1;
        loop {
            let j = self.get(path, &[("page_size", page_size.to_string()), ("page", page.to_string())]).await?;
            // Some list endpoints answer with a bare array.
            if j.is_array() {
                return from(j);
            }
            let p: Page<T> = from(j)?;
            let n = p.results.len();
            all.extend(p.results);
            if n < page_size || all.len() as i64 >= p.count || p.next.is_none() {
                return Ok(all);
            }
            page += 1;
        }
    }

    pub async fn tags(&self) -> Result<Vec<Tag>> {
        self.list_all("tags/", 500).await
    }
    pub async fn correspondents(&self) -> Result<Vec<NamedObject>> {
        self.list_all("correspondents/", 500).await
    }
    pub async fn document_types(&self) -> Result<Vec<NamedObject>> {
        self.list_all("document_types/", 500).await
    }
    pub async fn storage_paths(&self) -> Result<Vec<NamedObject>> {
        self.list_all("storage_paths/", 500).await
    }
    pub async fn saved_views(&self) -> Result<Vec<SavedView>> {
        self.list_all("saved_views/", 500).await
    }
    pub async fn custom_fields(&self) -> Result<Vec<CustomField>> {
        self.list_all("custom_fields/", 500).await
    }
    pub async fn users(&self) -> Vec<User> {
        self.list_all("users/", 500).await.unwrap_or_default()
    }
    pub async fn groups(&self) -> Vec<Group> {
        self.list_all("groups/", 500).await.unwrap_or_default()
    }
    /// Raw objects of a list (Organise edits fields the typed models don't carry).
    pub async fn objects(&self, path: &str) -> Result<Vec<Value>> {
        self.list_all(path, 500).await
    }

    pub async fn ui_settings(&self) -> Result<UiSettings> {
        from(self.get("ui_settings/", &[]).await?)
    }

    /// The next archive serial number nobody uses yet.
    pub async fn next_asn(&self) -> Result<Option<i64>> {
        Ok(self.get("documents/next_asn/", &[]).await?.as_i64())
    }

    /// A document's title, for the "document added" notification.
    pub async fn document_title(&self, id: i64) -> Option<String> {
        self.get(&format!("documents/{id}/"), &[("fields", "id,title".into())]).await.ok()?.get("title")?.as_str().map(str::to_string)
    }

    pub async fn documents(&self, params: &[(String, String)], page: i64, page_size: i64) -> Result<Page<Document>> {
        let mut q: Vec<(&str, String)> = params.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        q.push(("page", page.to_string()));
        q.push(("page_size", page_size.to_string()));
        let fields = if params.iter().any(|(k, _)| k == "query") { format!("{LIST_FIELDS},__search_hit__") } else { LIST_FIELDS.to_string() };
        q.push(("fields", fields));
        from(self.get("documents/", &q).await?)
    }

    pub async fn document(&self, id: i64, full_perms: bool) -> Result<Document> {
        let q: Vec<(&str, String)> = if full_perms { vec![("full_perms", "true".into())] } else { vec![] };
        from(self.get(&format!("documents/{id}/"), &q).await?)
    }

    pub async fn update_document(&self, id: i64, patch: &Value) -> Result<Document> {
        from(self.patch(&format!("documents/{id}/"), patch).await?)
    }

    pub async fn notes(&self, id: i64) -> Result<Vec<Note>> {
        from(self.get(&format!("documents/{id}/notes/"), &[]).await?)
    }
    pub async fn add_note(&self, id: i64, text: &str) -> Result<Vec<Note>> {
        from(self.post(&format!("documents/{id}/notes/"), &json!({"note": text})).await?)
    }
    pub async fn delete_note(&self, id: i64, note: i64) -> Result<Vec<Note>> {
        let url = self.url(&format!("documents/{id}/notes/"), &[("id", note.to_string())]);
        from(self.execute(self.request(reqwest::Method::DELETE, url, false)).await?)
    }
    pub async fn history(&self, id: i64) -> Result<Vec<HistoryEntry>> {
        from(self.get(&format!("documents/{id}/history/"), &[]).await?)
    }
    pub async fn suggestions(&self, id: i64) -> Result<Suggestions> {
        from(self.get(&format!("documents/{id}/suggestions/"), &[]).await?)
    }
    pub async fn share_links(&self, id: i64) -> Result<Vec<ShareLink>> {
        from(self.get(&format!("documents/{id}/share_links/"), &[]).await?)
    }
    pub async fn create_share_link(&self, id: i64, expiration: Option<String>, original: bool) -> Result<ShareLink> {
        from(self.post("share_links/", &json!({"document": id, "expiration": expiration, "file_version": if original { "original" } else { "archive" }})).await?)
    }
    pub async fn delete_share_link(&self, link: i64) -> Result<()> {
        self.delete(&format!("share_links/{link}/")).await.map(|_| ())
    }
    pub async fn autocomplete(&self, term: &str) -> Vec<String> {
        match self.get("search/autocomplete/", &[("term", term.to_string()), ("limit", "8".into())]).await {
            Ok(v) => serde_json::from_value(v).unwrap_or_default(),
            Err(_) => vec![],
        }
    }

    /// documents/bulk_edit/ with one of Paperless' methods (set_correspondent, modify_tags, …).
    pub async fn bulk_edit(&self, ids: &[i64], method: &str, parameters: Value) -> Result<()> {
        self.post("documents/bulk_edit/", &json!({"documents": ids, "method": method, "parameters": parameters})).await.map(|_| ())
    }

    /// Document operations that moved to their own endpoints in API 10 (documents/delete/, rotate/,
    /// merge/, reprocess/); older servers take them as bulk_edit methods.
    pub async fn document_operation(&self, op: &str, ids: &[i64], extra: Value) -> Result<()> {
        if self.api_version >= 10 {
            let mut body = json!({"documents": ids});
            if let (Some(b), Some(e)) = (body.as_object_mut(), extra.as_object()) {
                for (k, v) in e {
                    b.insert(k.clone(), v.clone());
                }
            }
            self.post(&format!("documents/{op}/"), &body).await.map(|_| ())
        } else {
            self.bulk_edit(ids, op, if extra.is_object() { extra } else { json!({}) }).await
        }
    }

    /// documents/bulk_download/: a zip of the documents, into `target`.
    pub async fn bulk_download(&self, ids: &[i64], target: &Path) -> Result<()> {
        let req = self.request(reqwest::Method::POST, self.url("documents/bulk_download/", &[]), true).header("Accept", "*/*").json(&json!({"documents": ids, "content": "archive", "compression": "deflated"}));
        let resp = req.send().await?;
        if !resp.status().is_success() {
            let code = resp.status().as_u16();
            let body = resp.text().await.unwrap_or_default();
            return Err(super::error_for(code, &body).into());
        }
        let bytes = resp.bytes().await?;
        if let Some(d) = target.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(target, &bytes)?;
        Ok(())
    }

    pub async fn trash(&self, page: i64) -> Result<Page<Document>> {
        from(self.get("trash/", &[("page", page.to_string()), ("page_size", "50".into())]).await?)
    }
    pub async fn trash_action(&self, action: &str, ids: Option<&[i64]>) -> Result<()> {
        let mut body = json!({"action": action});
        if let Some(i) = ids {
            body["documents"] = json!(i);
        }
        self.post("trash/", &body).await.map(|_| ())
    }

    /// Creates or changes a tag, correspondent, document type, storage path, custom field or saved view.
    pub async fn save_object(&self, path: &str, id: Option<i64>, body: &Value) -> Result<Value> {
        match id {
            None => self.post(&format!("{path}/"), body).await,
            Some(i) => self.patch(&format!("{path}/{i}/"), body).await,
        }
    }
    pub async fn delete_object(&self, path: &str, id: i64) -> Result<()> {
        self.delete(&format!("{path}/{id}/")).await.map(|_| ())
    }

    /// Uploads a file for Paperless to consume and returns the consumption task's id. `progress` gets the
    /// bytes sent so far and the total.
    pub async fn post_document(&self, data: Vec<u8>, file_name: &str, mime: &str, meta: &UploadMeta, progress: impl Fn(u64, u64) + Send + Sync + 'static) -> Result<String> {
        let total = data.len() as u64;
        let part = reqwest::multipart::Part::stream_with_length(progress_body(data, progress), total).file_name(file_name.to_string()).mime_str(mime).unwrap_or_else(|_| reqwest::multipart::Part::bytes(vec![]));
        let mut form = reqwest::multipart::Form::new().part("document", part);
        if let Some(t) = meta.title.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
            form = form.text("title", t.to_string());
        }
        // Noon, so the date stays the same in any server time zone.
        if let Some(c) = &meta.created {
            form = form.text("created", format!("{c}T12:00:00"));
        }
        if let Some(c) = meta.correspondent {
            form = form.text("correspondent", c.to_string());
        }
        if let Some(c) = meta.document_type {
            form = form.text("document_type", c.to_string());
        }
        if let Some(c) = meta.storage_path {
            form = form.text("storage_path", c.to_string());
        }
        for t in &meta.tags {
            form = form.text("tags", t.to_string());
        }
        if let Some(a) = meta.asn {
            form = form.text("archive_serial_number", a.to_string());
        }
        let j = self.execute(self.request(reqwest::Method::POST, self.url("documents/post_document/", &[]), true).multipart(form)).await?;
        j.as_str().filter(|s| !s.trim().is_empty()).map(str::to_string).ok_or_else(|| PaperlessError::new(Kind::NoUploadTask).into())
    }

    /// The consumption task with `task_id`, or None if the server doesn't list it (yet).
    pub async fn task(&self, task_id: &str) -> Result<Option<TaskStatus>> {
        let j = self.get("tasks/", &[("task_id", task_id.to_string())]).await?;
        Ok(list_of(&j).and_then(|l| l.iter().find(|t| t.get("task_id").and_then(|x| x.as_str()) == Some(task_id))).map(parse_task))
    }

    /// Imports (consume tasks) that failed and haven't been dismissed. API 10 pages the task list and
    /// filters by status on the server; API 9 answers with one plain list, which is filtered here.
    pub async fn failed_imports(&self) -> Result<Vec<FailedImport>> {
        let mut out: Vec<FailedImport> = vec![];
        let mut page = 1;
        while page <= 10 {
            let q: Vec<(&str, String)> = if self.api_version >= 10 {
                vec![("task_type", "consume_file".into()), ("status", "failure".into()), ("acknowledged", "false".into()), ("page_size", "100".into()), ("page", page.to_string())]
            } else {
                vec![("task_name", "consume_file".into()), ("acknowledged", "false".into())]
            };
            let j = self.get("tasks/", &q).await?;
            let Some(list) = list_of(&j) else { break };
            for t in list {
                if let Some(f) = parse_failed_import(t) {
                    if !out.iter().any(|o| o.id == f.id) {
                        out.push(f);
                    }
                }
            }
            let more = j.get("next").and_then(|n| n.as_str()).is_some_and(|n| !n.is_empty());
            if !more || list.is_empty() {
                break;
            }
            page += 1;
        }
        Ok(out)
    }

    /// Marks the tasks with these row ids as seen, which takes them off the list for everyone.
    pub async fn acknowledge_tasks(&self, ids: &[i64]) -> Result<()> {
        self.post("tasks/acknowledge/", &json!({"tasks": ids})).await.map(|_| ())
    }

    /// Paperless opens the PDF with `password` and saves the unprotected file as a new version.
    pub async fn remove_password(&self, id: i64, password: &str) -> Result<()> {
        self.post("documents/remove_password/", &json!({"documents": [id], "password": password, "update_document": true, "include_metadata": true})).await.map(|_| ())
    }

    /// True when the server says e-mail is set up; None when it doesn't say.
    pub async fn email_enabled(&self) -> Result<Option<bool>> {
        Ok(self.ui_settings().await?.settings.get("email_enabled").and_then(|v| v.as_bool()))
    }

    pub async fn email_documents(&self, ids: &[i64], addresses: &str, subject: &str, message: &str, archive: bool) -> Result<()> {
        self.post("documents/email/", &json!({"documents": ids, "addresses": addresses, "subject": subject, "message": message, "use_archive_version": archive})).await.map(|_| ())
    }

    /// Uploads a file as a new version of document `id`; returns the consume task's id.
    pub async fn upload_version(&self, id: i64, data: Vec<u8>, file_name: &str, mime: &str, label: Option<&str>) -> Result<String> {
        let part = reqwest::multipart::Part::bytes(data).file_name(file_name.to_string()).mime_str(mime).unwrap_or_else(|_| reqwest::multipart::Part::bytes(vec![]));
        let mut form = reqwest::multipart::Form::new().part("document", part);
        if let Some(l) = label.map(str::trim).filter(|l| !l.is_empty()) {
            form = form.text("version_label", l.chars().take(64).collect::<String>());
        }
        let j = self.execute(self.request(reqwest::Method::POST, self.url(&format!("documents/{id}/update_version/"), &[]), true).multipart(form)).await?;
        j.as_str().filter(|s| !s.trim().is_empty()).map(str::to_string).ok_or_else(|| PaperlessError::new(Kind::NoUploadTask).into())
    }

    pub async fn label_version(&self, id: i64, version: i64, label: Option<&str>) -> Result<()> {
        let v = label.map(str::trim).filter(|l| !l.is_empty()).map(|l| l.chars().take(64).collect::<String>());
        self.patch(&format!("documents/{id}/versions/{version}/"), &json!({"version_label": v})).await.map(|_| ())
    }

    pub async fn delete_version(&self, id: i64, version: i64) -> Result<()> {
        self.delete(&format!("documents/{id}/versions/{version}/")).await.map(|_| ())
    }

    /// The OCR text of one version.
    pub async fn version_content(&self, id: i64, version: i64) -> Result<Option<String>> {
        Ok(self.get(&format!("documents/{id}/"), &[("version", version.to_string()), ("fields", "id,content".into())]).await?.get("content").and_then(|c| c.as_str()).map(str::to_string))
    }

    pub async fn share_bundles(&self) -> Result<Vec<ShareBundle>> {
        self.list_all("share_link_bundles/", 100).await
    }
    pub async fn create_share_bundle(&self, ids: &[i64], expiration_days: Option<i64>, original: bool) -> Result<ShareBundle> {
        from(self.post("share_link_bundles/", &json!({"document_ids": ids, "expiration_days": expiration_days, "file_version": if original { "original" } else { "archive" }})).await?)
    }
    pub async fn rebuild_share_bundle(&self, id: i64) -> Result<()> {
        self.post(&format!("share_link_bundles/{id}/rebuild/"), &json!({})).await.map(|_| ())
    }
    pub async fn delete_share_bundle(&self, id: i64) -> Result<()> {
        self.delete(&format!("share_link_bundles/{id}/")).await.map(|_| ())
    }

    /// search/?query=…: documents by title and labels by name. Needs at least three characters.
    pub async fn global_search(&self, query: &str) -> Result<Vec<Found>> {
        let q = query.trim();
        if q.chars().count() < 3 {
            return Ok(vec![]);
        }
        Ok(parse_global_search(&self.get("search/", &[("query", q.to_string()), ("db_only", "true".into())]).await?))
    }

    pub async fn statistics(&self) -> Result<Statistics> {
        Ok(parse_statistics(&self.get("statistics/", &[]).await?))
    }

    /// edit_pdf: `update` writes the result back to this document (one output only); otherwise every
    /// output doc becomes a new document and `delete_original` removes this one once they're in.
    pub async fn edit_pdf(&self, id: i64, ops: &[PageOp], update: bool, delete_original: bool) -> Result<()> {
        let operations: Vec<Value> = ops
            .iter()
            .map(|op| {
                let mut o = json!({"page": op.page});
                let r = ((op.rotate % 360) + 360) % 360;
                if r != 0 {
                    o["rotate"] = json!(r);
                }
                if op.doc != 0 {
                    o["doc"] = json!(op.doc);
                }
                o
            })
            .collect();
        let params = json!({"operations": operations, "update_document": update, "delete_original": delete_original, "include_metadata": true});
        if self.api_version >= 10 {
            let mut body = params;
            body["documents"] = json!([id]);
            self.post("documents/edit_pdf/", &body).await.map(|_| ())
        } else {
            self.bulk_edit(&[id], "edit_pdf", params).await
        }
    }

    pub async fn delete_pages(&self, id: i64, pages: &[i64]) -> Result<()> {
        self.bulk_edit(&[id], "delete_pages", json!({"pages": pages})).await
    }

    /// `groups` like "1-2,3,4-5", one new document per group.
    pub async fn split_document(&self, id: i64, groups: &str, delete_originals: bool) -> Result<()> {
        self.bulk_edit(&[id], "split", json!({"pages": groups, "delete_originals": delete_originals})).await
    }

    /// Consume tasks for files Paperless made from document `doc` while editing its pages: their
    /// temporary files are named after the document ("12_edited.pdf", "12_1-3.pdf").
    pub async fn page_edit_tasks(&self, doc: i64) -> Result<Vec<(String, TaskStatus)>> {
        let q: Vec<(&str, String)> = if self.api_version >= 10 {
            vec![("task_type", "consume_file".into()), ("name", format!("{doc}_")), ("acknowledged", "false".into()), ("page_size", "100".into())]
        } else {
            vec![("task_name", "consume_file".into()), ("name", format!("{doc}_")), ("acknowledged", "false".into())]
        };
        let j = self.get("tasks/", &q).await?;
        let prefix = format!("{doc}_");
        Ok(list_of(&j)
            .map(|l| {
                l.iter()
                    .filter_map(|t| {
                        let id = t.get("task_id")?.as_str()?.to_string();
                        let name = task_file_name(t)?;
                        (name.starts_with(&prefix) && name.to_lowercase().ends_with(".pdf")).then(|| (id, parse_task(t)))
                    })
                    .collect()
            })
            .unwrap_or_default())
    }

    /// The download URL of a document's file.
    pub fn download_url(&self, id: i64, original: bool, version: Option<i64>) -> url::Url {
        let mut q: Vec<(&str, String)> = vec![];
        if original {
            q.push(("original", "true".into()));
        }
        if let Some(v) = version {
            q.push(("version", v.to_string()));
        }
        self.url(&format!("documents/{id}/download/"), &q)
    }

    pub async fn thumbnail(&self, id: i64) -> Result<Vec<u8>> {
        self.bytes(&format!("documents/{id}/thumb/"), &[]).await
    }
}

/// One page of the new PDF: `page` is the 1-based page in the current file, `doc` the output document.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageOp {
    pub page: i64,
    pub rotate: i64,
    pub doc: i64,
}

/// A request body stream that reports how much has been sent.
fn progress_body(data: Vec<u8>, progress: impl Fn(u64, u64) + Send + Sync + 'static) -> reqwest::Body {
    let total = data.len() as u64;
    let chunks: Vec<Vec<u8>> = data.chunks(64 * 1024).map(|c| c.to_vec()).collect();
    let mut sent = 0u64;
    let stream = futures_util::stream::iter(chunks.into_iter().map(move |c| {
        sent += c.len() as u64;
        progress(sent, total);
        Ok::<_, std::io::Error>(c)
    }));
    reqwest::Body::wrap_stream(stream)
}

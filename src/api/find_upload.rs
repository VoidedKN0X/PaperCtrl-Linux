// SPDX-License-Identifier: GPL-3.0-only
//! Whether an upload the server didn't answer arrived all the same (FindUpload.kt): Paperless 3 makes a second document
//! of the same file, so it is looked for before it is sent again.

use anyhow::Result;
use gtk::glib;
use serde_json::Value;

use super::docs::list_of;
use super::{Client, Kind, PaperlessError};

/// What the server knows of an upload that it didn't answer.
#[derive(Clone, Debug, PartialEq)]
pub enum Arrived {
    /// It is being processed, or was, by this task.
    Task(String),
    /// It is in Paperless: its number and title.
    Document(i64, Option<String>),
    /// Nothing of it is there.
    No,
    /// What the server says doesn't settle it.
    Unclear,
}

/// A row of the tasks list. `created` is the server's time in seconds, None when it isn't there or can't be read.
#[derive(Clone, Debug, PartialEq)]
struct TaskRow {
    id: String,
    file_name: Option<String>,
    created: Option<i64>,
}

const PAGE: usize = 100;
const MAX_PAGES: usize = 5;

/// The checksums Paperless keeps of an original: SHA-256 since version 3, MD5 before.
pub fn sums(data: &[u8]) -> Vec<String> {
    [glib::ChecksumType::Sha256, glib::ChecksumType::Md5]
        .into_iter()
        .filter_map(|k| {
            let mut c = glib::Checksum::new(k)?;
            c.update(data);
            c.string()
        })
        .collect()
}

impl Client {
    /// Whether the upload of `file_name`, whose sending began at `sent_at` (this phone's time, in seconds), arrived. `sums` are
    /// [sums] of what was sent, `others` the tasks that belong to other uploads. The server's clock counts, not the phone's.
    pub async fn find_upload(&self, sent_at: i64, file_name: &str, sums: &[String], others: &[String]) -> Result<Arrived> {
        match self.look_for(sent_at, file_name, sums, others).await {
            // This account may not see the tasks, or there is no such list.
            Err(e) if e.downcast_ref::<PaperlessError>().is_some_and(|p| matches!(p.kind, Kind::Forbidden | Kind::NotFound)) => Ok(Arrived::Unclear),
            r => r,
        }
    }

    async fn look_for(&self, sent_at: i64, file_name: &str, sums: &[String], others: &[String]) -> Result<Arrived> {
        for sum in sums {
            let v = self.get("documents/", &[("checksum__iexact", sum.clone()), ("ordering", "-added".into()), ("page_size", "25".into()), ("fields", "id,title,added".into())]).await?;
            let Some(found) = v.get("results").and_then(|r| r.as_array()) else { return Ok(Arrived::Unclear) };
            let since = self.since(sent_at);
            for doc in found {
                let Some(id) = doc.get("id").and_then(|i| i.as_i64()) else { return Ok(Arrived::Unclear) };
                let added = time(doc.get("added"));
                // An older document with the same contents isn't this upload.
                if let (Some(a), Some(s)) = (added, since) {
                    if a < s {
                        continue;
                    }
                }
                // A server that doesn't know the filter lists every document, so the checksum is asked for again.
                let meta = self.get(&format!("documents/{id}/metadata/"), &[]).await?;
                if !meta.get("original_checksum").and_then(|c| c.as_str()).is_some_and(|c| sums.iter().any(|s| s.eq_ignore_ascii_case(c))) {
                    continue;
                }
                return Ok(if added.is_none() || since.is_none() { Arrived::Unclear } else { Arrived::Document(id, doc.get("title").and_then(|t| t.as_str()).map(str::to_string)) });
            }
        }
        let mut rows = vec![];
        for page in 1..=MAX_PAGES {
            let q = [("task_name", "consume_file".to_string()), ("task_type", "consume_file".into()), ("ordering", "-date_created".into()), ("page_size", PAGE.to_string()), ("page", page.to_string())];
            let v = self.get("tasks/", &q).await?;
            let Some(more) = task_rows(&v) else { return Ok(Arrived::Unclear) };
            let since = self.since(sent_at);
            // Up to API 9 it is the whole list. Later it comes in pages, the newest first.
            let last = v.is_array() || more.len() < PAGE || more.iter().any(|r| r.created.is_some_and(|c| since.is_some_and(|s| c < s)));
            rows.extend(more);
            if last {
                return Ok(which_task(&rows, file_name, since, others));
            }
        }
        Ok(Arrived::Unclear)
    }

    /// `sent_at` on the server's clock, a little earlier because its answers only know whole seconds.
    fn since(&self, sent_at: i64) -> Option<i64> {
        self.server_ahead().map(|a| sent_at + a - 5)
    }
}

fn task_rows(v: &Value) -> Option<Vec<TaskRow>> {
    list_of(v)?
        .iter()
        .map(|t| {
            let text = |v: Option<&Value>| v.and_then(|x| x.as_str()).map(str::to_string);
            let file_name = text(t.get("task_file_name")).or_else(|| text(t.get("input_data").and_then(|i| i.get("filename"))));
            Some(TaskRow { id: text(t.get("task_id"))?, file_name, created: time(t.get("date_created")) })
        })
        .collect()
}

fn which_task(rows: &[TaskRow], file_name: &str, since: Option<i64>, others: &[String]) -> Arrived {
    let name = plain(file_name);
    let same = rows.iter().filter(|r| !others.contains(&r.id) && r.file_name.as_deref().is_some_and(|n| plain(n) == name));
    let fresh: Vec<_> = same.filter(|r| r.created.is_none_or(|c| since.is_none_or(|s| c >= s))).collect();
    match fresh[..] {
        [] => Arrived::No,
        [one] if since.is_some() && one.created.is_some() => Arrived::Task(one.id.clone()),
        _ => Arrived::Unclear,
    }
}

/// Paperless takes characters out of a file name that a file system may not like.
fn plain(name: &str) -> String {
    glib::normalize(name, glib::NormalizeMode::DefaultCompose).chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

fn time(v: Option<&Value>) -> Option<i64> {
    let s = v?.as_str()?;
    // (Without a time zone it can't be compared.)
    glib::DateTime::from_iso8601(s, None).ok().map(|d| d.to_unix())
}

/// The time in a "Date" header ("Sat, 26 Dec 2026 15:50:23 GMT"), in seconds.
pub(super) fn http_date(s: &str) -> Option<i64> {
    let p: Vec<&str> = s.split_ascii_whitespace().collect();
    let [_, day, month, year, clock, "GMT"] = p[..] else { return None };
    let month = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"].iter().position(|m| *m == month)? as i32 + 1;
    let c: Vec<f64> = clock.split(':').map(|x| x.parse().ok()).collect::<Option<_>>()?;
    let [h, m, s] = c[..] else { return None };
    glib::DateTime::from_utc(year.parse().ok()?, month, day.parse().ok()?, h as i32, m as i32, s).ok().map(|d| d.to_unix())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};

    const SENT: i64 = 1_800_000_000;

    fn row(id: &str, name: &str, after: Option<i64>) -> TaskRow {
        TaskRow { id: id.into(), file_name: Some(name.into()), created: after.map(|a| SENT + a) }
    }

    #[test]
    fn the_one_task_with_this_name_since_then() {
        let which = |rows: &[TaskRow], since, others: &[String]| which_task(rows, "scan 1.pdf", since, others);
        let a = row("a", "scan 1.pdf", Some(1));
        assert_eq!(which(&[row("b", "other.pdf", Some(1)), a.clone(), row("c", "scan 1.pdf", Some(-60))], Some(SENT), &[]), Arrived::Task("a".into()));
        // Paperless takes characters out of the name.
        assert_eq!(which_task(&[row("a", "a b.pdf", Some(1))], "a: b?.pdf", Some(SENT), &[]), Arrived::Task("a".into()));
        // An older one, another name, somebody else's.
        assert_eq!(which(&[row("a", "scan 1.pdf", Some(-60)), row("b", "scan 2.pdf", Some(1))], Some(SENT), &[]), Arrived::No);
        assert_eq!(which(&[a.clone()], Some(SENT), &["a".into()]), Arrived::No);
        // Two of them, or no time to compare.
        assert_eq!(which(&[a.clone(), row("b", "scan 1.pdf", Some(2))], Some(SENT), &[]), Arrived::Unclear);
        assert_eq!(which(&[row("a", "scan 1.pdf", None)], Some(SENT), &[]), Arrived::Unclear);
        assert_eq!(which(&[a], None, &[]), Arrived::Unclear);
    }

    #[test]
    fn both_forms_of_the_tasks_list() {
        let old = serde_json::json!([{"task_id": "a", "task_file_name": "x.pdf", "date_created": "2027-01-15T10:00:00+02:00"}]);
        let new = serde_json::json!({"count": 1, "results": [{"task_id": "a", "input_data": {"filename": "x.pdf"}, "date_created": "2027-01-15T08:00:00Z"}]});
        assert_eq!(task_rows(&old), Some(vec![row("a", "x.pdf", Some(0))]));
        assert_eq!(task_rows(&old), task_rows(&new));
        assert_eq!(task_rows(&serde_json::json!({"detail": "no"})), None);
        assert_eq!(task_rows(&serde_json::json!([{"id": 1}])), None);
        assert_eq!(http_date("Fri, 15 Jan 2027 08:00:00 GMT"), Some(SENT));
        assert_eq!((http_date("yesterday"), http_date("Fri, 15 Jan 2027 08:00 GMT")), (None, None));
        assert_eq!(sums(b"abc"), ["ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad", "900150983cd24fb0d6963f7d28e17f72"]);
    }

    /// Asks a made-up server on this computer, whose clock is `ahead` of ours (None: it doesn't say its time).
    fn ask(documents: String, tasks: &'static str, sum: &'static str, ahead: Option<i64>, code: &'static str) -> Arrived {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = l.local_addr().unwrap();
        std::thread::spawn(move || {
            for c in l.incoming().flatten() {
                let (documents, mut out) = (documents.clone(), c.try_clone().unwrap());
                std::thread::spawn(move || {
                    let mut first = String::new();
                    for line in BufReader::new(c).lines().map_while(Result::ok) {
                        if first.is_empty() {
                            first = line;
                        } else if line.is_empty() {
                            let line = std::mem::take(&mut first);
                            let (code, body) = if line.contains("/metadata/") { ("200 OK", format!(r#"{{"original_checksum":"{sum}"}}"#)) } else if line.contains("/documents/") { ("200 OK", documents.clone()) } else { (code, tasks.to_string()) };
                            let date = ahead.map(|a| glib::DateTime::from_unix_utc(crate::fmt::now() + a).unwrap().format("Date: %a, %d %b %Y %H:%M:%S GMT\r\n").unwrap().to_string()).unwrap_or_default();
                            let _ = write!(out, "HTTP/1.1 {code}\r\n{date}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len());
                        }
                    }
                });
            }
        });
        let c = Client::new("s", &format!("http://{at}/"), "t", 9, None);
        crate::rt::rt().block_on(c.find_upload(crate::fmt::now() - 10, "x.pdf", &["aa".into(), "bb".into()], &[])).unwrap()
    }

    fn docs(ago: i64) -> String {
        let at = glib::DateTime::from_unix_utc(crate::fmt::now() - ago).unwrap().format_iso8601().unwrap();
        format!(r#"{{"count":1,"results":[{{"id":7,"title":"T","added":"{at}"}}]}}"#)
    }

    #[test]
    fn a_document_with_these_contents_by_the_servers_clock() {
        let (it, none) = (Arrived::Document(7, Some("T".into())), r#"{"count":0,"results":[]}"#.to_string());
        assert_eq!(ask(docs(0), "[]", "BB", Some(0), "200 OK"), it);
        assert_eq!(ask(docs(3600), "[]", "BB", Some(-3600), "200 OK"), it);
        assert_eq!(ask(docs(0), "[]", "BB", Some(3600), "200 OK"), Arrived::No);
        // Older, other contents from a server that lists everything, or nothing.
        assert_eq!(ask(docs(3600), "[]", "BB", Some(0), "200 OK"), Arrived::No);
        assert_eq!(ask(docs(0), "[]", "cc", Some(0), "200 OK"), Arrived::No);
        assert_eq!(ask(none.clone(), "[]", "BB", Some(0), "200 OK"), Arrived::No);
        // Not a list, no time, or tasks this account may not see: nothing is settled.
        assert_eq!(ask("{}".into(), "[]", "BB", Some(0), "200 OK"), Arrived::Unclear);
        assert_eq!(ask(none.clone(), "{}", "BB", Some(0), "200 OK"), Arrived::Unclear);
        assert_eq!(ask(docs(0), "[]", "BB", None, "200 OK"), Arrived::Unclear);
        assert_eq!(ask(none, "{}", "BB", Some(0), "403 Forbidden"), Arrived::Unclear);
    }
}

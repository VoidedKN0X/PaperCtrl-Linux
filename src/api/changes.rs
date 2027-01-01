// SPDX-License-Identifier: GPL-3.0-only
//! Lists that Paperless only takes whole (a document's tags, custom fields and rights, the choices of a custom
//! field): each is read from the server right before it's written, only what was changed here is applied to it, and one
//! change goes at a time. When what comes back can't be understood, nothing is written: "not there" isn't "empty".

use anyhow::Result;
use serde_json::{Map, Value, json};

use super::models::{CustomFieldValue, Document, Permissions};
use super::{Client, Kind, PaperlessError};

static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// What was changed in a document's lists.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lists {
    pub tags_on: Vec<i64>,
    pub tags_off: Vec<i64>,
    pub fields_set: Vec<CustomFieldValue>,
    pub fields_off: Vec<i64>,
}

impl Lists {
    pub fn between(was: (&[i64], &[CustomFieldValue]), now: (&[i64], &[CustomFieldValue])) -> Lists {
        Lists {
            tags_on: now.0.iter().filter(|t| !was.0.contains(t)).copied().collect(),
            tags_off: was.0.iter().filter(|t| !now.0.contains(t)).copied().collect(),
            fields_set: now.1.iter().filter(|c| !was.1.contains(c)).cloned().collect(),
            fields_off: was.1.iter().map(|c| c.field).filter(|f| !now.1.iter().any(|c| c.field == *f)).collect(),
        }
    }
    fn tags(&self) -> bool {
        !self.tags_on.is_empty() || !self.tags_off.is_empty()
    }
    fn fields(&self) -> bool {
        !self.fields_set.is_empty() || !self.fields_off.is_empty()
    }
}

/// The keys of `now` that differ from `was`.
pub fn changed(was: &Value, now: &Value) -> Value {
    Value::Object(now.as_object().into_iter().flatten().filter(|(k, v)| was.get(k.as_str()) != Some(v)).map(|(k, v)| (k.clone(), v.clone())).collect())
}

fn unknown() -> anyhow::Error {
    PaperlessError::new(Kind::NotPaperless).into()
}

/// A list of ids, as Paperless gave it. Anything else isn't an empty list.
fn ids(v: Option<&Value>) -> Result<Vec<i64>> {
    v.and_then(Value::as_array).and_then(|a| a.iter().map(|e| e.as_i64().or_else(|| e.get("id")?.as_i64())).collect()).ok_or_else(unknown)
}

fn with(mut list: Vec<i64>, on: &[i64], off: &[i64]) -> Vec<i64> {
    list.retain(|i| !off.contains(i));
    for i in on {
        if !list.contains(i) {
            list.push(*i);
        }
    }
    list
}

/// Puts the changed lists, applied to the document as it's on the server, into `patch`.
fn apply(patch: &mut Map<String, Value>, fresh: &Value, c: &Lists) -> Result<()> {
    if c.tags() {
        let there = ids(fresh.get("tags"))?;
        let next = with(there.clone(), &c.tags_on, &c.tags_off);
        if next != there {
            patch.insert("tags".into(), json!(next));
        }
    }
    if c.fields() {
        let there = fresh.get("custom_fields").and_then(Value::as_array).ok_or_else(unknown)?;
        let of = |v: &Value| v.get("field").and_then(Value::as_i64);
        if there.iter().any(|v| of(v).is_none()) {
            return Err(unknown());
        }
        let mut next: Vec<Value> = there.iter().filter(|v| !of(v).is_some_and(|f| c.fields_off.contains(&f))).cloned().collect();
        for s in &c.fields_set {
            let new = json!({"field": s.field, "value": s.value});
            match next.iter_mut().find(|v| of(v) == Some(s.field)) {
                Some(v) => *v = new,
                None => next.push(new),
            }
        }
        if next != *there {
            patch.insert("custom_fields".into(), Value::Array(next));
        }
    }
    Ok(())
}

/// The rights to write: what changed between `was` and `now`, applied to those on the server. None when that's nothing.
fn rights(fresh: &Value, was: &Permissions, now: &Permissions) -> Result<Option<Permissions>> {
    if was == now {
        return Ok(None);
    }
    let p = fresh.get("permissions").ok_or_else(unknown)?;
    let get = |kind: &str, who: &str| ids(p.get(kind).and_then(|k| k.get(who)));
    let there = Permissions { view_users: get("view", "users")?, view_groups: get("view", "groups")?, change_users: get("change", "users")?, change_groups: get("change", "groups")? };
    let diff = |there: &[i64], was: &[i64], now: &[i64]| {
        let l = Lists::between((was, &[]), (now, &[]));
        with(there.to_vec(), &l.tags_on, &l.tags_off)
    };
    let next = Permissions {
        view_users: diff(&there.view_users, &was.view_users, &now.view_users),
        view_groups: diff(&there.view_groups, &was.view_groups, &now.view_groups),
        change_users: diff(&there.change_users, &was.change_users, &now.change_users),
        change_groups: diff(&there.change_groups, &was.change_groups, &now.change_groups),
    };
    Ok((next != there).then_some(next))
}

/// One choice of a custom field on the page: its id on the server (None: new here) and its text.
pub type Choice = (Option<String>, String);

/// Not the same as another choice, and one that exists isn't emptied: taking it away is what its button is for.
pub fn choice_fine(one: usize, all: &[Choice], was: &[(String, String)]) -> bool {
    let (id, l) = &all[one];
    if id.as_ref().is_some_and(|i| was.iter().any(|(w, t)| w == i && t == l)) {
        return true;
    }
    if l.trim().is_empty() { id.is_none() } else { all.iter().filter(|(_, o)| o.trim() == l.trim()).count() == 1 }
}

/// The choices to save: a new one without a text was never made, and one that wasn't touched stays as it is.
pub fn tidy(rows: Vec<Choice>, was: &[(String, String)]) -> Vec<Choice> {
    rows.into_iter().filter(|(_, l)| !l.trim().is_empty()).map(|(i, l)| if was.iter().any(|(w, t)| Some(w) == i.as_ref() && *t == l) { (i, l) } else { (i, l.trim().to_string()) }).collect()
}

/// Anything added, renamed or taken away?
pub fn choices_changed(was: &[(String, String)], now: &[Choice]) -> bool {
    was.len() != now.len() || was.iter().zip(now).any(|((i, l), (n, t))| n.as_ref() != Some(i) || l != t)
}

/// A custom field's settings to write: the choices that were added, renamed or taken away here, applied by their id to
/// those on the server. Paperless empties a document's value when its choice's id goes: a renamed one keeps its id, and
/// one that was added elsewhere stays. `currency`: Some(None) takes it away.
fn field_settings(fresh: &Value, was: &[(String, String)], now: Option<&[Choice]>, currency: Option<Option<&str>>) -> Result<Value> {
    let mut extra = match fresh.get("extra_data") {
        Some(Value::Object(o)) => o.clone(),
        // A field that never had settings. For the choices it's no answer: they were on the page.
        Some(Value::Null) if now.is_none() => Map::new(),
        _ => return Err(unknown()),
    };
    if let Some(now) = now {
        let there = extra.get("select_options").and_then(Value::as_array).ok_or_else(unknown)?;
        // Older versions of Paperless list plain texts; their place is their id.
        let plain = !there.is_empty() && there.iter().all(Value::is_string);
        let mut next: Vec<Value> = vec![];
        for (n, c) in there.iter().enumerate() {
            let id = if plain { n.to_string() } else { c.get("id").filter(|i| !i.is_null()).map(|i| i.as_str().map(str::to_string).unwrap_or_else(|| i.to_string())).ok_or_else(unknown)? };
            let mut c = c.clone();
            match (was.iter().find(|(i, _)| *i == id), now.iter().find(|(i, _)| i.as_ref() == Some(&id))) {
                (Some(_), None) => continue,
                (Some((_, old)), Some((_, new))) if old != new && plain => c = json!(new),
                (Some((_, old)), Some((_, new))) if old != new => c["label"] = json!(new),
                _ => {}
            }
            next.push(c);
        }
        next.extend(now.iter().filter(|(i, _)| i.is_none()).map(|(_, l)| if plain { json!(l) } else { json!({"label": l}) }));
        extra.insert("select_options".into(), Value::Array(next));
    }
    if let Some(c) = currency {
        extra.insert("default_currency".into(), json!(c));
    }
    Ok(Value::Object(extra))
}

impl Client {
    /// Changes a document: `patch` has the single values that were changed, `lists` what changed in its lists.
    pub async fn save_document(&self, id: i64, patch: Value, lists: &Lists) -> Result<Document> {
        let Value::Object(mut patch) = patch else { return Err(unknown()) };
        let _one = ONE_AT_A_TIME.lock().await;
        if patch.is_empty() || lists.tags() || lists.fields() {
            let fresh = self.get(&format!("documents/{id}/"), &[]).await?;
            apply(&mut patch, &fresh, lists)?;
            if patch.is_empty() {
                return serde_json::from_value(fresh).map_err(|_| unknown());
            }
        }
        self.update_document(id, &Value::Object(patch)).await
    }

    /// Changes who owns a document and who may see and change it: only what was changed.
    pub async fn save_rights(&self, id: i64, was: (Option<i64>, &Permissions), now: (Option<i64>, &Permissions)) -> Result<()> {
        let _one = ONE_AT_A_TIME.lock().await;
        let mut patch = Map::new();
        if was.0 != now.0 {
            patch.insert("owner".into(), json!(now.0));
        }
        if was.1 != now.1 {
            let fresh = self.get(&format!("documents/{id}/"), &[("full_perms", "true".into())]).await?;
            if let Some(p) = rights(&fresh, was.1, now.1)? {
                patch.insert("set_permissions".into(), p.to_json());
            }
        }
        if !patch.is_empty() {
            self.update_document(id, &Value::Object(patch)).await?;
        }
        Ok(())
    }

    /// Changes a custom field that exists: its other values in `patch`, and its choices or currency when those changed.
    pub async fn save_field(&self, id: i64, patch: Value, was: &[(String, String)], choices: Option<&[Choice]>, currency: Option<Option<&str>>) -> Result<()> {
        let Value::Object(mut patch) = patch else { return Err(unknown()) };
        let _one = ONE_AT_A_TIME.lock().await;
        let path = format!("custom_fields/{id}/");
        if patch.is_empty() && choices.is_none() && currency.is_none() {
            return Ok(());
        }
        let fresh = self.get(&path, &[]).await?;
        // Paperless refuses every change of a field with choices that comes without them, its name too.
        if choices.is_some() || currency.is_some() || fresh.get("data_type").and_then(Value::as_str) == Some("select") {
            patch.insert("extra_data".into(), field_settings(&fresh, was, choices, currency)?);
        }
        self.patch(&path, &Value::Object(patch)).await.map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cf(field: i64, value: Value) -> CustomFieldValue {
        CustomFieldValue { field, value: Some(value) }
    }

    #[test]
    fn a_tag_added_meanwhile_stays() {
        // Loaded with 1 and 2, here 2 went and 3 came; a workflow added 9 meanwhile.
        let l = Lists::between((&[1, 2], &[]), (&[1, 3], &[]));
        let mut p = Map::new();
        apply(&mut p, &json!({"tags": [1, 2, 9], "custom_fields": []}), &l).unwrap();
        assert_eq!(Value::Object(p), json!({"tags": [1, 9, 3]}));
        // Nothing left to change: nothing is written.
        let mut p = Map::new();
        apply(&mut p, &json!({"tags": [9, 3]}), &Lists { tags_on: vec![3], tags_off: vec![2], ..Default::default() }).unwrap();
        assert!(p.is_empty());
    }

    #[test]
    fn custom_fields_filled_in_meanwhile_stay_with_what_isnt_known_here() {
        let was = [cf(1, json!("a")), cf(2, json!(5))];
        let now = [cf(1, json!("b")), CustomFieldValue { field: 4, value: None }];
        let l = Lists::between((&[], &was), (&[], &now));
        let mut p = Map::new();
        apply(&mut p, &json!({"custom_fields": [{"field": 1, "value": "a"}, {"field": 2, "value": 5}, {"field": 3, "value": null, "more": 1}]}), &l).unwrap();
        assert_eq!(p["custom_fields"], json!([{"field": 1, "value": "b"}, {"field": 3, "value": null, "more": 1}, {"field": 4, "value": null}]));
        assert!(!p.contains_key("tags"));
    }

    #[test]
    fn a_list_that_isnt_there_isnt_empty() {
        let l = Lists { tags_on: vec![3], ..Default::default() };
        for bad in [json!({}), json!({"tags": null}), json!({"tags": {}}), json!({"tags": ["x"]}), json!([]), Value::Null] {
            assert!(apply(&mut Map::new(), &bad, &l).is_err(), "{bad}");
        }
        let l = Lists { fields_off: vec![3], ..Default::default() };
        for bad in [json!({}), json!({"custom_fields": null}), json!({"custom_fields": [1]})] {
            assert!(apply(&mut Map::new(), &bad, &l).is_err(), "{bad}");
        }
    }

    #[test]
    fn rights_given_meanwhile_stay() {
        let was = Permissions { view_users: vec![2], ..Default::default() };
        let now = Permissions { view_users: vec![2, 3], ..Default::default() };
        let there = json!({"permissions": {"view": {"users": [2, 7], "groups": [1]}, "change": {"users": [7], "groups": []}}});
        assert_eq!(rights(&there, &was, &now).unwrap(), Some(Permissions { view_users: vec![2, 7, 3], view_groups: vec![1], change_users: vec![7], change_groups: vec![] }));
        assert_eq!(rights(&json!({}), &was, &was).unwrap(), None);
        for bad in [json!({}), json!({"permissions": null}), json!({"permissions": {"view": {"users": [2]}}})] {
            assert!(rights(&bad, &was, &now).is_err(), "{bad}");
        }
    }

    fn some(i: &str, l: &str) -> Choice {
        (Some(i.to_string()), l.to_string())
    }
    fn new(l: &str) -> Choice {
        (None, l.to_string())
    }

    #[test]
    fn choices_keep_their_id() {
        let was = [("a".to_string(), "Paid, in cash".to_string()), ("b".to_string(), "Open".to_string()), ("d".to_string(), "Old".to_string())];
        // Here "Open" was renamed, "Old" taken away and "Later, maybe" added; elsewhere "Late" came and "Paid" got another name.
        let now = tidy(vec![some("a", "Paid, in cash"), some("b", " Not paid "), new("Later, maybe"), new("")], &was);
        assert!(choices_changed(&was, &now));
        let there = json!({"extra_data": {"select_options": [{"id": "a", "label": "Paid"}, {"id": "b", "label": "Open", "more": 1}, {"id": "c", "label": "Late"}, {"id": "d", "label": "Old"}], "default_currency": null}});
        assert_eq!(field_settings(&there, &was, Some(&now), None).unwrap(), json!({"select_options": [{"id": "a", "label": "Paid"}, {"id": "b", "label": "Not paid", "more": 1}, {"id": "c", "label": "Late"}, {"label": "Later, maybe"}], "default_currency": null}));
        assert!(!choices_changed(&was, &tidy(vec![some("a", "Paid, in cash"), some("b", "Open"), some("d", "Old"), new(" ")], &was)));
        // Plain texts of older versions stay plain.
        let was = [("0".to_string(), "One".to_string()), ("1".to_string(), "Two".to_string())];
        assert_eq!(field_settings(&json!({"extra_data": {"select_options": ["One", "Two"]}}), &was, Some(&[some("0", "One"), new("Three")]), None).unwrap(), json!({"select_options": ["One", "Three"]}));
    }

    #[test]
    fn a_choice_needs_a_text_of_its_own() {
        let was = [("a".to_string(), "Open".to_string()), ("b".to_string(), "Open".to_string()), ("c".to_string(), "Late".to_string())];
        let all = [some("a", "Open"), some("b", "Open"), some("c", " "), new(""), new("Open "), new("New"), new("Late")];
        let fine: Vec<bool> = (0..all.len()).map(|i| choice_fine(i, &all, &was)).collect();
        // Two the same on the server already: not touched here, so no reason to stop.
        assert_eq!(fine, [true, true, false, true, false, true, true]);
    }

    #[test]
    fn choices_that_cant_be_read_arent_none() {
        for bad in [json!({}), json!({"extra_data": null}), json!({"extra_data": {}}), json!({"extra_data": {"select_options": null}}), json!({"extra_data": {"select_options": [{"label": "x"}]}})] {
            assert!(field_settings(&bad, &[], Some(&[new("New")]), None).is_err(), "{bad}");
        }
        assert_eq!(field_settings(&json!({"extra_data": null}), &[], None, Some(Some("EUR"))).unwrap(), json!({"default_currency": "EUR"}));
        assert_eq!(field_settings(&json!({"extra_data": {"x": 1, "default_currency": "EUR"}}), &[], None, Some(None)).unwrap(), json!({"x": 1, "default_currency": null}));
        assert!(field_settings(&json!({}), &[], None, Some(Some("EUR"))).is_err());
    }

    #[test]
    fn only_changed_values_are_sent() {
        assert_eq!(changed(&json!({"title": "a", "asn": null}), &json!({"title": "b", "asn": null})), json!({"title": "b"}));
    }
}

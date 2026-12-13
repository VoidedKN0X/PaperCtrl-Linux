// SPDX-License-Identifier: GPL-3.0-only
//! Everything the Documents tab can filter and sort by, turned into Paperless' list parameters
//! (DocumentQuery.kt).

use std::collections::BTreeMap;

use crate::api::models::SavedView;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextMode {
    TitleContent,
    Title,
    FullText,
    Asn,
}

impl TextMode {
    pub const ALL: [TextMode; 4] = [TextMode::TitleContent, TextMode::Title, TextMode::FullText, TextMode::Asn];
    pub fn label(self) -> &'static str {
        crate::i18n::t(match self {
            TextMode::TitleContent => "Title & text",
            TextMode::Title => "Title",
            TextMode::FullText => "Full text",
            TextMode::Asn => "ASN",
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortField {
    Created,
    Added,
    Title,
    Correspondent,
    Asn,
    Score,
}

impl SortField {
    pub const ALL: [SortField; 6] = [SortField::Created, SortField::Added, SortField::Title, SortField::Correspondent, SortField::Asn, SortField::Score];
    pub fn api(self) -> &'static str {
        match self {
            SortField::Created => "created",
            SortField::Added => "added",
            SortField::Title => "title",
            SortField::Correspondent => "correspondent__name",
            SortField::Asn => "archive_serial_number",
            SortField::Score => "score",
        }
    }
    pub fn label(self) -> &'static str {
        crate::i18n::t(match self {
            SortField::Created => "Created",
            SortField::Added => "Added",
            SortField::Title => "Title",
            SortField::Correspondent => "Correspondent",
            SortField::Asn => "ASN",
            SortField::Score => "Relevance",
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Query {
    pub text: String,
    pub text_mode: TextMode,
    pub more_like: Option<i64>,
    pub more_like_title: Option<String>,
    pub tags: Vec<i64>,
    pub tags_match_all: bool,
    pub tags_excluded: Vec<i64>,
    pub correspondents: Vec<i64>,
    pub document_types: Vec<i64>,
    pub storage_paths: Vec<i64>,
    pub owners: Vec<i64>,
    pub custom_fields: Vec<i64>,
    pub created_from: Option<String>,
    pub created_to: Option<String>,
    pub added_from: Option<String>,
    pub added_to: Option<String>,
    pub inbox_only: bool,
    /// Only documents whose file is also stored as another document (Paperless-ngx 3.2+).
    pub has_duplicates: bool,
    /// Text a stored barcode must contain (Paperless-ngx 3.3+).
    pub barcode: String,
    pub sort: SortField,
    pub reverse: bool,
    /// Raw parameters from a saved view's rules.
    pub extra: BTreeMap<String, String>,
    /// The saved view this came from, while it's unchanged.
    pub saved_view: Option<i64>,
}

impl Default for Query {
    fn default() -> Self {
        Self {
            text: String::new(),
            text_mode: TextMode::TitleContent,
            more_like: None,
            more_like_title: None,
            tags: vec![],
            tags_match_all: false,
            tags_excluded: vec![],
            correspondents: vec![],
            document_types: vec![],
            storage_paths: vec![],
            owners: vec![],
            custom_fields: vec![],
            created_from: None,
            created_to: None,
            added_from: None,
            added_to: None,
            inbox_only: false,
            has_duplicates: false,
            barcode: String::new(),
            sort: SortField::Created,
            reverse: true,
            extra: BTreeMap::new(),
            saved_view: None,
        }
    }
}

fn join(v: &[i64]) -> String {
    v.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",")
}

/// `value` as search terms for stored barcodes: "barcodes:part" for every run of letters and digits.
pub fn barcode_terms(value: &str) -> String {
    value.split(|c: char| !c.is_alphanumeric()).filter(|s| !s.is_empty()).map(|s| format!("barcodes:{s}")).collect::<Vec<_>>().join(" ")
}

impl Query {
    pub fn filter_count(&self) -> usize {
        [
            !self.tags.is_empty(),
            !self.tags_excluded.is_empty(),
            !self.correspondents.is_empty(),
            !self.document_types.is_empty(),
            !self.storage_paths.is_empty(),
            !self.owners.is_empty(),
            !self.custom_fields.is_empty(),
            self.created_from.is_some() || self.created_to.is_some(),
            self.added_from.is_some() || self.added_to.is_some(),
            self.inbox_only,
            !self.extra.is_empty(),
            self.has_duplicates,
            !barcode_terms(&self.barcode).is_empty(),
        ]
        .iter()
        .filter(|b| **b)
        .count()
    }

    pub fn is_full_text(&self) -> bool {
        (!self.text.trim().is_empty() && self.text_mode == TextMode::FullText) || self.more_like.is_some() || !barcode_terms(&self.barcode).is_empty()
    }

    pub fn to_params(&self) -> Vec<(String, String)> {
        let mut p: Vec<(String, String)> = self.extra.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        let mut set = |k: &str, v: String| {
            p.retain(|(x, _)| x != k);
            p.push((k.to_string(), v));
        };
        let t = self.text.trim();
        if !t.is_empty() {
            match self.text_mode {
                TextMode::TitleContent => set("title_content", t.into()),
                TextMode::Title => set("title__icontains", t.into()),
                TextMode::FullText => set("query", t.into()),
                TextMode::Asn => {
                    let d: String = t.chars().filter(|c| c.is_ascii_digit()).collect();
                    if !d.is_empty() {
                        set("archive_serial_number", d);
                    }
                }
            }
        }
        if let Some(m) = self.more_like {
            set("more_like_id", m.to_string());
        }
        if !self.tags.is_empty() {
            set(if self.tags_match_all { "tags__id__all" } else { "tags__id__in" }, join(&self.tags));
        }
        if !self.tags_excluded.is_empty() {
            set("tags__id__none", join(&self.tags_excluded));
        }
        if !self.correspondents.is_empty() {
            set("correspondent__id__in", join(&self.correspondents));
        }
        if !self.document_types.is_empty() {
            set("document_type__id__in", join(&self.document_types));
        }
        if !self.storage_paths.is_empty() {
            set("storage_path__id__in", join(&self.storage_paths));
        }
        if !self.owners.is_empty() {
            set("owner__id__in", join(&self.owners));
        }
        if !self.custom_fields.is_empty() {
            set("custom_fields__id__in", join(&self.custom_fields));
        }
        if let Some(v) = &self.created_from {
            set("created__gte", v.clone());
        }
        if let Some(v) = &self.created_to {
            set("created__lte", v.clone());
        }
        if let Some(v) = &self.added_from {
            set("added__date__gte", v.clone());
        }
        if let Some(v) = &self.added_to {
            set("added__date__lte", v.clone());
        }
        if self.inbox_only {
            set("is_in_inbox", "true".into());
        }
        if self.has_duplicates {
            set("has_duplicates", "true".into());
        }
        // Barcodes are only in the search index, so the filter is a search term. "More like this" can't
        // be combined with a search query, so it's left out there.
        let b = barcode_terms(&self.barcode);
        if !b.is_empty() && self.more_like.is_none() {
            let q = p.iter().find(|(k, _)| k == "query").map(|(_, v)| v.clone());
            p.retain(|(k, _)| k != "query");
            p.push(("query".into(), [q, Some(b)].into_iter().flatten().collect::<Vec<_>>().join(" ")));
        }
        // Full-text results come sorted by relevance unless another order was picked.
        if !(self.is_full_text() && self.sort == SortField::Score) {
            let field = if self.sort == SortField::Score { SortField::Created.api() } else { self.sort.api() };
            p.retain(|(k, _)| k != "ordering");
            p.push(("ordering".into(), format!("{}{}", if self.reverse { "-" } else { "" }, field)));
        }
        p
    }

    /// A saved view's filter rules as list parameters, the way the Paperless web app applies them.
    pub fn from_saved_view(view: &SavedView) -> Query {
        let mut p: BTreeMap<String, String> = BTreeMap::new();
        fn add(p: &mut BTreeMap<String, String>, key: &str, v: Option<&String>) {
            if let Some(v) = v {
                let e = p.entry(key.to_string()).or_default();
                if e.is_empty() {
                    *e = v.clone();
                } else {
                    *e = format!("{e},{v}");
                }
            }
        }
        for r in &view.filter_rules {
            let v = r.value.as_ref();
            let s = v.cloned().unwrap_or_default();
            let mut put = |k: &str, val: String| {
                p.insert(k.to_string(), val);
            };
            match r.rule_type {
                0 | 48 => put("title__icontains", s),
                1 => put("content__icontains", s),
                2 => put("archive_serial_number", s),
                3 => match v {
                    None => put("correspondent__isnull", "1".into()),
                    Some(x) => put("correspondent__id", x.clone()),
                },
                4 => match v {
                    None => put("document_type__isnull", "1".into()),
                    Some(x) => put("document_type__id", x.clone()),
                },
                5 => put("is_in_inbox", v.cloned().unwrap_or_else(|| "true".into())),
                6 => add(&mut p, "tags__id__all", v),
                7 => put("is_tagged", v.cloned().unwrap_or_else(|| "true".into())),
                8 => put("created__lt", s),
                9 => put("created__gt", s),
                10 => put("created__year", s),
                11 => put("created__month", s),
                12 => put("created__day", s),
                13 => put("added__date__lt", s),
                14 => put("added__date__gt", s),
                15 => put("modified__date__lt", s),
                16 => put("modified__date__gt", s),
                17 => add(&mut p, "tags__id__none", v),
                18 => put("archive_serial_number__isnull", v.cloned().unwrap_or_else(|| "1".into())),
                19 | 49 => put("title_content", s),
                20 => put("query", s),
                21 => put("more_like_id", s),
                22 => add(&mut p, "tags__id__in", v),
                23 => put("archive_serial_number__gt", s),
                24 => put("archive_serial_number__lt", s),
                25 => match v {
                    None => put("storage_path__isnull", "1".into()),
                    Some(x) => put("storage_path__id", x.clone()),
                },
                26 => add(&mut p, "correspondent__id__in", v),
                27 => add(&mut p, "correspondent__id__none", v),
                28 => add(&mut p, "document_type__id__in", v),
                29 => add(&mut p, "document_type__id__none", v),
                30 => add(&mut p, "storage_path__id__in", v),
                31 => add(&mut p, "storage_path__id__none", v),
                32 => put("owner__id", s),
                33 => add(&mut p, "owner__id__in", v),
                34 => put("owner__isnull", v.cloned().unwrap_or_else(|| "1".into())),
                35 => add(&mut p, "owner__id__none", v),
                36 => put("custom_fields__icontains", s),
                37 => put("shared_by__id", s),
                38 => put("has_custom_fields", v.cloned().unwrap_or_else(|| "1".into())),
                39 => add(&mut p, "custom_fields__id__in", v),
                40 => add(&mut p, "custom_fields__id__none", v),
                41 => put("has_custom_fields", "0".into()),
                42 => put("custom_field_query", s),
                43 => put("created__lte", s),
                44 => put("created__gte", s),
                45 => put("added__date__lte", s),
                46 => put("added__date__gte", s),
                47 => put("mime_type", s),
                50 => put("has_duplicates", v.cloned().unwrap_or_else(|| "true".into())),
                _ => {}
            }
        }
        let field = view.sort_field.as_deref().map(|f| f.trim_start_matches('-'));
        let sort = SortField::ALL.into_iter().find(|s| Some(s.api()) == field).unwrap_or(SortField::Created);
        p.retain(|_, v| !v.is_empty());
        Query { sort, reverse: view.sort_reverse, extra: p, saved_view: Some(view.id), ..Default::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::models::FilterRule;

    #[test]
    fn params() {
        let q = Query { text: "bill".into(), tags: vec![1, 2], ..Default::default() };
        let p = q.to_params();
        assert!(p.contains(&("title_content".into(), "bill".into())));
        assert!(p.contains(&("tags__id__in".into(), "1,2".into())));
        assert!(p.contains(&("ordering".into(), "-created".into())));
        let q = Query { text: "x".into(), text_mode: TextMode::FullText, sort: SortField::Score, barcode: "ASN-12".into(), ..Default::default() };
        let p = q.to_params();
        assert!(p.contains(&("query".into(), "x barcodes:ASN barcodes:12".into())));
        assert!(!p.iter().any(|(k, _)| k == "ordering"));
    }

    #[test]
    fn saved_views() {
        let v = SavedView { id: 3, sort_field: Some("title".into()), filter_rules: vec![FilterRule { rule_type: 6, value: Some("1".into()) }, FilterRule { rule_type: 6, value: Some("4".into()) }, FilterRule { rule_type: 3, value: None }], ..Default::default() };
        let q = Query::from_saved_view(&v);
        assert_eq!(q.extra.get("tags__id__all").map(String::as_str), Some("1,4"));
        assert_eq!(q.extra.get("correspondent__isnull").map(String::as_str), Some("1"));
        assert_eq!(q.sort, SortField::Title);
    }
}

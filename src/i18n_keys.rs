// SPDX-License-Identifier: GPL-3.0-only
//! Texts that are translated through a variable (`t(label)`), listed once so scripts/i18n.py finds them.

#[allow(dead_code)]
fn keys() -> Vec<&'static str> {
    use crate::i18n::t;
    vec![
        t("Tags"), t("Correspondents"), t("Document types"), t("Storage paths"), t("Custom fields"), t("Saved views"),
        t("Automatic (learn from documents)"), t("None"), t("Any of the words"), t("All of the words"), t("Exact text"), t("Regular expression"), t("Fuzzy match"),
        t("Original"), t("Enhanced"), t("Greyscale"), t("Black & white"),
        t("Title & text"), t("Title"), t("Full text"), t("ASN"),
        t("Created"), t("Added"), t("Correspondent"), t("Relevance"),
        t("Document type"), t("Storage path"), t("Document"), t("Tag"), t("Custom field"), t("Saved view"),
        t("Created from"), t("Created until"), t("Added from"), t("Added until"),
        t("Compact (150 dpi)"), t("Standard (200 dpi)"), t("High (300 dpi)"),
        t("Paperless is working on the pages…"), t("Paperless is working on the document…"),
        t("Link"), t("Date"), t("Yes / no"), t("Whole number"), t("Number"), t("Amount of money"), t("Linked documents"), t("Choice"), t("Long text"), t("Text"),
    ]
}

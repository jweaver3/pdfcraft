//! PDF/UA-1 (ISO 14289-1): what a document breaks of the requirements that can be decided from it,
//! and the fixes that need no judgement.
//!
//! [`verify`] reads the identification and catalog requirements itself (clauses 5, 6.1, 6.2, 7.1,
//! 7.2, 7.15) and takes the rest from the accessibility checker's rules, each under the clause it
//! checks: tagged content and annotations, tab order, alternate text, table and list structure,
//! heading levels, Unicode mappings, the accessibility permission. What only a person can judge
//! (reading order, colour contrast, flicker…) is listed apart, in [`Verification::manual`], and the
//! checker's best practices that ISO 14289-1 doesn't require (a table summary, bookmarks) are not
//! run. Passing these checks is not a validator's verdict.
//!
//! [`fix`] makes the catalog and page changes that need nothing more than the document: the
//! file header's version, `DisplayDocTitle`, `MarkInfo /Marked` on a tagged document, and `/Tabs
//! /S` on pages with annotations, plus the document language when one is given. The XMP
//! identification and title are written by the engine, which can edit the metadata packet in
//! place. Tagging, alternate text and fonts are not fixed here.

use pdfcraft_cos::{CosError, Dict, Document, Object, PdfString};

use crate::{Finding, Options, Rule, Status, Words};

/// The part of ISO 14289 these checks are for.
pub const PART: u8 = 1;

/// How an [`Issue`] can be fixed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fix {
    /// Applying PDF/UA fixes it, with nothing more to go on.
    Auto,
    /// Applying PDF/UA fixes it once given the document's title.
    Title,
    /// Applying PDF/UA fixes it once given the document's language.
    Language,
    /// Only a person can fix it: tag the document, describe a figure, embed a font…
    Manual,
}

/// A requirement the document doesn't meet.
#[derive(Clone, Debug, PartialEq)]
pub struct Issue {
    /// The ISO 14289-1 clause.
    pub clause: &'static str,
    pub fix: Fix,
    /// The accessibility checker's rule that found it, when it was one of them.
    pub rule: Option<Rule>,
    /// What is wrong and where, worded as the checker words its findings.
    pub finding: Finding,
}

impl Issue {
    /// The problem in English.
    pub fn message(&self) -> &str {
        &self.finding.message
    }

    /// The problem in the language `words` translates into.
    pub fn said(&self, words: Words) -> String {
        self.finding.said(words)
    }
}

/// What [`verify`] found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Verification {
    pub issues: Vec<Issue>,
    /// Requirements only a person can judge, or that the check couldn't decide: the checker's
    /// rules it left for a manual check.
    pub manual: Vec<Rule>,
    /// The PDF/UA part the metadata declares (`pdfuaid:part`).
    pub declared: Option<u8>,
}

impl Verification {
    /// Whether these checks found nothing (a person still has [`manual`](Self::manual) to check).
    pub fn passed(&self) -> bool {
        self.issues.is_empty()
    }

    /// How many issues [`fix`] and the engine can fix with what they have, a title and a language
    /// included when `title` and `language` say they are known.
    pub fn fixable(&self, title: bool, language: bool) -> usize {
        self.issues.iter().filter(|i| i.fix == Fix::Auto || (i.fix == Fix::Title && title) || (i.fix == Fix::Language && language)).count()
    }
}

/// Every sentence [`verify`] says of its own; the rest are the checker's, in [`crate::WORDINGS`].
pub const WORDINGS: &[&str] = &[
    "The file header isn't %PDF-1.0 to %PDF-1.7",
    "The document has no readable XMP metadata",
    "The metadata doesn't identify the file as PDF/UA-1",
    "The metadata identifies the file as PDF/UA-{n}, not PDF/UA-1",
    "The metadata has no title (dc:title)",
    "The document's tags are marked as possibly wrong (MarkInfo Suspects)",
    "The document is a dynamic XFA form",
    "The document language {} isn't a language tag such as en-US",
];

/// The checker's rules ISO 14289-1 requires, each with the clause it checks. Rules missing here
/// are Acrobat's best practice (a table summary, bookmarks, nested alternate text…) or are read
/// by [`verify`] itself (the title).
const REQUIRED: &[(Rule, &str)] = &[
    (Rule::PermissionFlag, "7.16"),
    (Rule::TaggedPdf, "7.1"),
    (Rule::PrimaryLanguage, "7.2"),
    (Rule::TaggedContent, "7.1"),
    (Rule::TaggedAnnotations, "7.18.1"),
    (Rule::TabOrder, "7.18.3"),
    (Rule::CharacterEncoding, "7.21.7"),
    (Rule::TaggedFormFields, "7.18.4"),
    (Rule::FieldDescriptions, "7.18.1"),
    (Rule::FiguresAltText, "7.3"),
    (Rule::OtherElementsAltText, "7.7"),
    (Rule::TableRows, "7.2"),
    (Rule::TableCells, "7.2"),
    (Rule::TableRegularity, "7.2"),
    (Rule::ListItems, "7.2"),
    (Rule::LblLBody, "7.2"),
    (Rule::HeadingNesting, "7.4.2"),
];

/// The checker's finding that the catalog's `MarkInfo` doesn't say the document is tagged, which
/// ISO 14289-1 requires in clause 6.2 rather than 7.1.
const NOT_MARKED: &str = "The document isn't marked as tagged (MarkInfo Marked)";

/// Check `doc` against what PDF/UA-1 requires and can be decided from it.
pub fn verify(doc: &Document) -> Verification {
    let declared = pdfcraft_preflight::declared(doc);
    let catalog = catalog(doc);
    let tagged = crate::structure::has_struct_tree(doc);
    let mut issues = Vec::new();
    let mut own = |clause, fix, finding| issues.push(Issue { clause, fix, rule: None, finding });

    if !pdfcraft_preflight::header_version_allowed(doc) {
        own("6.1", Fix::Auto, Finding::plain(None, "The file header isn't %PDF-1.0 to %PDF-1.7"));
    }
    if !declared.metadata {
        // A packet that is there but can't be read isn't replaced: what else it holds would go.
        let fix = if catalog.get(b"Metadata").is_some() { Fix::Manual } else { Fix::Auto };
        own("7.1", fix, Finding::plain(None, "The document has no readable XMP metadata"));
    }
    match declared.pdfua {
        None => own("5", Fix::Auto, Finding::plain(None, "The metadata doesn't identify the file as PDF/UA-1")),
        Some(PART) => {}
        // Another part's file is a PDF 2.0 file with requirements of its own: not rewritten here.
        Some(n) => {
            own("5", Fix::Manual, Finding::worded(None, "The metadata identifies the file as PDF/UA-{n}, not PDF/UA-1", vec![("{n}", n.to_string())]))
        }
    }
    if declared.title.is_none() {
        let fix = if info_title(doc).is_some() { Fix::Auto } else { Fix::Title };
        own("7.1", fix, Finding::plain(None, "The metadata has no title (dc:title)"));
    }
    if !flag(doc, &catalog, b"ViewerPreferences", b"DisplayDocTitle") {
        // The checker's own sentence for it, already in its list.
        own("7.1", Fix::Auto, Finding::plain(None, "The window shows the file name, not the title (Initial View > Show)"));
    }
    if flag(doc, &catalog, b"MarkInfo", b"Suspects") {
        own("7.1", Fix::Manual, Finding::plain(None, "The document's tags are marked as possibly wrong (MarkInfo Suspects)"));
    }
    if flag(doc, &catalog, b"AcroForm", b"NeedsRendering") {
        own("7.15", Fix::Manual, Finding::plain(None, "The document is a dynamic XFA form"));
    }
    if let Some(lang) = text(doc, &catalog, b"Lang")
        && !is_language_tag(&lang)
    {
        own("7.2", Fix::Language, Finding::worded(None, "The document language {} isn't a language tag such as en-US", vec![("{}", lang)]));
    }

    let options = Options { rules: REQUIRED.iter().map(|(r, _)| *r).chain(Rule::ALL.into_iter().filter(|r| r.manual())).collect(), pages: None };
    let report = crate::check(doc, &options);
    let mut manual = Vec::new();
    for result in report.results {
        if result.status == Status::Manual {
            manual.push(result.rule);
            continue;
        }
        let Some((_, clause)) = REQUIRED.iter().find(|(r, _)| *r == result.rule) else { continue };
        for finding in result.findings {
            let (clause, fix) = match result.rule {
                Rule::TaggedPdf if finding.pattern == NOT_MARKED => ("6.2", if tagged { Fix::Auto } else { Fix::Manual }),
                Rule::PrimaryLanguage => (*clause, Fix::Language),
                Rule::TabOrder => (*clause, Fix::Auto),
                _ => (*clause, Fix::Manual),
            };
            issues.push(Issue { clause, fix, rule: Some(result.rule), finding });
        }
    }
    Verification { issues, manual, declared: declared.pdfua }
}

/// What [`fix`] is given.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FixOptions {
    /// The document language to set (a language tag such as `en-US`); `None` leaves it as it is.
    pub language: Option<String>,
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum PdfUaError {
    #[error("{0:?} isn't a language tag (for example en-US)")]
    Language(String),
    #[error("{0}")]
    Cos(#[from] CosError),
}

/// Make the changes PDF/UA-1 asks of the catalog and the pages that need no judgement; what was
/// done, in English. Nothing is changed when the language given isn't a language tag.
pub fn fix(doc: &mut Document, options: &FixOptions) -> Result<Vec<String>, PdfUaError> {
    let language = options.language.as_deref().map(str::trim).filter(|l| !l.is_empty());
    if let Some(l) = language
        && !is_language_tag(l)
    {
        return Err(PdfUaError::Language(l.to_owned()));
    }
    let mut done = Vec::new();
    if pdfcraft_preflight::allow_header_version(doc) {
        done.push("Rewrote the file header".to_owned());
    }
    let root = doc.root().ok_or(CosError::Syntax { offset: 0, detail: "no catalog".into() })?;
    let catalog = catalog(doc);
    if !flag(doc, &catalog, b"ViewerPreferences", b"DisplayDocTitle") {
        set_flag(doc, root, &catalog, b"ViewerPreferences", b"DisplayDocTitle")?;
        done.push("Showed the document title in the title bar".to_owned());
    }
    // Saying a document is tagged when it has no tags would be false: it is tagged first.
    if crate::structure::has_struct_tree(doc) && !flag(doc, &catalog, b"MarkInfo", b"Marked") {
        let catalog = self::catalog(doc);
        set_flag(doc, root, &catalog, b"MarkInfo", b"Marked")?;
        done.push("Marked the document as tagged".to_owned());
    }
    if let Some(l) = language
        && text(doc, &self::catalog(doc), b"Lang").as_deref() != Some(l)
    {
        doc.update_dict(root, |c| c.set(b"Lang".to_vec(), Object::String(PdfString::text(l))))?;
        done.push(format!("Set the document language to {l}"));
    }
    let mut tabs = 0usize;
    for page in pdfcraft_model::pages(doc) {
        let annotated = page.dict.get(b"Annots").map(|a| doc.resolve(a)).and_then(|a| a.as_array().map(|a| !a.is_empty())).unwrap_or(false);
        if annotated && page.dict.name(b"Tabs") != Some(b"S") {
            doc.update_dict(page.obj, |d| d.set(b"Tabs".to_vec(), Object::name("S")))?;
            tabs = tabs.saturating_add(1);
        }
    }
    if tabs > 0 {
        done.push(format!("{tabs}: set pages with annotations to tab in structure order"));
    }
    Ok(done)
}

/// Whether `tag` is written as a language tag (BCP 47's shape, as ISO 14289-1 §7.2 reads it): a
/// primary subtag of one to eight letters, then subtags of one to eight letters or digits, each
/// after a hyphen.
pub fn is_language_tag(tag: &str) -> bool {
    let mut parts = tag.split('-');
    let ok = |s: &str, letters_only: bool| {
        (1..=8).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphabetic() || (!letters_only && b.is_ascii_digit()))
    };
    parts.next().is_some_and(|p| ok(p, true)) && parts.all(|p| ok(p, false))
}

fn catalog(doc: &Document) -> Dict {
    doc.root().and_then(|r| doc.get(r).as_dict().cloned()).unwrap_or_default()
}

fn text(doc: &Document, d: &Dict, key: &[u8]) -> Option<String> {
    d.get(key).map(|o| doc.resolve(o)).and_then(|o| o.as_string().map(|s| s.to_text())).map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
}

fn info_title(doc: &Document) -> Option<String> {
    let info = doc.trailer().get(b"Info").map(|i| doc.resolve(i)).and_then(|i| i.as_dict().cloned())?;
    text(doc, &info, b"Title")
}

/// Whether the catalog's dictionary `entry` (direct or not) sets `key` to true.
fn flag(doc: &Document, catalog: &Dict, entry: &[u8], key: &[u8]) -> bool {
    catalog
        .get(entry)
        .map(|e| doc.resolve(e))
        .and_then(|e| e.as_dict().and_then(|d| d.get(key).map(|v| matches!(&*doc.resolve(v), Object::Bool(true)))))
        .unwrap_or(false)
}

/// Set `key` to true in the catalog's dictionary `entry`: where it is, when it is an object of its
/// own, else in a copy written into the catalog.
fn set_flag(doc: &mut Document, root: pdfcraft_cos::ObjRef, catalog: &Dict, entry: &[u8], key: &[u8]) -> Result<(), CosError> {
    if let Some(Object::Ref(r)) = catalog.get(entry)
        && doc.get(*r).as_dict().is_some()
    {
        let r = *r;
        return doc.update_dict(r, |d| d.set(key.to_vec(), Object::Bool(true)));
    }
    let mut d = catalog.get(entry).map(|e| doc.resolve(e)).and_then(|e| e.as_dict().cloned()).unwrap_or_default();
    d.set(key.to_vec(), Object::Bool(true));
    doc.update_dict(root, |c| c.set(entry.to_vec(), Object::Dict(d)))
}

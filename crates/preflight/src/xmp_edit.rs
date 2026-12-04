//! The XMP packet Convert to PDF/A leaves in the catalog: the packet the document has, edited in
//! place, rather than a new one made from the document information alone, so that what else it
//! says (a PDF/UA identification, custom properties, history) stays.
//!
//! The edit takes out the properties conversion writes afresh (the PDF/A identification and the
//! properties the document information mirrors, ISO 19005-2 §6.6.3) wherever and however the
//! packet writes them, and adds one `rdf:Description` holding them. Every other property stays
//! byte for byte, except what PDF/A forbids and can't be mended: a property of a predefined schema
//! whose value doesn't have its type (6.6.2.3.1), and one of a schema the packet doesn't describe
//! whose value isn't simple text (6.6.2.3.3), which are taken out and reported. A schema PDF/A
//! doesn't predefine and the packet doesn't describe gets a description: PDF/UA's identification
//! its own, any other one as Text properties.
//!
//! The packet is read twice: as a tree, to decide, and as events with their byte spans, to know
//! where each property is. A packet that can't be read or edited safely (not UTF-8, not
//! well-formed, an extension schema list that isn't a bag) is replaced by a new one, and that is
//! reported too.

use std::collections::BTreeSet;
use std::ops::Range;

use craft_xml::Event;
use pdfcraft_cos::Document;

use crate::xmp::{self, NsScope, PDFA_ID, PDFUA_ID, esc};

const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const XML: &str = "http://www.w3.org/XML/1998/namespace";
const EXTENSION: &str = "http://www.aiim.org/pdfa/ns/extension/";
const SCHEMA: &str = "http://www.aiim.org/pdfa/ns/schema#";
const PROPERTY: &str = "http://www.aiim.org/pdfa/ns/property#";

/// The extension schema description of the PDF/UA identification schema (ISO 14289-1 §5), which
/// a PDF/A-1 to -3 packet needs before it may hold `pdfuaid:part` (ISO 19005-2 §6.6.2.3). It
/// declares the namespaces it uses itself, so it can go into an existing `rdf:Bag`.
const PDFUA_SCHEMA: &str = concat!(
    r#"<rdf:li rdf:parseType="Resource" xmlns:pdfaSchema="http://www.aiim.org/pdfa/ns/schema#" xmlns:pdfaProperty="http://www.aiim.org/pdfa/ns/property#">"#,
    r#"<pdfaSchema:schema>PDF/UA identification schema</pdfaSchema:schema><pdfaSchema:namespaceURI>http://www.aiim.org/pdfua/ns/id/</pdfaSchema:namespaceURI><pdfaSchema:prefix>pdfuaid</pdfaSchema:prefix>"#,
    r#"<pdfaSchema:property><rdf:Seq>"#,
    r#"<rdf:li rdf:parseType="Resource"><pdfaProperty:name>part</pdfaProperty:name><pdfaProperty:valueType>Integer</pdfaProperty:valueType><pdfaProperty:category>internal</pdfaProperty:category><pdfaProperty:description>The part of ISO 14289 the file conforms to</pdfaProperty:description></rdf:li>"#,
    r#"<rdf:li rdf:parseType="Resource"><pdfaProperty:name>amd</pdfaProperty:name><pdfaProperty:valueType>Text</pdfaProperty:valueType><pdfaProperty:category>internal</pdfaProperty:category><pdfaProperty:description>The amendment of that part</pdfaProperty:description></rdf:li>"#,
    r#"<rdf:li rdf:parseType="Resource"><pdfaProperty:name>corr</pdfaProperty:name><pdfaProperty:valueType>Text</pdfaProperty:valueType><pdfaProperty:category>internal</pdfaProperty:category><pdfaProperty:description>The corrigendum of that part</pdfaProperty:description></rdf:li>"#,
    r#"</rdf:Seq></pdfaSchema:property></rdf:li>"#,
);

/// How many property or schema names a report lists before it says how many more there are.
const MAX_LISTED: usize = 10;

/// The XMP packet Convert to PDF/A gives `doc`, whose catalog has the packet `existing` (`None`:
/// none, or one that couldn't be decoded), declaring `level`; and what it did that the conversion
/// reports, in English.
pub(crate) fn update(doc: &Document, existing: Option<&[u8]>, level: crate::Level) -> (String, Vec<String>) {
    let Some(bytes) = existing else { return (xmp::packet(doc, level), Vec::new()) };
    edit(doc, bytes, level).unwrap_or_else(|why| replaced(doc, level, why))
}

/// A new packet for `doc` declaring `level`, in place of one that `why` (`isn't UTF-8`) says
/// can't be kept, and the report that says so.
pub(crate) fn replaced(doc: &Document, level: crate::Level, why: &str) -> (String, Vec<String>) {
    (xmp::packet(doc, level), vec![format!("Replaced the XMP metadata, which {why}, with metadata made from the document information")])
}

/// A property of one of the packet's descriptions.
struct Prop {
    /// Its namespace URI, empty when its name has none.
    ns: String,
    local: String,
    /// Its name as the packet writes it.
    written: String,
    /// Its bytes: an element from its start tag to past its end tag, an attribute from the white
    /// space before it to past its closing quote.
    span: Range<usize>,
    /// Whether its value is simple: an attribute, or an element holding text (or an
    /// `rdf:resource`) and nothing else.
    simple: bool,
}

/// Where extension schema descriptions go.
enum Container {
    /// The packet has no `pdfaExtension:schemas`.
    None,
    /// The first one is one `rdf:Bag`: its span (empty: insert there) and, when the bag is a
    /// self-closed element, its name, to write it open.
    Bag(Range<usize>, Option<String>),
    /// The first one is something else.
    Other,
}

/// What [`scan`] found in a packet.
struct Scan {
    props: Vec<Prop>,
    /// The descriptions: each one's span and the indexes of its properties in `props`.
    descriptions: Vec<(Range<usize>, Vec<usize>)>,
    /// The first description's `rdf:about`.
    about: Option<String>,
    /// Where `</rdf:RDF>` starts.
    rdf_end: Option<usize>,
    container: Container,
}

fn edit(doc: &Document, bytes: &[u8], level: crate::Level) -> Result<(String, Vec<String>), &'static str> {
    let text = std::str::from_utf8(bytes).map_err(|_| "isn't UTF-8")?;
    let tree = xmp::parse(text).filter(|t| xmp::prefixes_declared(t, &NsScope::root())).ok_or("isn't well-formed XML")?;
    let scan = scan(text).ok_or("isn't well-formed XML")?;
    let rdf_end = scan.rdf_end.ok_or("has no rdf:RDF to add to")?;
    let info = xmp::info_properties(doc);
    let rewritten = |p: &Prop| {
        (p.ns == PDFA_ID && matches!(p.local.as_str(), "part" | "conformance")) || info.iter().any(|(ns, local, _)| p.ns == *ns && p.local == *local)
    };
    let mistyped: BTreeSet<String> = crate::xmp_types::mistyped(&tree).into_keys().map(|(name, _)| name).collect();
    let described = crate::xmp_extension::described_namespaces(&tree);

    let mut removed = vec![false; scan.props.len()];
    let (mut mistyped_names, mut unknown_names) = (Vec::new(), Vec::new());
    // Undescribed schemas, in the order the packet first uses them: namespace, prefix, properties.
    let mut undescribed: Vec<(&str, &str, Vec<usize>)> = Vec::new();
    for ((i, p), remove) in scan.props.iter().enumerate().zip(removed.iter_mut()) {
        if rewritten(p) {
            *remove = true;
        } else if let Some(prefix) = crate::xmp_types::predefined_prefix(&p.ns) {
            if mistyped.contains(&format!("{prefix}:{}", p.local)) {
                *remove = true;
                mistyped_names.push(p.written.as_str());
            }
        } else if p.ns != PDFA_ID && p.ns != EXTENSION && !described.contains(&p.ns) {
            let prefix = p.written.split_once(':').map_or("", |(prefix, _)| prefix);
            match undescribed.iter_mut().find(|(ns, _, _)| *ns == p.ns) {
                Some((_, _, members)) => members.push(i),
                None => undescribed.push((&p.ns, prefix, vec![i])),
            }
        }
    }
    let (mut schemas, mut schema_names) = (String::new(), Vec::new());
    for (ns, prefix, members) in &undescribed {
        if *ns == PDFUA_ID {
            schemas.push_str(PDFUA_SCHEMA);
            schema_names.push(*prefix);
        } else if !ns.is_empty() && !prefix.is_empty() && members.iter().all(|&i| scan.props.get(i).is_some_and(|p| p.simple)) {
            let locals: Vec<&str> = members.iter().filter_map(|&i| scan.props.get(i)).map(|p| p.local.as_str()).collect();
            schemas.push_str(&text_schema(ns, prefix, &locals));
            schema_names.push(*prefix);
        } else {
            for &i in members {
                if let (Some(r), Some(p)) = (removed.get_mut(i), scan.props.get(i)) {
                    *r = true;
                    unknown_names.push(p.written.as_str());
                }
            }
        }
    }

    let about = scan.about.as_deref().unwrap_or_default();
    // The extension schema list a packet gets comes before the identification, which a later
    // conversion rewrites at the end, so converting again gives the same packet.
    let mut added = String::new();
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    if !schemas.is_empty() {
        match scan.container {
            Container::Bag(at, None) => edits.push((at, schemas)),
            Container::Bag(at, Some(name)) => edits.push((at, format!("<{name}>{schemas}</{name}>"))),
            Container::Other => return Err("has an extension schema list that isn't a bag"),
            Container::None => added.push_str(&format!(
                "\n  <rdf:Description rdf:about=\"{}\" xmlns:pdfaExtension=\"{EXTENSION}\">\
<pdfaExtension:schemas><rdf:Bag>{schemas}</rdf:Bag></pdfaExtension:schemas></rdf:Description>",
                esc(about)
            )),
        }
    }
    added.push_str("\n  ");
    added.push_str(xmp::pdfa_description(about, level, &info).trim_end());
    // After the last description, before the white space that ends the list.
    let insert_at = text.get(..rdf_end).map_or(rdf_end, |before| before.trim_end().len());
    edits.push((insert_at..insert_at, added));
    // A description left with no property goes, so converting again gives the same packet;
    // otherwise its properties go one by one. Each goes with the white space before it.
    let is_removed = |i: &usize| removed.get(*i).copied().unwrap_or(false);
    let with_space = |at: &Range<usize>| text.get(..at.start).map_or(at.start, |before| before.trim_end().len())..at.end;
    for (at, members) in &scan.descriptions {
        if !members.is_empty() && members.iter().all(is_removed) {
            edits.push((with_space(at), String::new()));
        } else {
            edits.extend(members.iter().filter(|i| is_removed(i)).filter_map(|&i| scan.props.get(i)).map(|p| (with_space(&p.span), String::new())));
        }
    }
    edits.sort_by_key(|(at, _)| (at.start, at.end));

    let mut out = String::with_capacity(text.len().saturating_add(edits.iter().map(|(_, s)| s.len()).sum()));
    let mut at = 0;
    for (range, replacement) in &edits {
        out.push_str(text.get(at..range.start).ok_or("couldn't be edited safely")?);
        out.push_str(replacement);
        at = range.end;
    }
    out.push_str(text.get(at..).ok_or("couldn't be edited safely")?);
    // What was edited is read back as the conversion and verification will read it.
    if xmp::parse(&out).filter(|t| xmp::prefixes_declared(t, &NsScope::root())).is_none() {
        return Err("couldn't be edited safely");
    }

    let mut notes = Vec::new();
    if !mistyped_names.is_empty() {
        notes.push(format!("Removed XMP properties whose values aren't of the type PDF/A requires: {}", listed(&mistyped_names)));
    }
    if !unknown_names.is_empty() {
        notes.push(format!("Removed XMP properties of schemas PDF/A doesn't know and that couldn't be described: {}", listed(&unknown_names)));
    }
    if !schema_names.is_empty() {
        notes.push(format!("Described the XMP schemas PDF/A doesn't predefine: {}", listed(&schema_names)));
    }
    Ok((out, notes))
}

/// The extension schema description of the schema `ns`, written with `prefix`, with each of
/// `locals` as a Text property.
fn text_schema(ns: &str, prefix: &str, locals: &[&str]) -> String {
    let mut seen = BTreeSet::new();
    let properties: String = locals
        .iter()
        .filter(|l| seen.insert(**l))
        .map(|l| {
            format!(
                "<rdf:li rdf:parseType=\"Resource\"><pdfaProperty:name>{}</pdfaProperty:name><pdfaProperty:valueType>Text</pdfaProperty:valueType>\
<pdfaProperty:category>external</pdfaProperty:category><pdfaProperty:description></pdfaProperty:description></rdf:li>",
                esc(l)
            )
        })
        .collect();
    format!(
        "<rdf:li rdf:parseType=\"Resource\" xmlns:pdfaSchema=\"{SCHEMA}\" xmlns:pdfaProperty=\"{PROPERTY}\">\
<pdfaSchema:schema>{p}</pdfaSchema:schema><pdfaSchema:namespaceURI>{n}</pdfaSchema:namespaceURI><pdfaSchema:prefix>{p}</pdfaSchema:prefix>\
<pdfaSchema:property><rdf:Seq>{properties}</rdf:Seq></pdfaSchema:property></rdf:li>",
        p = esc(prefix),
        n = esc(ns)
    )
}

/// `names` for a report, the first [`MAX_LISTED`] of them, in order, without repeats.
fn listed(names: &[&str]) -> String {
    let mut seen = BTreeSet::new();
    let unique: Vec<&str> = names.iter().copied().filter(|n| seen.insert(*n)).collect();
    let mut out = unique.iter().take(MAX_LISTED).copied().collect::<Vec<_>>().join(", ");
    if unique.len() > MAX_LISTED {
        out.push_str(&format!(" and {} more", unique.len().saturating_sub(MAX_LISTED)));
    }
    out
}

/// The properties of the packet `text`, where its first `rdf:RDF` ends, and where its first
/// extension schema list is; `None` when it isn't well-formed or an attribute can't be found in its
/// tag.
fn scan(text: &str) -> Option<Scan> {
    let mut events = xmp::options().events(text.as_bytes());
    let mut scanner = Scanner {
        text,
        scope: vec![("xml".to_owned(), XML.to_owned())],
        open: Vec::new(),
        out: Scan { props: Vec::new(), descriptions: Vec::new(), about: None, rdf_end: None, container: Container::None },
        schemas_children: 0,
        bag: None,
    };
    while let Some(event) = events.next().ok()? {
        match event {
            Event::Start { name, attrs } => scanner.start(name, &attrs, events.span())?,
            Event::End { .. } => scanner.end(events.span())?,
            _ => {}
        }
    }
    scanner.open.is_empty().then_some(scanner.out)
}

/// What an open element is to [`scan`].
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Rdf,
    /// The description at this index of [`Scan::descriptions`].
    Description(usize),
    /// The property at this index of [`Scan::props`].
    Property(usize),
    /// The first `pdfaExtension:schemas` property, at this index.
    Schemas(usize),
    /// The `rdf:Bag` of the first extension schema list.
    Bag,
    /// Inside the property at this index.
    Inside(usize),
    /// Outside the first `rdf:RDF`.
    Other,
    /// Inside the first `rdf:RDF` and not a description, or inside the extension schema list's
    /// bag: nothing there matters to the scan.
    Skip,
}

/// [`scan`]'s state between events.
struct Scanner<'t> {
    text: &'t str,
    /// The namespace declarations in scope: prefix (empty: the default namespace) and URI.
    scope: Vec<(String, String)>,
    /// Each open element: what it is, where its namespace declarations start in `scope`, and its
    /// start tag's span.
    open: Vec<(Kind, usize, Range<usize>)>,
    out: Scan,
    /// How many elements the first extension schema list holds.
    schemas_children: usize,
    /// The name of its bag, as written.
    bag: Option<String>,
}

impl Scanner<'_> {
    /// The namespace URI (empty: none) and local name of the qualified name `qname`.
    fn resolve(&self, qname: &str) -> (String, String) {
        let (prefix, local) = qname.split_once(':').unwrap_or(("", qname));
        let ns = self.scope.iter().rfind(|(p, _)| p == prefix).map(|(_, u)| u.clone()).unwrap_or_default();
        (ns, local.to_owned())
    }

    /// The property at `i` has an element inside: its value isn't simple.
    fn not_simple(&mut self, i: usize) {
        if let Some(p) = self.out.props.get_mut(i) {
            p.simple = false;
        }
    }

    fn start(&mut self, name: String, attrs: &[(String, String)], span: Range<usize>) -> Option<()> {
        let mark = self.scope.len();
        for (k, v) in attrs {
            if k == "xmlns" {
                self.scope.push((String::new(), v.clone()));
            } else if let Some(prefix) = k.strip_prefix("xmlns:") {
                self.scope.push((prefix.to_owned(), v.clone()));
            }
        }
        let (ns, local) = self.resolve(&name);
        let rdf = |l: &str| ns == RDF && local == l;
        let kind = match self.open.last().map(|(kind, _, _)| *kind) {
            None | Some(Kind::Other) if rdf("RDF") && self.out.rdf_end.is_none() => Kind::Rdf,
            None | Some(Kind::Other) => Kind::Other,
            Some(Kind::Rdf) if rdf("Description") => self.description(attrs, &span)?,
            Some(Kind::Rdf | Kind::Bag | Kind::Skip) => Kind::Skip,
            Some(Kind::Description(d)) => self.property(d, ns, local, &name, attrs, &span),
            Some(Kind::Schemas(i)) => {
                self.schemas_children = self.schemas_children.saturating_add(1);
                self.not_simple(i);
                if rdf("Bag") {
                    self.bag = Some(name);
                    Kind::Bag
                } else {
                    Kind::Inside(i)
                }
            }
            Some(Kind::Property(i) | Kind::Inside(i)) => {
                self.not_simple(i);
                Kind::Inside(i)
            }
        };
        self.open.push((kind, mark, span));
        Some(())
    }

    /// A description starts, at `span`: its attributes that are properties are found in its tag.
    fn description(&mut self, attrs: &[(String, String)], span: &Range<usize>) -> Option<Kind> {
        let d = self.out.descriptions.len();
        let mut members = Vec::new();
        let spans = attribute_spans(self.text.get(span.clone())?);
        for (k, v) in attrs {
            // A namespace declaration, or an attribute in no namespace: not a property.
            if k == "xmlns" || k.starts_with("xmlns:") || !k.contains(':') {
                continue;
            }
            let (ns, local) = self.resolve(k);
            if ns == RDF && local == "about" && self.out.about.is_none() {
                self.out.about = Some(v.clone());
            }
            if ns == RDF || ns == XML {
                continue;
            }
            let (_, at) = spans.iter().find(|(written, _)| *written == k.as_str())?;
            let at = span.start.checked_add(at.start)?..span.start.checked_add(at.end)?;
            if ns == EXTENSION && local == "schemas" && matches!(self.out.container, Container::None) {
                self.out.container = Container::Other;
            }
            members.push(self.out.props.len());
            self.out.props.push(Prop { ns, local, written: k.clone(), span: at, simple: true });
        }
        self.out.descriptions.push((span.clone(), members));
        Some(Kind::Description(d))
    }

    /// A property element of the description at `d` starts, at `span`.
    fn property(&mut self, d: usize, ns: String, local: String, name: &str, attrs: &[(String, String)], span: &Range<usize>) -> Kind {
        let simple = attrs.iter().all(|(k, _)| {
            k == "xmlns" || k.starts_with("xmlns:") || {
                let (ans, alocal) = self.resolve(k);
                (ans == XML && alocal == "lang") || (ans == RDF && alocal == "resource")
            }
        });
        let index = self.out.props.len();
        let first_list = ns == EXTENSION && local == "schemas" && matches!(self.out.container, Container::None);
        if first_list {
            // Until its bag is found.
            self.out.container = Container::Other;
        }
        if let Some((_, members)) = self.out.descriptions.get_mut(d) {
            members.push(index);
        }
        self.out.props.push(Prop { ns, local, written: name.to_owned(), span: span.clone(), simple });
        if first_list { Kind::Schemas(index) } else { Kind::Property(index) }
    }

    fn end(&mut self, span: Range<usize>) -> Option<()> {
        let (kind, mark, start) = self.open.pop()?;
        self.scope.truncate(mark);
        let closed_itself = start == span;
        let out = &mut self.out;
        match kind {
            // A self-closed rdf:RDF has nowhere to add to.
            Kind::Rdf if closed_itself => return None,
            Kind::Rdf => out.rdf_end = Some(span.start),
            Kind::Property(i) | Kind::Schemas(i) => {
                if let Some(p) = out.props.get_mut(i) {
                    p.span.end = span.end;
                }
                if matches!(kind, Kind::Schemas(_)) && self.schemas_children != 1 {
                    out.container = Container::Other;
                }
            }
            Kind::Description(d) => {
                if let Some((at, _)) = out.descriptions.get_mut(d) {
                    at.end = span.end;
                }
            }
            Kind::Bag if closed_itself => out.container = Container::Bag(span, self.bag.take()),
            Kind::Bag => out.container = Container::Bag(span.start..span.start, None),
            _ => {}
        }
        Some(())
    }
}

/// The attributes of the start tag `tag` (`<name a="1" b='2'>`): each one's name as written and
/// its extent, from the white space before it to past its closing quote.
fn attribute_spans(tag: &str) -> Vec<(&str, Range<usize>)> {
    let b = tag.as_bytes();
    let space = |i: usize| b.get(i).is_some_and(u8::is_ascii_whitespace);
    let mut out = Vec::new();
    // Past `<` and the element name.
    let mut i = b.iter().position(|c| c.is_ascii_whitespace() || matches!(c, b'/' | b'>')).unwrap_or(b.len());
    loop {
        let start = i;
        while space(i) {
            i += 1;
        }
        let name_start = i;
        while b.get(i).is_some_and(|c| !c.is_ascii_whitespace() && !matches!(c, b'=' | b'/' | b'>')) {
            i += 1;
        }
        let name_end = i;
        while space(i) {
            i += 1;
        }
        if name_end == name_start || b.get(i) != Some(&b'=') {
            break;
        }
        i += 1;
        while space(i) {
            i += 1;
        }
        let Some(&quote) = b.get(i).filter(|c| matches!(c, b'"' | b'\'')) else { break };
        i += 1;
        while b.get(i).is_some_and(|&c| c != quote) {
            i += 1;
        }
        if b.get(i).is_none() {
            break;
        }
        i += 1;
        // The name ends at an ASCII byte, so this is at a char boundary.
        out.push((tag.get(name_start..name_end).unwrap_or_default(), start..i));
    }
    out
}

#[cfg(test)]
mod tests;

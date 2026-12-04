use super::*;
use crate::Level;
use crate::xmp::{PDFA_ID, PDFUA_ID, identifier};

/// A document whose information dictionary holds `info`, with no XMP of its own.
fn doc_with(info: &str) -> Document {
    let objs = ["<< /Type /Catalog /Pages 2 0 R >>", "<< /Type /Pages /Kids [] /Count 0 >>"];
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(b"xref\n0 3\n0000000000 65535 f \n");
    for o in offsets {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size 3 /Root 1 0 R /Info << {info} >> >>\nstartxref\n{xref}\n%%EOF\n").as_bytes());
    Document::open(std::sync::Arc::new(out)).unwrap()
}

fn wrap(descriptions: &str) -> String {
    format!(
        "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n \
         <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n{descriptions}\n </rdf:RDF>\n</x:xmpmeta>\n\
         <!-- padding -->\n<?xpacket end=\"w\"?>"
    )
}

/// What PDF/A verification finds wrong with the metadata of the packet `xmp`: how many mistyped
/// properties, incomplete extension schema descriptions, wrong prefixes and lists that aren't bags.
fn metadata_problems(xmp: &str) -> (usize, usize, usize, usize) {
    let tree = xmp::parse(xmp).expect("well-formed");
    let mut f = crate::xmp_extension::Findings::default();
    f.add(pdfcraft_cos::ObjRef::new(3, 0), &tree);
    (crate::xmp_types::mistyped(&tree).len(), f.missing.len(), f.prefixes.len(), f.not_bag.len())
}

#[test]
fn the_packet_is_kept_and_only_what_pdfa_needs_changes() {
    let doc = doc_with("/Title (Report) /Creator (PdfCraft)");
    let old = wrap(
        "  <rdf:Description rdf:about=\"uuid:1\" xmlns:pdfaid=\"http://www.aiim.org/pdfa/ns/id/\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\"\n    \
         pdfaid:part=\"1\" pdfaid:conformance='A' xmp:CreatorTool=\"Old tool\"/>\n  \
         <rdf:Description rdf:about=\"uuid:1\" xmlns:d=\"http://purl.org/dc/elements/1.1/\" xmlns:pdfuaid=\"http://www.aiim.org/pdfua/ns/id/\" \
         xmlns:pdfx=\"http://ns.adobe.com/pdfx/1.3/\" xmlns:xmpMM=\"http://ns.adobe.com/xap/1.0/mm/\" xmlns:my=\"urn:mine\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\">\n   \
         <d:title><rdf:Alt><rdf:li xml:lang=\"x-default\">Old title</rdf:li></rdf:Alt></d:title>\n   \
         <pdfuaid:part>1</pdfuaid:part>\n   <pdfx:Project>Apollo &amp; co</pdfx:Project>\n   \
         <xmpMM:DocumentID>uuid:doc</xmpMM:DocumentID>\n   <my:Thing><rdf:Seq><rdf:li>x</rdf:li></rdf:Seq></my:Thing>\n   \
         <xmp:CreateDate>yesterday</xmp:CreateDate>\n  </rdf:Description>",
    );
    let (new, notes) = update(&doc, Some(old.as_bytes()), Level::A2b);
    // The identification and the information's properties are PDF/A's...
    assert_eq!(identifier(&new, PDFA_ID, "part").as_deref(), Some("2"), "{new}");
    assert_eq!(identifier(&new, PDFA_ID, "conformance").as_deref(), Some("B"));
    assert_eq!(xmp::title(&new).as_deref(), Some("Report"));
    assert!(new.contains("<xmp:CreatorTool>PdfCraft</xmp:CreatorTool>"), "{new}");
    for gone in ["pdfaid:part=", "conformance='A'", "Old tool", "Old title", "<d:title>"] {
        assert!(!new.contains(gone), "{gone}: {new}");
    }
    // ...the rest stays as it was, and is described where PDF/A needs it.
    assert_eq!(identifier(&new, PDFUA_ID, "part").as_deref(), Some("1"));
    for kept in ["<pdfx:Project>Apollo &amp; co</pdfx:Project>", "<xmpMM:DocumentID>uuid:doc</xmpMM:DocumentID>", "<!-- padding -->"] {
        assert!(new.contains(kept), "{kept}: {new}");
    }
    // The description that held nothing else is gone.
    assert!(!new.contains("xmlns:pdfaid=\"http://www.aiim.org/pdfa/ns/id/\" xmlns:xmp"), "{new}");
    let tree = xmp::parse(&new).unwrap();
    let described = crate::xmp_extension::described_namespaces(&tree);
    assert_eq!(described, [PDFUA_ID, "http://ns.adobe.com/pdfx/1.3/"]);
    // What PDF/A can't keep is taken out, and said.
    assert!(!new.contains("my:Thing") && !new.contains("yesterday"), "{new}");
    assert_eq!(
        notes,
        [
            "Removed XMP properties whose values aren't of the type PDF/A requires: xmp:CreateDate",
            "Removed XMP properties of schemas PDF/A doesn't know and that couldn't be described: my:Thing",
            "Described the XMP schemas PDF/A doesn't predefine: pdfuaid, pdfx",
        ]
    );
    assert_eq!(metadata_problems(&new), (0, 0, 0, 0));
    // The added descriptions describe the packet's resource.
    assert!(!new.contains("rdf:about=\"\""), "{new}");
    // Converting again gives the same packet, and says nothing more.
    assert_eq!(update(&doc, Some(new.as_bytes()), Level::A2b), (new.clone(), Vec::new()));
}

#[test]
fn schemas_are_described_in_the_list_the_packet_has() {
    let doc = doc_with("/Title (T)");
    let list = |bag: &str| {
        wrap(&format!(
            "  <rdf:Description rdf:about=\"\" xmlns:pdfaExtension=\"http://www.aiim.org/pdfa/ns/extension/\" \
             xmlns:pdfaSchema=\"http://www.aiim.org/pdfa/ns/schema#\">\n   <pdfaExtension:schemas>{bag}</pdfaExtension:schemas>\n  </rdf:Description>\n  \
             <rdf:Description rdf:about=\"\" xmlns:pdfuaid=\"http://www.aiim.org/pdfua/ns/id/\" pdfuaid:part=\"1\"/>"
        ))
    };
    for bag in ["<rdf:Bag>\n   </rdf:Bag>", "<rdf:Bag/>"] {
        let (new, notes) = update(&doc, Some(list(bag).as_bytes()), Level::A2b);
        assert_eq!(new.matches("<pdfaExtension:schemas>").count(), 1, "{new}");
        assert_eq!(new.matches("pdfaSchema:namespaceURI>").count(), 2, "{new}");
        assert_eq!(identifier(&new, PDFUA_ID, "part").as_deref(), Some("1"));
        assert_eq!(notes, ["Described the XMP schemas PDF/A doesn't predefine: pdfuaid"]);
        assert_eq!(metadata_problems(&new), (0, 0, 0, 0), "{new}");
    }
    // A schema the packet describes isn't described again.
    let described = list(&format!("<rdf:Bag>{PDFUA_SCHEMA}</rdf:Bag>"));
    let (new, notes) = update(&doc, Some(described.as_bytes()), Level::A2b);
    assert_eq!(new.matches("pdfaSchema:namespaceURI>").count(), 2, "{new}");
    assert!(notes.is_empty(), "{notes:?}");
    // A list that isn't a bag can't take one: the packet is replaced, and that is said.
    let (new, notes) = update(&doc, Some(list("<rdf:Seq/>").as_bytes()), Level::A2b);
    assert_eq!(new, xmp::packet(&doc, Level::A2b));
    assert_eq!(
        notes,
        ["Replaced the XMP metadata, which has an extension schema list that isn't a bag, with metadata made from the document information"]
    );
}

#[test]
fn a_packet_that_cant_be_edited_is_replaced_and_said_so() {
    let doc = doc_with("/Title (T)");
    let fresh = xmp::packet(&doc, Level::A3b);
    for (packet, why) in [
        (&b"<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"r\"/>\xFF</x:xmpmeta>"[..], "isn't UTF-8"),
        (b"<x:xmpmeta><rdf:RDF>", "isn't well-formed XML"),
        (b"<rdf:Description xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" undeclared:x=\"1\"/>", "isn't well-formed XML"),
        (
            b"<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"/></x:xmpmeta>",
            "isn't well-formed XML",
        ),
        (b"<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"/>", "has no rdf:RDF to add to"),
    ] {
        let (new, notes) = update(&doc, Some(packet), Level::A3b);
        assert_eq!(new, fresh);
        assert_eq!(notes, [format!("Replaced the XMP metadata, which {why}, with metadata made from the document information")]);
    }
    // No packet: a new one, nothing to say.
    assert_eq!(update(&doc, None, Level::A3b), (fresh, Vec::new()));
}

#[test]
fn attributes_are_found_in_their_tags() {
    let tag = "<rdf:Description a=\"1\"  b = 'x>\"y' c=\"\"/>";
    let found: Vec<_> = attribute_spans(tag).into_iter().map(|(n, at)| (n, &tag[at])).collect();
    assert_eq!(found, [("a", " a=\"1\""), ("b", "  b = 'x>\"y'"), ("c", " c=\"\"")]);
    for hostile in ["", "<", "<a", "<a b", "<a b=", "<a b='", "<a =\"1\"", "<é ü=\"ö\">"] {
        let _ = attribute_spans(hostile);
    }
}

#[test]
fn hostile_packets_do_not_panic() {
    let doc = doc_with("/Title (T)");
    for packet in [
        "",
        "<",
        "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description/></rdf:RDF>",
        "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description rdf:about=\"&quot;\" xmlns:p=\"urn:é\" p:é=\"ü\"/></rdf:RDF>",
        "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description><rdf:RDF><rdf:Description xmlns:q=\"urn:q\" q:x=\"1\"/></rdf:RDF></rdf:Description></rdf:RDF>",
        "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" xmlns=\"urn:d\"><rdf:Description><bare>1</bare></rdf:Description></rdf:RDF>",
    ] {
        let (new, _) = update(&doc, Some(packet.as_bytes()), Level::A2b);
        assert!(xmp::parse(&new).is_some(), "{packet} gave {new}");
        assert_eq!(identifier(&new, PDFA_ID, "part").as_deref(), Some("2"), "{packet} gave {new}");
    }
}

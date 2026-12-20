//! Text extraction from documents, built from minimal in-test files.

use farm_core::docs::{DocCache, extract_text, is_document, xml_text};
use std::io::Write;
use std::path::Path;

fn zip_with(path: &Path, parts: &[(&str, &str)]) {
    let mut z = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    for (name, body) in parts {
        z.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        z.write_all(body.as_bytes()).unwrap();
    }
    z.finish().unwrap();
}

fn stream_obj(body: &str) -> String {
    format!("<< /Length {} >>\nstream\n{body}\nendstream", body.len())
}

/// A one-page PDF whose objects are `body` (objects 4 and up); object 4 is
/// the page content, object 5 the font `/F1`.
fn pdf_with(content: &str, font_objs: &[String]) -> Vec<u8> {
    let mut objs = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_owned(),
        stream_obj(content),
    ];
    objs.extend_from_slice(font_objs);
    write_pdf(&objs)
}

/// Serializes `objs` (numbered from 1) with a cross-reference table; the
/// first object is the catalog.
fn write_pdf(objs: &[String]) -> Vec<u8> {
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offs = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offs.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for o in offs {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objs.len() + 1
        )
        .as_bytes(),
    );
    out
}

/// A PDF of `n` pages, page `i` reading "page i".
fn pdf_pages(n: usize) -> Vec<u8> {
    let mut objs = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        format!(
            "<< /Type /Pages /Kids [{}] /Count {n} >>",
            (0..n)
                .map(|i| format!("{} 0 R", 4 + 2 * i))
                .collect::<Vec<_>>()
                .join(" ")
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
    ];
    for i in 0..n {
        objs.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Contents {} 0 R /Resources << /Font << /F1 3 0 R >> >> >>",
            5 + 2 * i
        ));
        objs.push(stream_obj(&format!(
            "BT /F1 18 Tf 20 100 Td (page {}) Tj ET",
            i + 1
        )));
    }
    write_pdf(&objs)
}

fn minimal_pdf(text: &str) -> Vec<u8> {
    pdf_with(
        &format!("BT /F1 18 Tf 20 100 Td ({text}) Tj ET"),
        &["<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned()],
    )
}

/// Text shown with a CID font (Identity-H) whose glyph ids are not
/// character codes; only the ToUnicode map says what they mean. Word and
/// calibre emit PDFs like this.
fn cid_pdf() -> Vec<u8> {
    let cmap = "/CIDInit /ProcSet findresource begin 12 dict begin begincmap\n\
        1 begincodespacerange <0000> <FFFF> endcodespacerange\n\
        4 beginbfchar <0003> <0020> <0024> <0041> <0025> <0042> <0026> <0043> endbfchar\n\
        endcmap end end";
    pdf_with(
        "BT /F1 18 Tf 20 100 Td <00240025002600030024> Tj ET",
        &[
            "<< /Type /Font /Subtype /Type0 /BaseFont /Test /Encoding /Identity-H /DescendantFonts [6 0 R] /ToUnicode 7 0 R >>".to_owned(),
            "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /Test /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /DW 600 >>".to_owned(),
            stream_obj(cmap),
        ],
    )
}

#[test]
fn xml_becomes_lines_tabs_and_decoded_entities() {
    let xml = r#"<?xml version="1.0"?><w:body><w:p><w:r><w:t>A &amp; B &lt;x&gt; &#65;&#x42;</w:t></w:r></w:p><w:p><w:t>one</w:t><w:tab/><w:t>two</w:t><w:br/><w:t>three</w:t></w:p></w:body>"#;
    assert_eq!(xml_text(xml), "A & B <x> AB\none\ttwo\nthree\n");
    assert_eq!(xml_text("a &bogus; b & c &"), "a &bogus; b & c &");
    assert_eq!(xml_text("<p>unterminated <b"), "unterminated ");
}

#[test]
fn word_excel_powerpoint_and_opendocument_files_yield_text() {
    let dir = crate::tmp();
    let d = |n: &str| dir.path().join(n);

    zip_with(
        &d("a.docx"),
        &[(
            "word/document.xml",
            "<w:p><w:t>Hello docx</w:t></w:p><w:p><w:t>Second</w:t></w:p>",
        )],
    );
    assert_eq!(extract_text(&d("a.docx")).unwrap(), "Hello docx\nSecond\n");

    zip_with(
        &d("a.xlsx"),
        &[(
            "xl/sharedStrings.xml",
            "<sst><si><t>Name</t></si><si><t>Total</t></si></sst>",
        )],
    );
    assert_eq!(extract_text(&d("a.xlsx")).unwrap(), "Name\nTotal\n");

    zip_with(
        &d("a.pptx"),
        &[
            ("ppt/slides/slide10.xml", "<a:p><a:t>ten</a:t></a:p>"),
            ("ppt/slides/slide2.xml", "<a:p><a:t>two</a:t></a:p>"),
            ("ppt/slides/slide1.xml", "<a:p><a:t>one</a:t></a:p>"),
            ("ppt/slides/_rels/slide1.xml.rels", "<x>ignored</x>"),
        ],
    );
    assert_eq!(
        extract_text(&d("a.pptx")).unwrap(),
        "one\ntwo\nten\n",
        "natural slide order"
    );

    zip_with(
        &d("a.odt"),
        &[(
            "content.xml",
            "<office:text><text:h>Title</text:h><text:p>Body<text:line-break/>next</text:p></office:text>",
        )],
    );
    assert_eq!(extract_text(&d("a.odt")).unwrap(), "Title\nBody\nnext\n");
}

#[test]
fn pdf_text_with_glyph_ids_is_read_through_the_tounicode_map() {
    let dir = crate::tmp();
    let p = dir.path().join("cid.pdf");
    std::fs::write(&p, cid_pdf()).unwrap();
    let text = extract_text(&p).unwrap();
    assert!(text.contains("ABC A"), "{text:?}");
}

#[test]
fn pdf_glyphs_become_words_and_lines() {
    let dir = crate::tmp();
    let p = dir.path().join("lines.pdf");
    let content =
        "BT /F1 18 Tf 20 150 Td (Hello) Tj 70 0 Td (world) Tj -70 -30 Td (Next) Tj ( line) Tj ET";
    let font = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned();
    std::fs::write(&p, pdf_with(content, &[font])).unwrap();
    let text = extract_text(&p).unwrap();
    assert!(text.contains("Hello world\nNext line"), "{text:?}");
}

#[test]
fn pdf_pages_keep_their_order_when_read_in_parallel() {
    let dir = crate::tmp();
    let p = dir.path().join("many.pdf");
    std::fs::write(&p, pdf_pages(40)).unwrap();
    let text = extract_text(&p).unwrap();
    let found: Vec<usize> = text
        .lines()
        .filter_map(|l| l.strip_prefix("page ")?.parse().ok())
        .collect();
    assert_eq!(found, (1..=40).collect::<Vec<_>>());
}

#[test]
fn pdf_text_is_extracted() {
    let dir = crate::tmp();
    let p = dir.path().join("a.pdf");
    std::fs::write(&p, minimal_pdf("Hello PDF world")).unwrap();
    let text = extract_text(&p).unwrap();
    assert!(text.contains("Hello PDF world"), "{text:?}");
}

#[test]
fn damaged_and_empty_documents_fail_cleanly() {
    let dir = crate::tmp();
    let d = |n: &str| dir.path().join(n);
    std::fs::write(d("bad.docx"), b"not a zip").unwrap();
    assert!(extract_text(&d("bad.docx")).is_err());
    zip_with(&d("wrong.docx"), &[("other.xml", "<p>x</p>")]);
    assert!(
        extract_text(&d("wrong.docx"))
            .unwrap_err()
            .to_string()
            .contains("missing")
    );
    zip_with(&d("empty.docx"), &[("word/document.xml", "<w:body/>")]);
    assert!(
        extract_text(&d("empty.docx"))
            .unwrap_err()
            .to_string()
            .contains("no text")
    );
    std::fs::write(d("junk.pdf"), b"%PDF-1.4 garbage \x00\xff").unwrap();
    assert!(
        extract_text(&d("junk.pdf")).is_err(),
        "no panic, a normal error"
    );
    std::fs::write(d("empty.pdf"), b"").unwrap();
    assert!(extract_text(&d("empty.pdf")).is_err());
    assert!(extract_text(&d("x.txt")).is_err());
    assert!(extract_text(&d("missing.pdf")).is_err());
}

#[test]
fn huge_text_is_cut_with_a_note() {
    let dir = crate::tmp();
    let body = "<w:p><w:t>0123456789</w:t></w:p>".repeat(500_000);
    zip_with(
        &dir.path().join("big.docx"),
        &[("word/document.xml", &body)],
    );
    let text = extract_text(&dir.path().join("big.docx")).unwrap();
    assert!(text.len() <= farm_core::docs::MAX_TEXT_BYTES + 100 && text.contains("cut"));
}

#[test]
fn extension_check_and_cache_cleanup() {
    for n in ["a.PDF", "b.docx", "c.Xlsx", "d.odp"] {
        assert!(is_document(Path::new(n)), "{n}");
    }
    for n in ["a.txt", "b", "c.doc", "d.pdf.txt"] {
        assert!(!is_document(Path::new(n)), "{n}");
    }
    let cache = DocCache::new();
    let clone = cache.clone();
    let p = cache.store(Path::new("/x/My Doc (1).pdf"), "text").unwrap();
    let q = clone
        .store(Path::new("/x/My Doc (1).pdf"), "text2")
        .unwrap();
    assert_ne!(p, q);
    assert!(
        p.file_name()
            .unwrap()
            .to_string_lossy()
            .ends_with("My_Doc__1_.pdf.txt")
    );
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "text");
    drop(cache);
    assert!(p.exists(), "alive while a clone remains");
    drop(clone);
    assert!(!p.exists(), "removed with the last clone");
}

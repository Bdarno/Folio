use flate2::{Compression, write::ZlibEncoder};
use hayro_syntax::object::ObjectIdentifier;
use std::fs;
use std::io::Write;

use super::content::{Line, PageContent};
use super::*;
use crate::book::{BookFormat, ImageSource, TextBlock, detect_format, extract_book_meta};

// Build real xrefs, indirect page contents and Info entries without external tools.
fn document(objects: &[Vec<u8>]) -> Vec<u8> {
    let mut bytes = b"%PDF-1.4\n".to_vec();
    let mut xref = Vec::new();
    for (i, obj) in objects.iter().enumerate() {
        xref.push(bytes.len());
        writeln!(bytes, "{} 0 obj", i + 1).unwrap();
        bytes.extend(obj);
        bytes.extend_from_slice(b"\nendobj\n");
    }
    let start = bytes.len();
    let count = objects.len() + 1;
    writeln!(bytes, "xref\n0 {count}\n0000000000 65535 f ").unwrap();
    for offset in xref {
        writeln!(bytes, "{offset:010} 00000 n ").unwrap();
    }
    writeln!(
        bytes,
        "trailer\n<< /Size {count} /Root 1 0 R /Info 2 0 R >>\nstartxref\n{start}\n%%EOF"
    )
    .unwrap();
    bytes
}

fn stream(properties: &str, data: &[u8]) -> Vec<u8> {
    let mut out = format!("<<{properties}/Length {}>>\nstream\n", data.len()).into_bytes();
    out.extend_from_slice(data);
    out.extend_from_slice(b"\nendstream");
    out
}

fn compressed(data: &[u8]) -> Vec<u8> {
    let mut z = ZlibEncoder::new(Vec::new(), Compression::fast());
    z.write_all(data).unwrap();
    stream("/Filter /FlateDecode", &z.finish().unwrap())
}

fn objects() -> Vec<Vec<u8>> {
    vec![
        b"<</Type/Catalog/Pages 3 0 R>>".to_vec(),
        br#"<</Title <FEFF96058BFB> /Author (Test \(A\))>>"#.to_vec(),
        b"<</Type/Pages/Count 1/Kids [4 0 R]/MediaBox[0 0 600 800]>>".to_vec(),
        b"<</Type/Page/Parent 3 0 R/Contents 5 0 R>>".to_vec(),
        stream("", b"BT (Sample) Tj ET"),
    ]
}

fn read(parts: &[Vec<u8>]) -> io::Result<Book> {
    parse(document(parts), Path::new("mock.pdf"), "fallback".into())
}

#[test]
fn shelf_detects_pdf_magic_and_decodes_metadata() {
    let bytes = document(&objects());
    assert_eq!(
        detect_format(&bytes, Some(Path::new("other.txt"))),
        BookFormat::Pdf
    );
    assert_eq!(
        detect_format(b"", Some(Path::new("book.PDF"))),
        BookFormat::Pdf
    );
    let dir = std::env::temp_dir().join(format!("folio-pdf-shelf-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("book.PDF");
    fs::write(&path, bytes).unwrap();
    assert_eq!(
        crate::storage::discover_local_books(&dir),
        std::slice::from_ref(&path)
    );
    let meta = extract_book_meta(&path);
    let book = Book::from_file(&path).unwrap();
    assert_eq!(meta.format, "PDF");
    assert_eq!(meta.title, "阅读");
    assert_eq!(meta.title, book.title);
    assert_eq!(meta.author.as_deref(), Some("Test (A)"));
    assert_eq!(meta.author, book.author);
    assert_eq!(book.chapters[0].title, "第 1 页");
    fs::remove_file(path).unwrap();
    fs::remove_dir(dir).unwrap();
}

#[test]
fn actual_text_replaces_glyph_runs_and_cmap_keeps_numbers_and_ligatures() {
    let mut parts = objects();
    parts[3] =
        b"<</Type/Page/Parent 3 0 R/Contents 5 0 R/Resources<</Font<</F1 6 0 R>>>>>>".to_vec();
    parts[4] = compressed(
        br#"
        /Artifact BMC BT (header) Tj ET EMC
        BT /F1 12 Tf 1 0 0 1 5 70 Tm
        /Span << /ActualText <FEFF7B2C> >> BDC <0000> Tj /Span BMC <0000> Tj EMC EMC
        [<0011> <0001> <0002>] TJ
        0 -20 Td /Span << /ActualText <FEFF300030004E2D6587> >> BDC <0000> Tj EMC
        <002000210022> Tj ET"#,
    );
    parts.push(
        b"<</Type/Font/Subtype/Type0/BaseFont/SubsetBold/Encoding/Identity-H/ToUnicode 7 0 R>>"
            .to_vec(),
    );
    parts.push(compressed(
        br#"
        begincmap
        1 begincodespacerange <0000> <FFFF> endcodespacerange
        2 beginbfchar <0001> <7AE0> <0002> <0020> endbfchar
        2 beginbfrange
        <0010> <0019> <0030>
        <0020> <0022> [<00660069> <96EA> <D83DDE03>]
        endbfrange endcmap"#,
    ));
    let b = read(&parts).unwrap();
    let chapter = &b.chapters[0];
    assert_eq!(chapter.title, "第1章");
    assert_eq!(chapter.blocks.len(), 2);
    assert_eq!(chapter.blocks[1].plain_text().unwrap(), "中文fi雪😃");
    assert_eq!(b.search("中文fi", 1)[0].block_index, 1);
}

#[test]
fn handles_split_streams_forms_and_common_text_operators() {
    let mut parts = objects();
    parts[3] =
        b"<</Type/Page/Parent 3 0 R/Contents [5 0 R 6 0 R]/Resources<</XObject<</FormA 7 0 R>>>>>>"
            .to_vec();
    parts[4] = stream("", br#"BT [(One) -250 (two)] TJ T* (literal \(3\)) Tj"#);
    parts.push(compressed(br#"(four) ' 0 0 (five) " ET /FormA Do"#));
    parts.push(stream("/Subtype /Form", b"BT (six) Tj ET"));
    let b = read(&parts).unwrap();
    let lines: Vec<_> = b.chapters[0]
        .blocks
        .iter()
        .filter_map(TextBlock::plain_text)
        .collect();
    assert_eq!(lines, ["One two", "literal (3)", "four", "five", "six"]);
}

#[test]
fn reflows_cjk_across_pages_and_respects_indents_and_heading_punctuation() {
    let mut parts = objects();
    parts[2] = b"<</Type/Pages/Count 2/Kids [4 0 R 6 0 R]/MediaBox[0 0 600 800]>>".to_vec();
    parts[4] = stream(
        "",
        b"BT <FEFF7B2C00317AE0FF087532FF0C4E59FF09> Tj T* <FEFF300030004E00> Tj ET",
    );
    parts.push(b"<</Type/Page/Parent 3 0 R/Contents 7 0 R>>".to_vec());
    parts.push(stream(
        "",
        b"BT <FEFF4E8C> Tj T* <FEFF4E8C> Tj T* <FEFF300030004E09> Tj ET",
    ));
    let b = read(&parts).unwrap();
    assert_eq!(b.chapters.len(), 1);
    assert_eq!(b.chapters[0].title, "第1章（甲，乙）");
    let blocks = &b.chapters[0].blocks;
    assert_eq!(blocks[1].plain_text().unwrap(), "一二二");
    assert_eq!(blocks[2].plain_text().unwrap(), "三");
}

#[test]
fn gap_recovery_requires_independent_consistent_chapters_and_matching_font() {
    let font = ObjectIdentifier::new(8, 0);
    let check = |contents: &str| {
        let mut lines = vec![Line {
            text: contents.into(),
            ..Line::default()
        }];
        for n in 1..=4 {
            let prefix = format!("第{n}章 ");
            lines.push(Line {
                text: format!("{prefix}�雨"),
                gaps: vec![(prefix.len(), font)],
                bold: true,
                ..Line::default()
            });
        }
        lines.push(Line {
            text: "�天�".into(),
            gaps: vec![(0, font), (6, ObjectIdentifier::new(9, 0))],
            ..Line::default()
        });
        let mut pages = [PageContent { lines, image: None }];
        gaps::restore(&mut pages);
        pages[0].lines.last().unwrap().text.clone()
    };
    assert_eq!(check("第1章 春雨 第2章 春雨 第3章 春雨"), "春天�");
    assert_eq!(check("第1章 春雨 第2章 春雨"), "�天�");
    assert_eq!(check("第1章 春雨 第2章 春雨 第3章 春雨 第4章 秋雨"), "�天�");
}

#[test]
fn invalid_or_unreadable_pdfs_never_become_binary_text() {
    assert!(parse(b"not pdf".to_vec(), Path::new("a.pdf"), String::new()).is_err());
    assert!(
        parse(
            b"%PDF-1.4\ntruncated".to_vec(),
            Path::new("a.pdf"),
            String::new()
        )
        .is_err()
    );
    let mut parts = objects();
    parts[4] = stream("", b"1 2 3 4 re f");
    assert_eq!(read(&parts).unwrap_err().kind(), io::ErrorKind::Unsupported);
    parts[4] = compressed(&vec![b' '; MAX_STREAM + 1]);
    assert_eq!(read(&parts).unwrap_err().kind(), io::ErrorKind::Unsupported);
}

#[test]
fn scans_are_independent_pages_and_jpeg_bytes_are_loaded_on_demand() {
    // A single 8x8 gray block with zero DC difference and no AC coefficients.
    let mut jpeg = vec![0xff, 0xd8, 0xff, 0xdb, 0, 67, 0];
    jpeg.extend([1; 64]);
    jpeg.extend([0xff, 0xc0, 0, 11, 8, 0, 8, 0, 8, 1, 1, 0x11, 0]);
    for table in [0, 0x10] {
        jpeg.extend([0xff, 0xc4, 0, 20, table, 1]);
        jpeg.extend([0; 16]);
    }
    jpeg.extend([0xff, 0xda, 0, 8, 1, 1, 0, 0, 63, 0, 0x3f, 0xff, 0xd9]);
    let mut parts = objects();
    parts[2] = b"<</Type/Pages/Count 2/Kids [4 0 R 7 0 R]/MediaBox[0 0 600 800]>>".to_vec();
    parts[3] =
        b"<</Type/Page/Parent 3 0 R/Contents 5 0 R/Resources<</XObject<</Scan 6 0 R>>>>>>".to_vec();
    parts[4] = compressed(b"q 600 0 0 800 0 0 cm /Scan Do Q");
    parts.push(stream("/Type/XObject/Subtype/Image/Filter/DCTDecode/Width 8/Height 8/ColorSpace/DeviceGray/BitsPerComponent 8", &jpeg));
    parts.push(parts[3].clone());
    let path = std::env::temp_dir().join(format!("folio-pdf-scans-{}.pdf", std::process::id()));
    fs::write(&path, document(&parts)).unwrap();
    let book = Book::from_file(&path).unwrap();
    assert_eq!(book.chapters.len(), 2);
    assert_eq!(book.chapters[1].title, "第 2 页");
    let (source, true) = book.cover.unwrap() else {
        panic!("missing JPEG cover")
    };
    assert!(matches!(source, ImageSource::PdfPage { .. }));
    assert_eq!(source.load_bytes().unwrap(), jpeg);
    let (w, h, _) = crate::canvas::decode_image_to_gray(&jpeg, true).unwrap();
    assert_eq!((w, h), (8, 8));
    fs::remove_file(path).unwrap();
    assert!(source.load_bytes().is_err());
}

#[test]
#[ignore = "requires local test/ EPUB and PDF editions of the same book"]
fn local_pdf_matches_epub_chapters_and_paragraphs() {
    fn load(ext: &str) -> Book {
        let path = fs::read_dir("test")
            .unwrap()
            .flatten()
            .map(|p| p.path())
            .find(|p| p.extension().is_some_and(|s| s == ext))
            .unwrap();
        Book::from_file(&path).unwrap()
    }
    let pdf = load("pdf");
    let epub = load("epub");
    assert_eq!(pdf.title, epub.title);
    assert_eq!(pdf.author, epub.author);
    assert!(pdf.cover.is_some());
    assert_eq!(pdf.chapters.len(), epub.chapters.len());
    let mut chars = 0;
    let mut blocks = 0;
    for (p, e) in pdf.chapters.iter().zip(&epub.chapters) {
        assert_eq!(p.title, e.title);
        assert_eq!(p.toc_level, e.toc_level);
        let texts = |ch: &crate::book::Chapter| {
            ch.blocks
                .iter()
                .filter_map(TextBlock::plain_text)
                .map(|s| s.split_whitespace().collect::<String>())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
        };
        let actual = texts(p);
        let expected = texts(e);
        assert_eq!(actual.len(), expected.len(), "{}", p.title);
        for (a, b) in actual.iter().zip(expected) {
            assert_eq!(a, b.as_str(), "{}", p.title);
            chars += a.chars().count();
            blocks += 1;
        }
    }
    println!(
        "matched {} titles, {blocks} text blocks, {chars} non-whitespace characters",
        pdf.chapters.len()
    );
}

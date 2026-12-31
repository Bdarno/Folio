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
        let mut pages = [PageContent {
            lines,
            ..PageContent::default()
        }];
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

#[test]
fn academic_two_column_paper_deinterleaves_strips_margins_and_styles_abstract() {
    let mk_line = |text: &str, x: f32, y: f32, font_size: f32, bold: bool| Line {
        text: text.to_string(),
        gaps: Vec::new(),
        bold,
        x,
        y,
        font_size,
    };
    let mk_page = |pnum: usize, mut extra: Vec<Line>| {
        let mut lines = vec![
            mk_line("IEEE TRANSACTIONS ON E-INK", 50.0, 760.0, 8.0, false),
            mk_line(&format!("{pnum}"), 300.0, 28.0, 9.0, false),
        ];
        lines.append(&mut extra);
        PageContent {
            lines,
            page_width: 612.0,
            page_height: 792.0,
            ..PageContent::default()
        }
    };

    // Page 1 has interleaved left/right column lines plus spanning title & abstract.
    let p1 = mk_page(
        1,
        vec![
            mk_line(
                "Efficient Reflow for Handheld E-Ink Readers",
                80.0,
                710.0,
                18.0,
                true,
            ),
            mk_line("Abstract", 50.0, 650.0, 10.0, true),
            mk_line(
                "This paper presents a lightweight reflow engine.",
                50.0,
                630.0,
                10.0,
                false,
            ),
            mk_line("1 Introduction", 50.0, 600.0, 11.0, true),
            mk_line("2.1 Methods", 320.0, 600.0, 10.0, true),
            mk_line(
                "LEFT_FIRST line in column one is wide enough.",
                50.0,
                580.0,
                10.0,
                false,
            ),
            mk_line(
                "RIGHT_FIRST line in column two is wide enough.",
                320.0,
                580.0,
                10.0,
                false,
            ),
            mk_line(
                "LEFT_SECOND line continues column one text.",
                50.0,
                560.0,
                10.0,
                false,
            ),
            mk_line(
                "RIGHT_SECOND line continues column two text.",
                320.0,
                560.0,
                10.0,
                false,
            ),
            mk_line(
                "LEFT_THIRD line stays inside column one.",
                50.0,
                540.0,
                10.0,
                false,
            ),
            mk_line(
                "RIGHT_THIRD line stays inside column two.",
                320.0,
                540.0,
                10.0,
                false,
            ),
            mk_line(
                "LEFT_FOURTH concludes column one cleanly.",
                50.0,
                520.0,
                10.0,
                false,
            ),
            mk_line(
                "[1] Alice Smith. E-Ink Rendering. 2024.",
                320.0,
                520.0,
                10.0,
                false,
            ),
            mk_line(
                "[2] Bob Jones. Reading Comfort. 2025.",
                320.0,
                500.0,
                10.0,
                false,
            ),
        ],
    );
    let pages = vec![
        p1,
        mk_page(
            2,
            vec![mk_line(
                "Body text on page two continues.",
                50.0,
                500.0,
                10.0,
                false,
            )],
        ),
        mk_page(
            3,
            vec![mk_line(
                "Body text on page three continues.",
                50.0,
                500.0,
                10.0,
                false,
            )],
        ),
        mk_page(
            4,
            vec![mk_line(
                "Body text on page four continues.",
                50.0,
                500.0,
                10.0,
                false,
            )],
        ),
    ];
    let (chapters, _) = super::reflow::build_document(pages, &[]);
    let all_text: String = chapters
        .iter()
        .flat_map(|c| &c.blocks)
        .filter_map(TextBlock::plain_text)
        .collect::<Vec<_>>()
        .join("\n");

    assert!(
        !all_text.contains("IEEE TRANSACTIONS"),
        "running header should be stripped: {all_text}"
    );
    let l1 = all_text.find("LEFT_FIRST").unwrap();
    let l4 = all_text.find("LEFT_FOURTH").unwrap();
    let r1 = all_text.find("RIGHT_FIRST").unwrap();
    let r3 = all_text.find("RIGHT_THIRD").unwrap();
    assert!(
        l1 < l4 && l4 < r1 && r1 < r3,
        "column order wrong: {all_text}"
    );
    assert!(
        chapters
            .iter()
            .flat_map(|c| &c.blocks)
            .any(|b| matches!(b, TextBlock::BlockQuote(_))),
        "Abstract body should render as BlockQuote"
    );
    let ref1 = chapters
        .iter()
        .flat_map(|c| &c.blocks)
        .filter_map(TextBlock::plain_text)
        .find(|t| t.starts_with("[1]"));
    let ref2 = chapters
        .iter()
        .flat_map(|c| &c.blocks)
        .filter_map(TextBlock::plain_text)
        .find(|t| t.starts_with("[2]"));
    assert!(
        ref1.is_some() && ref2.is_some(),
        "bibliography entries should split cleanly"
    );
}

#[test]
fn pdf_embedded_outlines_build_chapter_hierarchy() {
    let p1 = stream("", b"BT /F1 12 Tf 72 700 Td (Opening page text.) Tj ET");
    let p2 = stream("", b"BT /F1 12 Tf 72 700 Td (Chapter two text.) Tj ET");
    let p3 = stream("", b"BT /F1 12 Tf 72 700 Td (Chapter three text.) Tj ET");
    // 1: Catalog, 2: Info, 3: Pages, 4/5/6: Page objs, 7/8/9: Contents, 10: Font, 11: Outlines, 12/13/14: Items
    let data = document(&[
        b"<< /Type /Catalog /Pages 3 0 R /Outlines 11 0 R >>".to_vec(),
        b"<< /Title (Outline Paper) >>".to_vec(),
        b"<< /Type /Pages /Kids [4 0 R 5 0 R 6 0 R] /Count 3 >>".to_vec(),
        b"<< /Type /Page /Parent 3 0 R /MediaBox [0 0 612 792] /Contents 7 0 R /Resources << /Font << /F1 10 0 R >> >> >>".to_vec(),
        b"<< /Type /Page /Parent 3 0 R /MediaBox [0 0 612 792] /Contents 8 0 R /Resources << /Font << /F1 10 0 R >> >> >>".to_vec(),
        b"<< /Type /Page /Parent 3 0 R /MediaBox [0 0 612 792] /Contents 9 0 R /Resources << /Font << /F1 10 0 R >> >> >>".to_vec(),
        p1,
        p2,
        p3,
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        b"<< /Type /Outlines /First 12 0 R /Last 13 0 R >>".to_vec(),
        b"<< /Title (Part One) /Parent 11 0 R /Next 13 0 R /First 14 0 R /Dest [4 0 R /Fit] >>".to_vec(),
        b"<< /Title (Part Two) /Parent 11 0 R /Prev 12 0 R /Dest [6 0 R /Fit] >>".to_vec(),
        b"<< /Title (Section 1.1) /Parent 12 0 R /Dest [5 0 R /Fit] >>".to_vec(),
    ]);
    let book = super::parse(data, Path::new("paper.pdf"), "paper".into()).expect("pdf parses");
    let summary: Vec<(&str, u8)> = book
        .chapters
        .iter()
        .map(|c| (c.title.as_str(), c.toc_level))
        .collect();
    assert_eq!(
        summary,
        vec![("Part One", 0), ("Section 1.1", 1), ("Part Two", 0)]
    );
}

#[test]
fn pdf_flate_decode_rgb_figure_with_png_predictor_extracts_as_inline_image() {
    // Build an 80x80 RGB image encoded with FlateDecode + PNG Sub predictor (filter byte 1).
    let (w, h, ch) = (80usize, 80usize, 3usize);
    let row_bytes = w * ch;
    let mut filtered = Vec::with_capacity((row_bytes + 1) * h);
    for _y in 0..h {
        filtered.push(1); // Sub filter
        // First pixel (100, 150, 200), remaining pixels identical (delta = 0).
        filtered.extend_from_slice(&[100, 150, 200]);
        filtered.resize(filtered.len() + row_bytes - ch, 0);
    }
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::fast());
    enc.write_all(&filtered).unwrap();
    let img_bytes = enc.finish().unwrap();
    let img_stream = stream(
        " /Type /XObject /Subtype /Image /Width 80 /Height 80 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode /DecodeParms << /Predictor 12 /Colors 3 /Columns 80 >> ",
        &img_bytes,
    );
    let p_stream = stream(
        "",
        b"BT /F1 10 Tf 50 700 Td (Fig. 1 Architecture overview.) Tj ET q 200 0 0 200 50 400 cm /Im1 Do Q",
    );
    let data = document(&[
        b"<< /Type /Catalog /Pages 3 0 R >>".to_vec(),
        b"<< /Title (Flate Paper) >>".to_vec(),
        b"<< /Type /Pages /Kids [4 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 3 0 R /MediaBox [0 0 612 792] /Contents 5 0 R /Resources << /Font << /F1 6 0 R >> /XObject << /Im1 7 0 R >> >> >>".to_vec(),
        p_stream,
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        img_stream,
    ]);
    let book =
        super::parse(data, Path::new("flate.pdf"), "flate".into()).expect("flate pdf parses");
    let img = book.chapters[0].blocks.iter().find_map(|b| match b {
        TextBlock::Image {
            caption,
            source,
            is_jpeg,
            ..
        } => Some((caption.clone(), source.clone(), *is_jpeg)),
        _ => None,
    });
    let (caption, source, is_jpeg) = img.expect("inline FlateDecode figure extracted");
    assert!(!is_jpeg, "flate figure should be encoded as PNG");
    assert_eq!(caption.as_deref(), Some("Fig. 1 Architecture overview."));
    let png_bytes = source.load_bytes().expect("embedded png readable");
    assert!(png_bytes.starts_with(b"\x89PNG"));
}

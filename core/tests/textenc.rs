//! Encodings in the editor buffer: detection, lossless round trips,
//! forced reinterpretation, and the tab/whitespace helpers.

use farm_core::textedit::{Encoding, TextBuffer};
use farm_core::textenc::{decode, encode};

const SAMPLES: [(Encoding, &str); 10] = [
    (Encoding::Utf8, "héllo ж日😀\nline2\n"),
    (Encoding::Utf16Le, "héllo ж日😀\r\nline2\r\n"),
    (Encoding::Utf16Be, "héllo ж日😀\nline2"),
    (Encoding::Windows1250, "zażółć gęślą jaźń\n"),
    (Encoding::Windows1251, "Привет, мир\n"),
    (Encoding::Windows1252, "café – “quoted” €\n"),
    (Encoding::Koi8R, "Привет, мир\n"),
    (Encoding::ShiftJis, "こんにちは世界\n"),
    (Encoding::Gbk, "你好，世界\n"),
    (Encoding::EucKr, "안녕하세요\n"),
];

#[test]
fn every_encoding_round_trips_forced_and_with_or_without_bom() {
    for (enc, text) in SAMPLES {
        for bom in [false, true] {
            if bom && !matches!(enc, Encoding::Utf8 | Encoding::Utf16Le | Encoding::Utf16Be) {
                continue;
            }
            let bytes = encode(text, enc, bom).unwrap();
            let d = decode(&bytes, Some(enc)).unwrap();
            assert_eq!(
                (d.text.as_str(), d.encoding, d.bom),
                (text, enc, bom),
                "{enc:?} bom={bom}"
            );
        }
    }
    let latin = "café ÿ\n";
    let bytes = encode(latin, Encoding::Latin1, false).unwrap();
    assert_eq!(decode(&bytes, Some(Encoding::Latin1)).unwrap().text, latin);
}

#[test]
fn detection_picks_bom_utf16_utf8_and_falls_back_to_latin1() {
    let utf16 = encode("hello\nworld", Encoding::Utf16Le, true).unwrap();
    assert_eq!(decode(&utf16, None).unwrap().encoding, Encoding::Utf16Le);
    let be = encode("hello\nworld", Encoding::Utf16Be, true).unwrap();
    assert_eq!(decode(&be, None).unwrap().encoding, Encoding::Utf16Be);
    let no_bom = encode("hello\nworld, plain ascii", Encoding::Utf16Le, false).unwrap();
    let d = decode(&no_bom, None).unwrap();
    assert_eq!(
        (d.encoding, d.bom, d.text.as_str()),
        (Encoding::Utf16Le, false, "hello\nworld, plain ascii")
    );
    let no_bom_be = encode("hello world!", Encoding::Utf16Be, false).unwrap();
    assert_eq!(
        decode(&no_bom_be, None).unwrap().encoding,
        Encoding::Utf16Be
    );

    assert_eq!(
        decode("ж".as_bytes(), None).unwrap().encoding,
        Encoding::Utf8
    );
    assert_eq!(decode(b"\xEF\xBB\xBFhi", None).unwrap().bom, true);
    for junk in [
        &b"a\0b\xff"[..],
        &[0xe9, b'x'][..],
        &[0xff, 0xfe, 0x00][..],
        b"\0\0\0\0\0\0",
    ] {
        assert_eq!(
            decode(junk, None).unwrap().encoding,
            Encoding::Latin1,
            "{junk:?}"
        );
    }
}

#[test]
fn forced_decoding_refuses_what_it_cannot_represent() {
    assert!(decode(&[0xff, 0xfe, 0xfd], Some(Encoding::Utf8)).is_err());
    assert!(
        decode(&[0x41], Some(Encoding::Utf16Le)).is_err(),
        "odd length"
    );
    assert!(
        decode(&[0x00, 0xd8, 0x41, 0x00], Some(Encoding::Utf16Le)).is_err(),
        "lone surrogate"
    );
    assert!(
        decode(&[0x81], Some(Encoding::ShiftJis)).is_err(),
        "truncated lead byte"
    );
    assert!(encode("日", Encoding::Windows1251, false).is_err());
    assert!(encode("日", Encoding::Latin1, false).is_err());
}

#[test]
fn files_reload_as_another_encoding_and_save_in_it() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("f.txt");
    std::fs::write(&p, encode("Привет", Encoding::Windows1251, false).unwrap()).unwrap();
    let b = TextBuffer::open(&p).unwrap();
    assert_eq!(
        b.encoding(),
        Encoding::Latin1,
        "not detectable: lossless fallback"
    );
    let mut b = TextBuffer::open_as(&p, Encoding::Windows1251).unwrap();
    assert_eq!(b.to_text(), "Привет");
    b.bottom();
    b.insert_char('!');
    b.save(&p).unwrap();
    assert_eq!(
        std::fs::read(&p).unwrap(),
        encode("Привет!", Encoding::Windows1251, false).unwrap()
    );
}

#[test]
fn encoding_cycle_visits_all_and_returns() {
    let mut e = Encoding::Utf8;
    let mut seen = vec![e];
    for _ in 1..Encoding::ALL.len() {
        e = e.cycle(false);
        seen.push(e);
    }
    assert_eq!(seen.len(), Encoding::ALL.len());
    assert_eq!(e.cycle(false), Encoding::Utf8);
    assert_eq!(Encoding::Utf8.cycle(true), *Encoding::ALL.last().unwrap());
}

#[test]
fn tab_style_is_detected_and_trailing_whitespace_trims_in_one_step() {
    assert!(TextBuffer::from_text("a:\n\tb\n\tc\n  d\n").uses_tabs());
    assert!(!TextBuffer::from_text("a:\n    b\n    c\n\td\n").uses_tabs());
    assert!(!TextBuffer::from_text("no indent\n").uses_tabs());

    let mut b = TextBuffer::from_text("a  \n b\t \nc\n");
    b.move_rows(1);
    b.end();
    assert_eq!(b.trim_trailing_whitespace(), 2);
    assert_eq!(b.to_text(), "a\n b\nc\n");
    assert_eq!(b.cursor(), (1, 2), "cursor clamped into the shorter line");
    assert_eq!(b.trim_trailing_whitespace(), 0);
    assert!(b.undo());
    assert_eq!(b.to_text(), "a  \n b\t \nc\n");
}

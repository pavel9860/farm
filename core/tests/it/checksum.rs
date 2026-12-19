//! Checksums: known vectors, the sha256sum file format, verification.

use farm_core::checksum::{
    Algorithm, ChecksumLine, VerifyStatus, format_line, hash_file, hash_reader,
    parse_checksum_file, verify,
};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::sync::atomic::AtomicBool;
use tempfile::TempDir;

fn digest(data: &[u8], algorithm: Algorithm) -> String {
    let cancel = AtomicBool::new(false);
    hash_reader(data, algorithm, &cancel, &mut |_| {}).unwrap()
}

#[test]
fn known_vectors() {
    let cases = [
        (
            Algorithm::Sha256,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        ),
        (
            Algorithm::Sha1,
            "da39a3ee5e6b4b0d3255bfef95601890afd80709",
            "a9993e364706816aba3e25717850c26c9cd0d89d",
        ),
        (
            Algorithm::Md5,
            "d41d8cd98f00b204e9800998ecf8427e",
            "900150983cd24fb0d6963f7d28e17f72",
        ),
        (
            Algorithm::Blake3,
            "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262",
            "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85",
        ),
    ];
    for (algorithm, empty, abc) in cases {
        assert_eq!(digest(b"", algorithm), empty, "{}", algorithm.name());
        assert_eq!(digest(b"abc", algorithm), abc, "{}", algorithm.name());
        assert_eq!(empty.len(), algorithm.hex_len());
    }
}

#[test]
fn streams_in_chunks_with_progress_and_cancel() {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("big");
    let data = vec![b'x'; (1 << 20) * 2 + 17];
    fs::write(&path, &data).unwrap();
    let cancel = AtomicBool::new(false);
    let mut chunks = Vec::new();
    let hex = hash_file(&path, Algorithm::Sha256, &cancel, &mut |n| chunks.push(n)).unwrap();
    assert_eq!(hex, digest(&data, Algorithm::Sha256));
    assert_eq!(chunks.iter().sum::<u64>(), data.len() as u64);
    assert!(chunks.len() >= 3 && chunks.iter().all(|&n| n <= 1 << 20));
    let cancel = AtomicBool::new(true);
    let err = hash_file(&path, Algorithm::Sha256, &cancel, &mut |_| {}).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::Interrupted);
}

#[test]
fn algorithm_from_checksum_file_name() {
    let of = |n: &str| Algorithm::of_checksum_file(OsStr::new(n));
    assert_eq!(of("SUMS.sha256"), Some(Algorithm::Sha256));
    assert_eq!(of("x.SHA1"), Some(Algorithm::Sha1));
    assert_eq!(of("x.md5"), Some(Algorithm::Md5));
    assert_eq!(of("x.b3"), Some(Algorithm::Blake3));
    assert_eq!(of("x.txt"), None);
    assert_eq!(of("sha256"), None);
}

#[test]
fn sha256sum_format_round_trip() {
    let hex = digest(b"abc", Algorithm::Sha256);
    let line = format_line(&hex, OsStr::new("my file.txt"));
    assert_eq!(line, format!("{hex}  my file.txt\n").into_bytes());
    let odd = OsString::from("back\\slash\nnew");
    let escaped = format_line(&hex, &odd);
    assert_eq!(
        escaped,
        format!("\\{hex}  back\\\\slash\\nnew\n").into_bytes()
    );
    let mut text = b"# comment\n\n".to_vec();
    text.extend_from_slice(&line);
    text.extend_from_slice(&escaped);
    text.extend_from_slice(format!("{} *bin.dat\r\n", hex.to_uppercase()).as_bytes());
    text.extend_from_slice(b"not a checksum line\nabc  \n");
    let (lines, malformed) = parse_checksum_file(&text);
    assert_eq!(malformed, 2);
    assert_eq!(
        lines,
        [
            ChecksumLine {
                hex: hex.clone(),
                name: "my file.txt".into()
            },
            ChecksumLine {
                hex: hex.clone(),
                name: odd
            },
            ChecksumLine {
                hex: hex.clone(),
                name: "bin.dat".into()
            },
        ]
    );
}

#[test]
fn verify_reports_ok_failed_and_missing() {
    let tmp = TempDir::new().unwrap();
    let d = tmp.path();
    fs::create_dir(d.join("sub")).unwrap();
    fs::write(d.join("good"), b"good data").unwrap();
    fs::write(d.join("sub/bad"), b"original").unwrap();
    let cancel = AtomicBool::new(false);
    let mut sums = Vec::new();
    for name in ["good", "sub/bad"] {
        let hex = hash_file(&d.join(name), Algorithm::Md5, &cancel, &mut |_| {}).unwrap();
        sums.extend(format_line(&hex, OsStr::new(name)));
    }
    sums.extend(format_line(
        &digest(b"", Algorithm::Md5),
        OsStr::new("gone"),
    ));
    fs::write(d.join("SUMS.md5"), &sums).unwrap();
    fs::write(d.join("sub/bad"), b"corrupt!").unwrap();
    let (lines, malformed) = parse_checksum_file(&fs::read(d.join("SUMS.md5")).unwrap());
    assert_eq!(malformed, 0);
    let status = verify(d, &lines, Algorithm::Md5, &cancel, &mut |_| {}).unwrap();
    assert_eq!(
        status,
        [
            VerifyStatus::Ok,
            VerifyStatus::Failed,
            VerifyStatus::Missing
        ]
    );
}

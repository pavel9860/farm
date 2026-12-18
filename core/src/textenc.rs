//! Text encodings for the editor: detection, decoding and lossless
//! encoding back. Anything that cannot be decoded cleanly stays
//! recoverable as Latin-1 (one byte, one character).

use encoding_rs as rs;
use std::io;

/// How a file's bytes map to characters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    /// UTF-8 (optionally with a byte-order mark).
    Utf8,
    /// UTF-16, little endian.
    Utf16Le,
    /// UTF-16, big endian.
    Utf16Be,
    /// ISO-8859-1: every byte is a character, so any file round-trips.
    Latin1,
    /// Windows-1250 (Central European).
    Windows1250,
    /// Windows-1251 (Cyrillic).
    Windows1251,
    /// Windows-1252 (Western European).
    Windows1252,
    /// KOI8-R (Russian).
    Koi8R,
    /// Shift_JIS (Japanese).
    ShiftJis,
    /// GBK (Simplified Chinese).
    Gbk,
    /// EUC-KR (Korean).
    EucKr,
}

impl Encoding {
    /// Every encoding, in the order F8 cycles through them.
    pub const ALL: [Encoding; 11] = [
        Encoding::Utf8,
        Encoding::Utf16Le,
        Encoding::Utf16Be,
        Encoding::Latin1,
        Encoding::Windows1250,
        Encoding::Windows1251,
        Encoding::Windows1252,
        Encoding::Koi8R,
        Encoding::ShiftJis,
        Encoding::Gbk,
        Encoding::EucKr,
    ];

    /// The name shown to the user.
    pub fn label(self) -> &'static str {
        match self {
            Encoding::Utf8 => "UTF-8",
            Encoding::Utf16Le => "UTF-16 LE",
            Encoding::Utf16Be => "UTF-16 BE",
            Encoding::Latin1 => "Latin-1",
            Encoding::Windows1250 => "Windows-1250",
            Encoding::Windows1251 => "Windows-1251",
            Encoding::Windows1252 => "Windows-1252",
            Encoding::Koi8R => "KOI8-R",
            Encoding::ShiftJis => "Shift_JIS",
            Encoding::Gbk => "GBK",
            Encoding::EucKr => "EUC-KR",
        }
    }

    /// The next encoding in [`Encoding::ALL`] (`back`: the previous).
    pub fn cycle(self, back: bool) -> Encoding {
        let n = Encoding::ALL.len();
        let i = Encoding::ALL.iter().position(|e| *e == self).unwrap_or(0);
        Encoding::ALL[if back { (i + n - 1) % n } else { (i + 1) % n }]
    }

    fn legacy(self) -> Option<&'static rs::Encoding> {
        Some(match self {
            Encoding::Windows1250 => rs::WINDOWS_1250,
            Encoding::Windows1251 => rs::WINDOWS_1251,
            Encoding::Windows1252 => rs::WINDOWS_1252,
            Encoding::Koi8R => rs::KOI8_R,
            Encoding::ShiftJis => rs::SHIFT_JIS,
            Encoding::Gbk => rs::GBK,
            Encoding::EucKr => rs::EUC_KR,
            _ => return None,
        })
    }
}

/// Decoded text with what is needed to write it back the same way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decoded {
    /// The text.
    pub text: String,
    /// The encoding used.
    pub encoding: Encoding,
    /// Whether a byte-order mark started the file.
    pub bom: bool,
}

fn utf16(body: &[u8], big: bool) -> Option<String> {
    if !body.len().is_multiple_of(2) {
        return None;
    }
    let units = body.chunks(2).map(|p| {
        if big {
            u16::from_be_bytes([p[0], p[1]])
        } else {
            u16::from_le_bytes([p[0], p[1]])
        }
    });
    char::decode_utf16(units)
        .collect::<Result<String, _>>()
        .ok()
}

/// Whether `body` looks like BOM-less UTF-16: many zero bytes, nearly all
/// of them in the odd (LE) or even (BE) positions of ASCII-range text.
fn guess_utf16(body: &[u8]) -> Option<bool> {
    if body.len() < 4 || !body.len().is_multiple_of(2) {
        return None;
    }
    let pairs = body.len() / 2;
    let zero_hi = body.chunks(2).filter(|p| p[1] == 0 && p[0] != 0).count();
    let zero_lo = body.chunks(2).filter(|p| p[0] == 0 && p[1] != 0).count();
    let both = body.chunks(2).filter(|p| p[0] == 0 && p[1] == 0).count();
    if both == 0 && zero_hi * 10 >= pairs * 6 && zero_lo == 0 {
        Some(false)
    } else if both == 0 && zero_lo * 10 >= pairs * 6 && zero_hi == 0 {
        Some(true)
    } else {
        None
    }
}

/// Decodes `bytes`. With `forced`, that encoding is used (bytes it cannot
/// represent fail with `InvalidData`); without, the encoding is detected:
/// a byte-order mark, then BOM-less UTF-16, then UTF-8, and anything else
/// as Latin-1.
pub fn decode(bytes: &[u8], forced: Option<Encoding>) -> io::Result<Decoded> {
    let bad = |what: &str| io::Error::new(io::ErrorKind::InvalidData, format!("not valid {what}"));
    let (bom_enc, body) = if let Some(rest) = bytes.strip_prefix(b"\xEF\xBB\xBF") {
        (Some(Encoding::Utf8), rest)
    } else if let Some(rest) = bytes.strip_prefix(b"\xFF\xFE") {
        (Some(Encoding::Utf16Le), rest)
    } else if let Some(rest) = bytes.strip_prefix(b"\xFE\xFF") {
        (Some(Encoding::Utf16Be), rest)
    } else {
        (None, bytes)
    };
    let latin1 = |b: &[u8]| Decoded {
        text: b.iter().map(|&c| char::from(c)).collect(),
        encoding: Encoding::Latin1,
        bom: false,
    };
    let make = |text: String, encoding, bom| Decoded {
        text,
        encoding,
        bom,
    };
    match forced {
        Some(Encoding::Latin1) => Ok(latin1(bytes)),
        Some(Encoding::Utf8) => {
            let body = bytes.strip_prefix(b"\xEF\xBB\xBF");
            let text = std::str::from_utf8(body.unwrap_or(bytes)).map_err(|_| bad("UTF-8"))?;
            Ok(make(text.to_owned(), Encoding::Utf8, body.is_some()))
        }
        Some(e @ (Encoding::Utf16Le | Encoding::Utf16Be)) => {
            let big = e == Encoding::Utf16Be;
            let skip = match (big, bom_enc) {
                (false, Some(Encoding::Utf16Le)) | (true, Some(Encoding::Utf16Be)) => 2,
                _ => 0,
            };
            let text = utf16(&bytes[skip..], big).ok_or_else(|| bad("UTF-16"))?;
            Ok(make(text, e, skip > 0))
        }
        Some(e) => {
            let enc = e.legacy().unwrap_or(rs::WINDOWS_1252);
            let (text, _) = enc
                .decode_without_bom_handling_and_without_replacement(bytes)
                .map(|t| (t.into_owned(), ()))
                .ok_or_else(|| bad(e.label()))?;
            Ok(make(text, e, false))
        }
        None => {
            match bom_enc {
                Some(Encoding::Utf16Le | Encoding::Utf16Be) => {
                    let big = bom_enc == Some(Encoding::Utf16Be);
                    if let Some(text) = utf16(body, big) {
                        return Ok(make(text, bom_enc.unwrap_or(Encoding::Utf16Le), true));
                    }
                }
                _ => {
                    if let Some(big) = guess_utf16(body)
                        && let Some(text) = utf16(body, big)
                    {
                        let e = if big {
                            Encoding::Utf16Be
                        } else {
                            Encoding::Utf16Le
                        };
                        return Ok(make(text, e, false));
                    }
                    if !body.contains(&0)
                        && let Ok(text) = std::str::from_utf8(body)
                    {
                        return Ok(make(text.to_owned(), Encoding::Utf8, bom_enc.is_some()));
                    }
                }
            }
            Ok(latin1(bytes))
        }
    }
}

/// Encodes `text`. Fails with `InvalidData` naming a character the
/// encoding cannot hold.
pub fn encode(text: &str, encoding: Encoding, bom: bool) -> io::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() + 3);
    match encoding {
        Encoding::Utf8 => {
            if bom {
                out.extend_from_slice(b"\xEF\xBB\xBF");
            }
            out.extend_from_slice(text.as_bytes());
        }
        Encoding::Utf16Le | Encoding::Utf16Be => {
            let big = encoding == Encoding::Utf16Be;
            if bom {
                out.extend_from_slice(if big { b"\xFE\xFF" } else { b"\xFF\xFE" });
            }
            for unit in text.encode_utf16() {
                out.extend_from_slice(&if big {
                    unit.to_be_bytes()
                } else {
                    unit.to_le_bytes()
                });
            }
        }
        Encoding::Latin1 => {
            for c in text.chars() {
                out.push(u8::try_from(u32::from(c)).map_err(|_| unmappable(c, encoding))?);
            }
        }
        e => {
            let enc = e.legacy().unwrap_or(rs::WINDOWS_1252);
            for c in text.chars() {
                let mut buf = [0; 4];
                let (bytes, _, bad) = enc.encode(c.encode_utf8(&mut buf));
                if bad {
                    return Err(unmappable(c, e));
                }
                out.extend_from_slice(&bytes);
            }
        }
    }
    Ok(out)
}

fn unmappable(c: char, e: Encoding) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("'{c}' cannot be saved as {}", e.label()),
    )
}

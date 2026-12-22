use chardetng::{EncodingDetector, Iso2022JpDetection, Utf8Detection};
use encoding_rs::Encoding;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LineEnding {
    Lf,
    Crlf,
    Cr,
}

impl LineEnding {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Lf => "LF",
            Self::Crlf => "CRLF",
            Self::Cr => "CR",
        }
    }

    pub fn long_name(self) -> &'static str {
        match self {
            Self::Lf => "Unix (LF)",
            Self::Crlf => "Windows (CRLF)",
            Self::Cr => "Classic Mac (CR)",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::Crlf => "\r\n",
            Self::Cr => "\r",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "lf" | "unix" | "\\n" => Some(Self::Lf),
            "crlf" | "windows" | "\\r\\n" => Some(Self::Crlf),
            "cr" | "mac" | "\\r" => Some(Self::Cr),
            _ => None,
        }
    }

    /// Detect dominant line ending and return normalized `\n` text.
    pub fn detect_and_normalize(raw: &str, default_eol: Self) -> (String, Self) {
        let mut crlf = 0usize;
        let mut lf = 0usize;
        let mut cr = 0usize;
        let bytes = raw.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'\r' {
                if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                    crlf += 1;
                    i += 2;
                    continue;
                } else {
                    cr += 1;
                }
            } else if bytes[i] == b'\n' {
                lf += 1;
            }
            i += 1;
        }

        let detected = if crlf == 0 && lf == 0 && cr == 0 {
            default_eol
        } else if crlf >= lf && crlf >= cr {
            Self::Crlf
        } else if lf >= cr {
            Self::Lf
        } else {
            Self::Cr
        };

        if crlf == 0 && cr == 0 {
            return (raw.to_string(), detected);
        }

        let mut out = String::with_capacity(raw.len());
        let mut chars = raw.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\r' {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push('\n');
            } else {
                out.push(c);
            }
        }
        (out, detected)
    }

    pub fn apply(normalized: &str, eol: Self) -> String {
        match eol {
            Self::Lf => normalized.to_string(),
            Self::Crlf => normalized.replace('\n', "\r\n"),
            Self::Cr => normalized.replace('\n', "\r"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EncodingId {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    Utf16LeBom,
    Utf16BeBom,
    Utf32Le,
    Utf32Be,
    // Western & European
    Windows1252,
    Windows1250,
    Windows1251,
    Windows1253,
    Windows1254,
    Windows1255,
    Windows1256,
    Windows1257,
    Windows1258,
    Iso8859_1,
    Iso8859_2,
    Iso8859_3,
    Iso8859_4,
    Iso8859_5,
    Iso8859_6,
    Iso8859_7,
    Iso8859_8,
    Iso8859_10,
    Iso8859_13,
    Iso8859_14,
    Iso8859_15,
    Iso8859_16,
    MacRoman,
    MacCyrillic,
    Koi8R,
    Koi8U,
    // CJK & Asian
    ShiftJis,
    EucJp,
    Iso2022Jp,
    Gbk,
    Gb18030,
    Big5,
    EucKr,
    Windows874,
}

impl EncodingId {
    pub const ALL: &'static [EncodingId] = &[
        Self::Utf8,
        Self::Utf8Bom,
        Self::Utf16Le,
        Self::Utf16LeBom,
        Self::Utf16Be,
        Self::Utf16BeBom,
        Self::Utf32Le,
        Self::Utf32Be,
        Self::Windows1252,
        Self::Windows1250,
        Self::Windows1251,
        Self::Windows1253,
        Self::Windows1254,
        Self::Windows1255,
        Self::Windows1256,
        Self::Windows1257,
        Self::Windows1258,
        Self::Iso8859_1,
        Self::Iso8859_2,
        Self::Iso8859_3,
        Self::Iso8859_4,
        Self::Iso8859_5,
        Self::Iso8859_6,
        Self::Iso8859_7,
        Self::Iso8859_8,
        Self::Iso8859_10,
        Self::Iso8859_13,
        Self::Iso8859_14,
        Self::Iso8859_15,
        Self::Iso8859_16,
        Self::MacRoman,
        Self::MacCyrillic,
        Self::Koi8R,
        Self::Koi8U,
        Self::ShiftJis,
        Self::EucJp,
        Self::Iso2022Jp,
        Self::Gbk,
        Self::Gb18030,
        Self::Big5,
        Self::EucKr,
        Self::Windows874,
    ];

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf8Bom => "UTF-8 with BOM",
            Self::Utf16Le => "UTF-16 LE",
            Self::Utf16Be => "UTF-16 BE",
            Self::Utf16LeBom => "UTF-16 LE with BOM",
            Self::Utf16BeBom => "UTF-16 BE with BOM",
            Self::Utf32Le => "UTF-32 LE",
            Self::Utf32Be => "UTF-32 BE",
            Self::Windows1252 => "Western (Windows-1252)",
            Self::Windows1250 => "Central European (Windows-1250)",
            Self::Windows1251 => "Cyrillic (Windows-1251)",
            Self::Windows1253 => "Greek (Windows-1253)",
            Self::Windows1254 => "Turkish (Windows-1254)",
            Self::Windows1255 => "Hebrew (Windows-1255)",
            Self::Windows1256 => "Arabic (Windows-1256)",
            Self::Windows1257 => "Baltic (Windows-1257)",
            Self::Windows1258 => "Vietnamese (Windows-1258)",
            Self::Iso8859_1 => "Western (ISO-8859-1)",
            Self::Iso8859_2 => "Central European (ISO-8859-2)",
            Self::Iso8859_3 => "South European (ISO-8859-3)",
            Self::Iso8859_4 => "North European (ISO-8859-4)",
            Self::Iso8859_5 => "Cyrillic (ISO-8859-5)",
            Self::Iso8859_6 => "Arabic (ISO-8859-6)",
            Self::Iso8859_7 => "Greek (ISO-8859-7)",
            Self::Iso8859_8 => "Hebrew (ISO-8859-8)",
            Self::Iso8859_10 => "Nordic (ISO-8859-10)",
            Self::Iso8859_13 => "Baltic (ISO-8859-13)",
            Self::Iso8859_14 => "Celtic (ISO-8859-14)",
            Self::Iso8859_15 => "Western (ISO-8859-15)",
            Self::Iso8859_16 => "Romanian (ISO-8859-16)",
            Self::MacRoman => "Western (Mac Roman)",
            Self::MacCyrillic => "Cyrillic (Mac Cyrillic)",
            Self::Koi8R => "Cyrillic (KOI8-R)",
            Self::Koi8U => "Cyrillic (KOI8-U)",
            Self::ShiftJis => "Japanese (Shift-JIS)",
            Self::EucJp => "Japanese (EUC-JP)",
            Self::Iso2022Jp => "Japanese (ISO-2022-JP)",
            Self::Gbk => "Chinese Simplified (GBK)",
            Self::Gb18030 => "Chinese Simplified (GB18030)",
            Self::Big5 => "Chinese Traditional (Big5)",
            Self::EucKr => "Korean (EUC-KR)",
            Self::Windows874 => "Thai (Windows-874)",
        }
    }

    pub fn short_name(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf8Bom => "UTF-8 BOM",
            Self::Utf16Le => "UTF-16 LE",
            Self::Utf16Be => "UTF-16 BE",
            Self::Utf16LeBom => "UTF-16 LE BOM",
            Self::Utf16BeBom => "UTF-16 BE BOM",
            Self::Utf32Le => "UTF-32 LE",
            Self::Utf32Be => "UTF-32 BE",
            Self::Windows1252 => "Windows-1252",
            Self::Windows1250 => "Windows-1250",
            Self::Windows1251 => "Windows-1251",
            Self::Windows1253 => "Windows-1253",
            Self::Windows1254 => "Windows-1254",
            Self::Windows1255 => "Windows-1255",
            Self::Windows1256 => "Windows-1256",
            Self::Windows1257 => "Windows-1257",
            Self::Windows1258 => "Windows-1258",
            Self::Iso8859_1 => "ISO-8859-1",
            Self::Iso8859_2 => "ISO-8859-2",
            Self::Iso8859_3 => "ISO-8859-3",
            Self::Iso8859_4 => "ISO-8859-4",
            Self::Iso8859_5 => "ISO-8859-5",
            Self::Iso8859_6 => "ISO-8859-6",
            Self::Iso8859_7 => "ISO-8859-7",
            Self::Iso8859_8 => "ISO-8859-8",
            Self::Iso8859_10 => "ISO-8859-10",
            Self::Iso8859_13 => "ISO-8859-13",
            Self::Iso8859_14 => "ISO-8859-14",
            Self::Iso8859_15 => "ISO-8859-15",
            Self::Iso8859_16 => "ISO-8859-16",
            Self::MacRoman => "Mac Roman",
            Self::MacCyrillic => "Mac Cyrillic",
            Self::Koi8R => "KOI8-R",
            Self::Koi8U => "KOI8-U",
            Self::ShiftJis => "Shift-JIS",
            Self::EucJp => "EUC-JP",
            Self::Iso2022Jp => "ISO-2022-JP",
            Self::Gbk => "GBK",
            Self::Gb18030 => "GB18030",
            Self::Big5 => "Big5",
            Self::EucKr => "EUC-KR",
            Self::Windows874 => "Windows-874",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        let norm = name.trim().to_ascii_lowercase().replace(['_', ' '], "-");
        match norm.as_str() {
            "utf-8" | "utf8" => Some(Self::Utf8),
            "utf-8-bom" | "utf-8-with-bom" | "utf8-bom" => Some(Self::Utf8Bom),
            "utf-16-le" | "utf16le" | "utf-16le" => Some(Self::Utf16Le),
            "utf-16-be" | "utf16be" | "utf-16be" => Some(Self::Utf16Be),
            "utf-16-le-bom" | "utf-16-le-with-bom" => Some(Self::Utf16LeBom),
            "utf-16-be-bom" | "utf-16-be-with-bom" => Some(Self::Utf16BeBom),
            "utf-32-le" | "utf32le" => Some(Self::Utf32Le),
            "utf-32-be" | "utf32be" => Some(Self::Utf32Be),
            "windows-1252" | "cp1252" | "win1252" | "ansi" => Some(Self::Windows1252),
            "windows-1250" | "cp1250" => Some(Self::Windows1250),
            "windows-1251" | "cp1251" => Some(Self::Windows1251),
            "windows-1253" | "cp1253" => Some(Self::Windows1253),
            "windows-1254" | "cp1254" => Some(Self::Windows1254),
            "windows-1255" | "cp1255" => Some(Self::Windows1255),
            "windows-1256" | "cp1256" => Some(Self::Windows1256),
            "windows-1257" | "cp1257" => Some(Self::Windows1257),
            "windows-1258" | "cp1258" => Some(Self::Windows1258),
            "iso-8859-1" | "latin1" | "latin-1" => Some(Self::Iso8859_1),
            "iso-8859-2" | "latin2" | "latin-2" => Some(Self::Iso8859_2),
            "iso-8859-3" => Some(Self::Iso8859_3),
            "iso-8859-4" => Some(Self::Iso8859_4),
            "iso-8859-5" => Some(Self::Iso8859_5),
            "iso-8859-6" => Some(Self::Iso8859_6),
            "iso-8859-7" => Some(Self::Iso8859_7),
            "iso-8859-8" => Some(Self::Iso8859_8),
            "iso-8859-10" => Some(Self::Iso8859_10),
            "iso-8859-13" => Some(Self::Iso8859_13),
            "iso-8859-14" => Some(Self::Iso8859_14),
            "iso-8859-15" | "latin9" | "latin-9" => Some(Self::Iso8859_15),
            "iso-8859-16" => Some(Self::Iso8859_16),
            "mac-roman" | "macintosh" => Some(Self::MacRoman),
            "mac-cyrillic" | "x-mac-cyrillic" => Some(Self::MacCyrillic),
            "koi8-r" => Some(Self::Koi8R),
            "koi8-u" => Some(Self::Koi8U),
            "shift-jis" | "shiftjis" | "sjis" => Some(Self::ShiftJis),
            "euc-jp" | "eucjp" => Some(Self::EucJp),
            "iso-2022-jp" => Some(Self::Iso2022Jp),
            "gbk" | "gb2312" => Some(Self::Gbk),
            "gb18030" => Some(Self::Gb18030),
            "big5" => Some(Self::Big5),
            "euc-kr" | "euckr" | "windows-949" => Some(Self::EucKr),
            "windows-874" | "tis-620" => Some(Self::Windows874),
            _ => None,
        }
    }

    pub fn to_encoding_rs(self) -> Option<&'static Encoding> {
        match self {
            Self::Utf8 | Self::Utf8Bom => Some(encoding_rs::UTF_8),
            Self::Utf16Le | Self::Utf16LeBom => Some(encoding_rs::UTF_16LE),
            Self::Utf16Be | Self::Utf16BeBom => Some(encoding_rs::UTF_16BE),
            Self::Utf32Le | Self::Utf32Be | Self::Iso8859_1 => None,
            Self::Windows1252 => Some(encoding_rs::WINDOWS_1252),
            Self::Windows1250 => Some(encoding_rs::WINDOWS_1250),
            Self::Windows1251 => Some(encoding_rs::WINDOWS_1251),
            Self::Windows1253 => Some(encoding_rs::WINDOWS_1253),
            Self::Windows1254 => Some(encoding_rs::WINDOWS_1254),
            Self::Windows1255 => Some(encoding_rs::WINDOWS_1255),
            Self::Windows1256 => Some(encoding_rs::WINDOWS_1256),
            Self::Windows1257 => Some(encoding_rs::WINDOWS_1257),
            Self::Windows1258 => Some(encoding_rs::WINDOWS_1258),
            Self::Iso8859_2 => Some(encoding_rs::ISO_8859_2),
            Self::Iso8859_3 => Some(encoding_rs::ISO_8859_3),
            Self::Iso8859_4 => Some(encoding_rs::ISO_8859_4),
            Self::Iso8859_5 => Some(encoding_rs::ISO_8859_5),
            Self::Iso8859_6 => Some(encoding_rs::ISO_8859_6),
            Self::Iso8859_7 => Some(encoding_rs::ISO_8859_7),
            Self::Iso8859_8 => Some(encoding_rs::ISO_8859_8),
            Self::Iso8859_10 => Some(encoding_rs::ISO_8859_10),
            Self::Iso8859_13 => Some(encoding_rs::ISO_8859_13),
            Self::Iso8859_14 => Some(encoding_rs::ISO_8859_14),
            Self::Iso8859_15 => Some(encoding_rs::ISO_8859_15),
            Self::Iso8859_16 => Some(encoding_rs::ISO_8859_16),
            Self::MacRoman => Some(encoding_rs::MACINTOSH),
            Self::MacCyrillic => Some(encoding_rs::X_MAC_CYRILLIC),
            Self::Koi8R => Some(encoding_rs::KOI8_R),
            Self::Koi8U => Some(encoding_rs::KOI8_U),
            Self::ShiftJis => Some(encoding_rs::SHIFT_JIS),
            Self::EucJp => Some(encoding_rs::EUC_JP),
            Self::Iso2022Jp => Some(encoding_rs::ISO_2022_JP),
            Self::Gbk => Some(encoding_rs::GBK),
            Self::Gb18030 => Some(encoding_rs::GB18030),
            Self::Big5 => Some(encoding_rs::BIG5),
            Self::EucKr => Some(encoding_rs::EUC_KR),
            Self::Windows874 => Some(encoding_rs::WINDOWS_874),
        }
    }

    pub fn bom_bytes(self) -> &'static [u8] {
        match self {
            Self::Utf8Bom => &[0xEF, 0xBB, 0xBF],
            Self::Utf16LeBom => &[0xFF, 0xFE],
            Self::Utf16BeBom => &[0xFE, 0xFF],
            Self::Utf32Le => &[0xFF, 0xFE, 0x00, 0x00],
            Self::Utf32Be => &[0x00, 0x00, 0xFE, 0xFF],
            _ => &[],
        }
    }

    fn from_encoding_rs(enc: &'static Encoding) -> Option<Self> {
        Self::ALL.iter().copied().find(|e| {
            !matches!(e, Self::Utf8Bom | Self::Utf16LeBom | Self::Utf16BeBom)
                && e.to_encoding_rs() == Some(enc)
        })
    }
}

/// Detect encoding from raw file bytes: BOM check -> UTF-16 without BOM -> strict UTF-8 -> `chardetng` -> `fallback`.
pub fn detect_encoding(bytes: &[u8], fallback: EncodingId) -> EncodingId {
    if bytes.is_empty() {
        return EncodingId::Utf8;
    }

    // 1. Check BOMs (order matters: UTF-32 LE starts with FF FE 00 00, same prefix as UTF-16 LE)
    if bytes.starts_with(&[0x00, 0x00, 0xFE, 0xFF]) {
        return EncodingId::Utf32Be;
    }
    if bytes.starts_with(&[0xFF, 0xFE, 0x00, 0x00]) {
        return EncodingId::Utf32Le;
    }
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return EncodingId::Utf8Bom;
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return EncodingId::Utf16LeBom;
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return EncodingId::Utf16BeBom;
    }

    // 2. Heuristic null-byte check for UTF-16 without BOM. Before UTF-8, because UTF-16 text in
    //    a Latin script is also valid UTF-8 (NUL is an ASCII character)
    let sample = &bytes[..bytes.len().min(4096)];
    if sample.len() >= 4 && sample.len().is_multiple_of(2) {
        let mut even_nulls = 0usize;
        let mut odd_nulls = 0usize;
        for (i, &b) in sample.iter().enumerate() {
            if b == 0 {
                if i % 2 == 0 {
                    even_nulls += 1;
                } else {
                    odd_nulls += 1;
                }
            }
        }
        let pairs = sample.len() / 2;
        if odd_nulls > pairs / 3 && even_nulls == 0 {
            return EncodingId::Utf16Le;
        }
        if even_nulls > pairs / 3 && odd_nulls == 0 {
            return EncodingId::Utf16Be;
        }
    }

    // 3. Check if valid UTF-8 (fast path for ASCII & UTF-8; allow incomplete multi-byte sequence
    //    at the very end when `bytes` is a prefix sample of a larger streamed file)
    match std::str::from_utf8(bytes) {
        Ok(_) => return EncodingId::Utf8,
        Err(e) if e.error_len().is_none() && bytes.len() >= 4096 => return EncodingId::Utf8,
        Err(_) => {}
    }

    // 4. Statistical detection via `chardetng`
    let mut detector = EncodingDetector::new(Iso2022JpDetection::Allow);
    let detect_slice = &bytes[..bytes.len().min(65536)];
    detector.feed(detect_slice, true);
    let guessed = detector.guess(None, Utf8Detection::Deny);
    if guessed == encoding_rs::UTF_8 {
        return fallback;
    }
    EncodingId::from_encoding_rs(guessed).unwrap_or(fallback)
}

/// Decode raw bytes into a UTF-8 Rust `String`. Returns `(decoded_text, had_replacement_errors)`.
pub fn decode_bytes(bytes: &[u8], enc: EncodingId) -> (String, bool) {
    match enc {
        EncodingId::Utf8 => {
            if let Ok(s) = std::str::from_utf8(bytes) {
                (s.to_string(), false)
            } else {
                (String::from_utf8_lossy(bytes).into_owned(), true)
            }
        }
        EncodingId::Utf8Bom => {
            let stripped = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
            if let Ok(s) = std::str::from_utf8(stripped) {
                (s.to_string(), false)
            } else {
                (String::from_utf8_lossy(stripped).into_owned(), true)
            }
        }
        EncodingId::Utf16Le | EncodingId::Utf16LeBom => {
            let stripped = bytes.strip_prefix(&[0xFF, 0xFE]).unwrap_or(bytes);
            let (cow, had_errors) = encoding_rs::UTF_16LE.decode_without_bom_handling(stripped);
            (cow.into_owned(), had_errors)
        }
        EncodingId::Utf16Be | EncodingId::Utf16BeBom => {
            let stripped = bytes.strip_prefix(&[0xFE, 0xFF]).unwrap_or(bytes);
            let (cow, had_errors) = encoding_rs::UTF_16BE.decode_without_bom_handling(stripped);
            (cow.into_owned(), had_errors)
        }
        EncodingId::Utf32Le => {
            let stripped = bytes
                .strip_prefix(&[0xFF, 0xFE, 0x00, 0x00])
                .unwrap_or(bytes);
            decode_utf32(stripped, true)
        }
        EncodingId::Utf32Be => {
            let stripped = bytes
                .strip_prefix(&[0x00, 0x00, 0xFE, 0xFF])
                .unwrap_or(bytes);
            decode_utf32(stripped, false)
        }
        EncodingId::Iso8859_1 => {
            // Pure ISO-8859-1 maps every byte 0x00..=0xFF directly to U+0000..=U+00FF
            let s: String = bytes.iter().map(|&b| b as char).collect();
            (s, false)
        }
        other => {
            let rs_enc = other.to_encoding_rs().unwrap_or(encoding_rs::WINDOWS_1252);
            let (cow, had_errors) = rs_enc.decode_without_bom_handling(bytes);
            (cow.into_owned(), had_errors)
        }
    }
}

fn decode_utf32(bytes: &[u8], le: bool) -> (String, bool) {
    let mut out = String::with_capacity(bytes.len() / 4);
    let mut had_errors = !bytes.len().is_multiple_of(4);
    for chunk in bytes.as_chunks::<4>().0 {
        let arr = [chunk[0], chunk[1], chunk[2], chunk[3]];
        let code = if le {
            u32::from_le_bytes(arr)
        } else {
            u32::from_be_bytes(arr)
        };
        if let Some(ch) = char::from_u32(code) {
            out.push(ch);
        } else {
            out.push('\u{FFFD}');
            had_errors = true;
        }
    }
    // A truncated final unit is shown, like a stray trailing byte in UTF-16
    if had_errors && !bytes.len().is_multiple_of(4) {
        out.push('\u{FFFD}');
    }
    (out, had_errors)
}

/// Encode UTF-8 string into raw bytes in the specified encoding.
/// Returns `(encoded_bytes, had_unrepresentable_chars)`.
pub fn encode_str(text: &str, enc: EncodingId) -> (Vec<u8>, bool) {
    match enc {
        EncodingId::Utf8 => (text.as_bytes().to_vec(), false),
        EncodingId::Utf8Bom => {
            let mut out = Vec::with_capacity(text.len() + 3);
            out.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
            out.extend_from_slice(text.as_bytes());
            (out, false)
        }
        EncodingId::Utf16Le => (encode_utf16(text, true, false), false),
        EncodingId::Utf16LeBom => (encode_utf16(text, true, true), false),
        EncodingId::Utf16Be => (encode_utf16(text, false, false), false),
        EncodingId::Utf16BeBom => (encode_utf16(text, false, true), false),
        EncodingId::Utf32Le => {
            let mut out = Vec::with_capacity(text.chars().count() * 4 + 4);
            out.extend_from_slice(&[0xFF, 0xFE, 0x00, 0x00]);
            for c in text.chars() {
                out.extend_from_slice(&(c as u32).to_le_bytes());
            }
            (out, false)
        }
        EncodingId::Utf32Be => {
            let mut out = Vec::with_capacity(text.chars().count() * 4 + 4);
            out.extend_from_slice(&[0x00, 0x00, 0xFE, 0xFF]);
            for c in text.chars() {
                out.extend_from_slice(&(c as u32).to_be_bytes());
            }
            (out, false)
        }
        EncodingId::Iso8859_1 => {
            let mut out = Vec::with_capacity(text.len());
            let mut had_unrep = false;
            for c in text.chars() {
                let code = c as u32;
                if code <= 0xFF {
                    out.push(code as u8);
                } else {
                    out.push(b'?');
                    had_unrep = true;
                }
            }
            (out, had_unrep)
        }
        other => {
            let rs_enc = other.to_encoding_rs().unwrap_or(encoding_rs::UTF_8);
            let (cow, _, had_unrep) = rs_enc.encode(text);
            (cow.into_owned(), had_unrep)
        }
    }
}

/// Whether every character of `text` survives encoding to `enc`.
pub fn can_encode(text: &str, enc: EncodingId) -> bool {
    match enc {
        EncodingId::Utf8
        | EncodingId::Utf8Bom
        | EncodingId::Utf16Le
        | EncodingId::Utf16LeBom
        | EncodingId::Utf16Be
        | EncodingId::Utf16BeBom
        | EncodingId::Utf32Le
        | EncodingId::Utf32Be => true,
        _ => !encode_str(text, enc).1,
    }
}

fn encode_utf16(text: &str, le: bool, bom: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() * 2 + if bom { 2 } else { 0 });
    if bom {
        if le {
            out.extend_from_slice(&[0xFF, 0xFE]);
        } else {
            out.extend_from_slice(&[0xFE, 0xFF]);
        }
    }
    for u in text.encode_utf16() {
        let bytes = if le { u.to_le_bytes() } else { u.to_be_bytes() };
        out.extend_from_slice(&bytes);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_utf8_and_bom_roundtrip() {
        let text = "Hello, żółć! 日本語";
        let (bytes, unrep) = encode_str(text, EncodingId::Utf8Bom);
        assert!(!unrep);
        assert_eq!(
            detect_encoding(&bytes, EncodingId::Windows1252),
            EncodingId::Utf8Bom
        );
        let (decoded, err) = decode_bytes(&bytes, EncodingId::Utf8Bom);
        assert!(!err);
        assert_eq!(decoded, text);
    }

    #[test]
    fn test_windows1250_polish_roundtrip() {
        let text = "Zażółć gęślą jaźń";
        let (bytes, unrep) = encode_str(text, EncodingId::Windows1250);
        assert!(!unrep);
        let (decoded, err) = decode_bytes(&bytes, EncodingId::Windows1250);
        assert!(!err);
        assert_eq!(decoded, text);
    }

    #[test]
    fn test_utf16le_bom_detection() {
        let text = "Hello UTF-16!";
        let (bytes, _) = encode_str(text, EncodingId::Utf16LeBom);
        assert_eq!(
            detect_encoding(&bytes, EncodingId::Utf8),
            EncodingId::Utf16LeBom
        );
        let (decoded, err) = decode_bytes(&bytes, EncodingId::Utf16LeBom);
        assert!(!err);
        assert_eq!(decoded, text);
    }

    #[test]
    fn test_line_ending_detect_and_apply() {
        let (norm, eol) = LineEnding::detect_and_normalize("a\r\nb\r\nc", LineEnding::Lf);
        assert_eq!(eol, LineEnding::Crlf);
        assert_eq!(norm, "a\nb\nc");
        assert_eq!(LineEnding::apply(&norm, LineEnding::Crlf), "a\r\nb\r\nc");
    }
}

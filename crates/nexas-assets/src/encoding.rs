use encoding_rs::{BIG5, EUC_JP, EUC_KR, GBK, SHIFT_JIS, WINDOWS_1251, WINDOWS_1252};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum TextEncoding {
    #[default]
    Auto,
    ShiftJis,
    Utf8,
    Gbk,
    Big5,
    Cp949,
    Cp1252,
    Cp1251,
    EucJp,
}

impl TextEncoding {
    pub fn from_name(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" | "" => Self::Auto,
            "sjis" | "shift-jis" | "shift_jis" | "cp932" | "ms932" | "japanese" => Self::ShiftJis,
            "utf8" | "utf-8" | "u8" => Self::Utf8,
            "gbk" | "gb2312" | "gb18030" | "cp936" | "zh-cn" | "sc" => Self::Gbk,
            "big5" | "cp950" | "zh-tw" | "tc" => Self::Big5,
            "cp949" | "euc-kr" | "euckr" | "korean" | "kr" => Self::Cp949,
            "cp1252" | "windows-1252" | "latin1" | "latin" | "en" | "id" => Self::Cp1252,
            "cp1251" | "windows-1251" | "cyrillic" | "ru" => Self::Cp1251,
            "euc-jp" | "eucjp" => Self::EucJp,
            _ => Self::Auto,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::ShiftJis => "sjis",
            Self::Utf8 => "utf8",
            Self::Gbk => "gbk",
            Self::Big5 => "big5",
            Self::Cp949 => "cp949",
            Self::Cp1252 => "cp1252",
            Self::Cp1251 => "cp1251",
            Self::EucJp => "eucjp",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Auto => "Auto Detect",
            Self::ShiftJis => "Shift-JIS (CP932)",
            Self::Utf8 => "UTF-8",
            Self::Gbk => "GBK (CP936)",
            Self::Big5 => "Big5 (CP950)",
            Self::Cp949 => "CP949 (EUC-KR)",
            Self::Cp1252 => "Windows-1252 (Latin)",
            Self::Cp1251 => "Windows-1251 (Cyrillic)",
            Self::EucJp => "EUC-JP",
        }
    }
}

pub fn to_lower_ascii(s: &str) -> String {
    s.to_ascii_lowercase()
}

pub fn strip_path(s: &str) -> &str {
    match s.rfind(['/', '\\']) {
        Some(pos) => &s[pos + 1..],
        None => s,
    }
}

pub fn strip_extension(s: &str) -> &str {
    let base = strip_path(s);
    match base.rfind('.') {
        Some(dot) if dot > 0 => &base[..dot],
        _ => base,
    }
}

pub fn fnv1a_lower_hash(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        let lb = b.to_ascii_lowercase();
        h ^= lb as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn is_valid_utf8_with_multibyte(bytes: &[u8]) -> (bool, usize) {
    let mut multi = 0usize;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b < 0x80 {
            i += 1;
        } else if (0xC2..=0xDF).contains(&b) {
            if i + 1 >= bytes.len() || (bytes[i + 1] & 0xC0) != 0x80 {
                return (false, 0);
            }
            multi += 1;
            i += 2;
        } else if (0xE0..=0xEF).contains(&b) {
            if i + 2 >= bytes.len()
                || (bytes[i + 1] & 0xC0) != 0x80
                || (bytes[i + 2] & 0xC0) != 0x80
            {
                return (false, 0);
            }
            if b == 0xE0 && bytes[i + 1] < 0xA0 {
                return (false, 0);
            }
            if b == 0xED && bytes[i + 1] >= 0xA0 {
                return (false, 0);
            }
            multi += 1;
            i += 3;
        } else if (0xF0..=0xF4).contains(&b) {
            if i + 3 >= bytes.len()
                || (bytes[i + 1] & 0xC0) != 0x80
                || (bytes[i + 2] & 0xC0) != 0x80
                || (bytes[i + 3] & 0xC0) != 0x80
            {
                return (false, 0);
            }
            if b == 0xF0 && bytes[i + 1] < 0x90 {
                return (false, 0);
            }
            if b == 0xF4 && bytes[i + 1] > 0x8F {
                return (false, 0);
            }
            multi += 1;
            i += 4;
        } else {
            return (false, 0);
        }
    }
    (true, multi)
}

fn score_sjis(samples: &[&[u8]]) -> i64 {
    let mut score = 0i64;
    for s in samples {
        let mut i = 0;
        while i < s.len() {
            let b = s[i];
            if b < 0x80 {
                i += 1;
            } else if (0xA1..=0xDF).contains(&b) {
                score += 1;
                i += 1;
            } else if (0x81..=0x9F).contains(&b) || (0xE0..=0xFC).contains(&b) {
                if i + 1 >= s.len() {
                    score -= 10;
                    break;
                }
                let b2 = s[i + 1];
                if (0x40..=0x7E).contains(&b2) || (0x80..=0xFC).contains(&b2) {
                    if b == 0x82 && (0x9F..=0xF1).contains(&b2) {
                        score += 6; // Hiragana
                    } else if b == 0x83 && (0x40..=0x96).contains(&b2) {
                        score += 5; // Katakana
                    } else if b == 0x81 && (0x40..=0xAC).contains(&b2) {
                        score += 4; // JP punctuation
                    } else if (0x88..=0x9F).contains(&b) {
                        score += 3; // JIS level 1 Kanji
                    } else if (0xE0..=0xEA).contains(&b) {
                        score += 2; // JIS level 2 Kanji
                    } else {
                        score += 1;
                    }
                    i += 2;
                } else {
                    score -= 12;
                    i += 1;
                }
            } else {
                score -= 12;
                i += 1;
            }
        }
    }
    score
}

fn score_gbk(samples: &[&[u8]]) -> i64 {
    let mut score = 0i64;
    for s in samples {
        let mut i = 0;
        while i < s.len() {
            let b = s[i];
            if b < 0x80 {
                i += 1;
            } else if (0x81..=0xFE).contains(&b) {
                if i + 1 >= s.len() {
                    score -= 10;
                    break;
                }
                let b2 = s[i + 1];
                if (0x40..=0x7E).contains(&b2) || (0x80..=0xFE).contains(&b2) {
                    if (0xB0..=0xD7).contains(&b) && (0xA1..=0xFE).contains(&b2) {
                        score += 4; // GB2312 level 1 common Hanzi
                    } else if (0xA1..=0xA3).contains(&b) && (0xA1..=0xFE).contains(&b2) {
                        score += 3; // CJK punctuation
                    } else if (0xD8..=0xF7).contains(&b) && (0xA1..=0xFE).contains(&b2) {
                        score += 2;
                    } else {
                        score -= 1; // rare GBK extension (often SJIS bytes!)
                    }
                    i += 2;
                } else {
                    score -= 12;
                    i += 1;
                }
            } else {
                score -= 12;
                i += 1;
            }
        }
    }
    score
}

fn score_big5(samples: &[&[u8]]) -> i64 {
    let mut score = 0i64;
    for s in samples {
        let mut i = 0;
        while i < s.len() {
            let b = s[i];
            if b < 0x80 {
                i += 1;
            } else if (0x81..=0xFE).contains(&b) {
                if i + 1 >= s.len() {
                    score -= 10;
                    break;
                }
                let b2 = s[i + 1];
                if (0x40..=0x7E).contains(&b2) || (0xA1..=0xFE).contains(&b2) {
                    if (0xA4..=0xC6).contains(&b) {
                        score += 4; // Big5 common Hanzi
                    } else if (0xA1..=0xA3).contains(&b) {
                        score += 2;
                    } else {
                        score -= 1;
                    }
                    i += 2;
                } else {
                    score -= 12;
                    i += 1;
                }
            } else {
                score -= 12;
                i += 1;
            }
        }
    }
    score
}

fn score_cp949(samples: &[&[u8]]) -> i64 {
    let mut score = 0i64;
    for s in samples {
        let mut i = 0;
        while i < s.len() {
            let b = s[i];
            if b < 0x80 {
                i += 1;
            } else if (0x81..=0xFE).contains(&b) {
                if i + 1 >= s.len() {
                    score -= 10;
                    break;
                }
                let b2 = s[i + 1];
                // KS X 1001 Hangul syllables: 0xB0..=0xC8, 0xA1..=0xFE
                if (0xB0..=0xC8).contains(&b) && (0xA1..=0xFE).contains(&b2) {
                    score += 5;
                    i += 2;
                } else if (0xA1..=0xAC).contains(&b) && (0xA1..=0xFE).contains(&b2) {
                    score += 2;
                    i += 2;
                } else if (0x81..=0xC6).contains(&b)
                    && ((0x41..=0x5A).contains(&b2)
                        || (0x61..=0x7A).contains(&b2)
                        || (0x81..=0xFE).contains(&b2))
                {
                    // Penalize UHC leads outside KS X 1001 to prevent Shift-JIS / GBK false positives.
                    score -= 4;
                    i += 2;
                } else {
                    score -= 14;
                    i += 1;
                }
            } else {
                score -= 12;
                i += 1;
            }
        }
    }
    score
}

fn score_cp1251(samples: &[&[u8]]) -> i64 {
    let mut cyr_runs = 0i64;
    let mut non_ascii = 0i64;
    for s in samples {
        let mut run = 0;
        for &b in *s {
            if b >= 0x80 {
                non_ascii += 1;
                if b >= 0xC0 {
                    run += 1;
                    if run >= 3 {
                        cyr_runs += 2;
                    }
                } else {
                    run = 0;
                }
            } else {
                run = 0;
            }
        }
    }
    if non_ascii == 0 {
        return -1000;
    }
    // Only prefer CP1251 if almost all high bytes are Cyrillic letters
    if cyr_runs * 2 > non_ascii {
        cyr_runs
    } else {
        -50
    }
}

/// Detect the encoding for a whole table/script/archive from raw byte slices.
pub fn detect_table_encoding(
    samples: &[&[u8]],
    requested: TextEncoding,
    hint_utf8: bool,
) -> TextEncoding {
    if requested != TextEncoding::Auto {
        return requested;
    }

    let mut total_non_ascii = 0usize;
    let mut all_valid_utf8 = true;
    let mut utf8_multibytes = 0usize;

    for s in samples {
        let has_hi = s.iter().any(|&b| b >= 0x80);
        if !has_hi {
            continue;
        }
        total_non_ascii += s.iter().filter(|&&b| b >= 0x80).count();
        let (ok, multi) = is_valid_utf8_with_multibyte(s);
        if !ok {
            all_valid_utf8 = false;
        } else {
            utf8_multibytes += multi;
        }
    }

    if total_non_ascii == 0 {
        return if hint_utf8 {
            TextEncoding::Utf8
        } else {
            TextEncoding::ShiftJis
        };
    }

    if all_valid_utf8 && utf8_multibytes > 0 {
        // Strict UTF-8 validity across multiple multi-byte characters is overwhelmingly unlikely by accident
        if hint_utf8 || utf8_multibytes >= 2 {
            return TextEncoding::Utf8;
        }
    }

    let sjis = score_sjis(samples);
    let gbk = score_gbk(samples);
    let big5 = score_big5(samples);
    let cp949 = score_cp949(samples);
    let cp1251 = score_cp1251(samples);

    let mut best = (sjis, TextEncoding::ShiftJis);
    // Slight preference for Shift-JIS (native NeXAS) unless another encoding clearly beats it
    if gbk > best.0 + 6 {
        best = (gbk, TextEncoding::Gbk);
    }
    if big5 > best.0 + 6 {
        best = (big5, TextEncoding::Big5);
    }
    if cp949 > best.0 + 8 {
        best = (cp949, TextEncoding::Cp949);
    }
    if cp1251 > best.0 + 12 {
        best = (cp1251, TextEncoding::Cp1251);
    }
    if best.0 < 0 {
        // Fallback for pure Western Latin accented text (Windows-1252)
        return TextEncoding::Cp1252;
    }
    best.1
}

/// Decode raw byte slice to UTF-8 String using resolved encoding.
pub fn decode_bytes(bytes: &[u8], enc: TextEncoding, strict_override: bool) -> String {
    // Strip trailing NUL terminators (common in .datu8 / .binu8 length-prefixed strings.)
    let mut slice = bytes;
    while slice.last() == Some(&0) {
        slice = &slice[..slice.len() - 1];
    }
    if slice.is_empty() {
        return String::new();
    }
    if slice.starts_with(&[0xEF, 0xBB, 0xBF]) {
        slice = &slice[3..];
    }

    if slice.is_ascii() {
        return String::from_utf8_lossy(slice).into_owned();
    }

    match enc {
        TextEncoding::Utf8 => {
            if let Ok(s) = std::str::from_utf8(slice) {
                return s.to_owned();
            }
            if strict_override {
                return String::from_utf8_lossy(slice).into_owned();
            }
            let (cow, _, _) = SHIFT_JIS.decode(slice);
            cow.into_owned()
        }
        TextEncoding::ShiftJis | TextEncoding::Auto => {
            if !strict_override {
                let (ok, multi) = is_valid_utf8_with_multibyte(slice);
                if ok && multi >= 2 {
                    if let Ok(s) = std::str::from_utf8(slice) {
                        return s.to_owned();
                    }
                }
            }
            let (cow, _, _) = SHIFT_JIS.decode(slice);
            cow.into_owned()
        }
        TextEncoding::Gbk => GBK.decode(slice).0.into_owned(),
        TextEncoding::Big5 => BIG5.decode(slice).0.into_owned(),
        TextEncoding::Cp949 => EUC_KR.decode(slice).0.into_owned(),
        TextEncoding::Cp1252 => WINDOWS_1252.decode(slice).0.into_owned(),
        TextEncoding::Cp1251 => WINDOWS_1251.decode(slice).0.into_owned(),
        TextEncoding::EucJp => EUC_JP.decode(slice).0.into_owned(),
    }
}

/// Encode a UTF-8 string to raw bytes for native Windows PC NeXAS `.dat` files
/// (UTF-8 for modern Entergram titles, Shift-JIS / CP932 for legacy titles).
pub fn encode_bytes(s: &str, use_utf8: bool) -> Vec<u8> {
    if use_utf8 {
        s.as_bytes().to_vec()
    } else {
        SHIFT_JIS.encode(s).0.into_owned()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MsgTokenKind {
    Text,
    Ruby,
    Newline,
    PauseMs,
    WaitClick,
    StandExpr,
    Voice,
    InstantOn,
    BoldToggle,
    PageBreak,
}

#[derive(Debug, Clone)]
pub struct MsgToken {
    pub kind: MsgTokenKind,
    pub text: String,
    pub ruby: String,
    pub color_index: i32,
    pub font_size_idx: i32,
    pub pause_ms: i32,
}

impl MsgToken {
    pub fn char_count(&self) -> usize {
        match self.kind {
            MsgTokenKind::Text | MsgTokenKind::Ruby => self.text.chars().count(),
            _ => 0,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ParsedMessage {
    pub speaker: String,
    pub text: String,
    pub voice_id: String,
    pub tokens: Vec<MsgToken>,
    pub total_chars: usize,
    pub no_wait: bool,
    pub auto_advance_on_end: bool,
    pub auto_advance_auto: bool,
    pub text_speed_override: Option<i32>,
    pub has_d_tag: bool,
    pub starts_with_quote: bool,
}

fn replace_name_macros_with_names(
    s: &str,
    player_names: &[String; 3],
    changed: &[bool; 3],
) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    // 1. Handle @*name@00@Fallback@*@ (00=last, 01=first, 02=nick/zodiac)
    while let Some(idx) = rest.find("@*name@") {
        out.push_str(&rest[..idx]);
        let after = &rest[idx + 7..];
        if let Some(p1) = after.find('@') {
            let slot_str = &after[..p1];
            let after_p1 = &after[p1 + 1..];
            if let Some(p2) = after_p1.find("@*@") {
                let fallback = &after_p1[..p2];
                let slot = slot_str.trim().parse::<usize>().ok();
                if let Some(si) = slot.filter(|&k| k < 3) {
                    // In native NeXAS, @*name@00@Fallback@*@ ALWAYS substitutes the active
                    // player_names[si] whenever non-empty (falling back ONLY if uninitialized).
                    // `changed[si]` is strictly for IsChangePlayerName() voice branching, NOT
                    // for suppressing name substitution when defaults match the patch (e.g. Lya/Thirex).
                    let _ = changed;
                    if !player_names[si].is_empty() {
                        out.push_str(&player_names[si]);
                    } else {
                        out.push_str(fallback);
                    }
                } else {
                    out.push_str(fallback);
                }
                rest = &after_p1[p2 + 3..];
                continue;
            }
        }
        out.push_str("@*name@");
        rest = after;
    }
    out.push_str(rest);

    // 2. Handle @u00 / @u01 / @u02 classic NeXAS player name substitution tags
    if !out.contains("@u0") {
        return out;
    }
    let mut final_out = String::with_capacity(out.len());
    let bytes = out.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    while i < len {
        if bytes[i] == b'@'
            && i + 3 < len
            && bytes[i + 1] == b'u'
            && bytes[i + 2] == b'0'
            && matches!(bytes[i + 3], b'0' | b'1' | b'2')
        {
            let si = (bytes[i + 3] - b'0') as usize;
            if !player_names[si].is_empty() {
                final_out.push_str(&player_names[si]);
            }
            i += 4;
            continue;
        }
        let ch = out[i..].chars().next().unwrap();
        final_out.push(ch);
        i += ch.len_utf8();
    }
    final_out
}

fn scan_digits(bytes: &[u8], start: usize, max_digits: usize) -> usize {
    let end = (start + max_digits).min(bytes.len());
    let mut i = start;
    while i < end && bytes[i].is_ascii_digit() {
        i += 1;
    }
    i
}

fn match_voice_tag(s: &str, at_pos: usize) -> Option<(usize, String)> {
    let bytes = s.as_bytes();
    if at_pos + 2 >= bytes.len()
        || bytes[at_pos] != b'@'
        || !matches!(bytes[at_pos + 1], b'v' | b'V')
    {
        return None;
    }
    let p = at_pos + 2;
    if s[p..].starts_with("awase") {
        let d_end = scan_digits(bytes, p + 5, 4);
        if d_end > p + 5 {
            return Some((d_end, s[p..d_end].to_owned()));
        }
        return None;
    }
    let mut d_end = scan_digits(bytes, p, 12);
    if d_end - p >= 4 {
        if d_end < bytes.len() && bytes[d_end].is_ascii_lowercase() {
            d_end += 1;
        }
        return Some((d_end, s[p..d_end].to_owned()));
    }
    None
}

fn extract_and_strip_voice_tags(s: &str) -> (String, String) {
    let mut out = String::with_capacity(s.len());
    let mut first_voice = String::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'@' {
            if let Some((end_pos, vid)) = match_voice_tag(s, i) {
                if first_voice.is_empty() {
                    first_voice = vid;
                }
                i = end_pos;
                continue;
            }
        }
        let ch = s[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    (out, first_voice)
}

fn flush_text(tokens: &mut Vec<MsgToken>, buf: &mut String, color_idx: i32, font_size_idx: i32) {
    if !buf.is_empty() {
        tokens.push(MsgToken {
            kind: MsgTokenKind::Text,
            text: std::mem::take(buf),
            ruby: String::new(),
            color_index: color_idx,
            font_size_idx,
            pause_ms: 0,
        });
    }
}

pub fn format_message(raw_speaker: &str, raw_message: &str) -> ParsedMessage {
    let empty: [String; 3] = Default::default();
    format_message_with_names(raw_speaker, raw_message, &empty, &[false; 3])
}

pub fn format_message_with_names(
    raw_speaker: &str,
    raw_message: &str,
    player_names: &[String; 3],
    changed: &[bool; 3],
) -> ParsedMessage {
    let mut res = ParsedMessage {
        speaker: clean_inline_with_names(raw_speaker, player_names, changed)
            .trim()
            .to_owned(),
        ..Default::default()
    };
    parse_segment_into(&mut res, raw_message, player_names, changed, -1, 0);
    if let Some(first) = res.text.chars().next() {
        res.starts_with_quote = is_opening_quote(first);
    }
    res
}

/// Incrementally parse and append an `AddMessage` fragment onto an existing `ParsedMessage`
/// without resetting previously revealed text, inline event indices, or playing voice.
/// Returns `Some(voice_id)` only if `raw_addition` itself introduces a new `@v` tag.
pub fn append_message_segment(
    existing: &mut ParsedMessage,
    raw_addition: &str,
    player_names: &[String; 3],
    changed: &[bool; 3],
) -> Option<String> {
    let (start_color, start_size) = existing
        .tokens
        .last()
        .map(|t| (t.color_index, t.font_size_idx))
        .unwrap_or((-1, 0));
    let mut seg = ParsedMessage::default();
    parse_segment_into(&mut seg, raw_addition, player_names, changed, start_color, start_size);
    existing.tokens.extend(seg.tokens);
    existing.text.push_str(&seg.text);
    existing.total_chars = existing.tokens.iter().map(MsgToken::char_count).sum();
    // Trailing wait mode of the newly appended segment governs what happens at the new end of text.
    existing.no_wait = seg.no_wait;
    existing.auto_advance_on_end = seg.auto_advance_on_end;
    existing.auto_advance_auto |= seg.auto_advance_auto;
    existing.has_d_tag |= seg.has_d_tag;
    if seg.text_speed_override.is_some() {
        existing.text_speed_override = seg.text_speed_override;
    }
    if existing.text.chars().next().is_some_and(is_opening_quote) {
        existing.starts_with_quote = true;
    }
    if !seg.voice_id.is_empty() {
        existing.voice_id = seg.voice_id.clone();
        Some(seg.voice_id)
    } else {
        None
    }
}

fn parse_segment_into(
    res: &mut ParsedMessage,
    raw_message: &str,
    player_names: &[String; 3],
    changed: &[bool; 3],
    start_color: i32,
    start_size: i32,
) {
    let msg = replace_name_macros_with_names(raw_message, player_names, changed);

    let mut buf = String::new();
    let mut cur_color = start_color;
    let mut cur_size = start_size;
    let bytes = msg.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;

    while i < len {
        let b = bytes[i];
        if b == b'\r' {
            i += 1;
            continue;
        }
        if b == b'\n' {
            flush_text(&mut res.tokens, &mut buf, cur_color, cur_size);
            res.tokens.push(MsgToken {
                kind: MsgTokenKind::Newline,
                text: "\n".into(),
                ruby: String::new(),
                color_index: cur_color,
                font_size_idx: cur_size,
                pause_ms: 0,
            });
            res.text.push('\n');
            i += 1;
            continue;
        }
        if b == b'@' && i + 1 < len {
            let code = bytes[i + 1];
            match code {
                b'v' | b'V' => {
                    if let Some((end_pos, vid)) = match_voice_tag(&msg, i) {
                        flush_text(&mut res.tokens, &mut buf, cur_color, cur_size);
                        if res.voice_id.is_empty() {
                            res.voice_id = vid.clone();
                        }
                        res.tokens.push(MsgToken {
                            kind: MsgTokenKind::Voice,
                            text: vid,
                            ruby: String::new(),
                            color_index: cur_color,
                            font_size_idx: cur_size,
                            pause_ms: 0,
                        });
                        i = end_pos;
                        continue;
                    }
                }
                b'n' => {
                    flush_text(&mut res.tokens, &mut buf, cur_color, cur_size);
                    res.tokens.push(MsgToken {
                        kind: MsgTokenKind::Newline,
                        text: "\n".into(),
                        ruby: String::new(),
                        color_index: cur_color,
                        font_size_idx: cur_size,
                        pause_ms: 0,
                    });
                    res.text.push('\n');
                    i += 2;
                    continue;
                }
                b'r' => {
                    if let Some(rel1) = msg[i + 2..].find('@') {
                        let sep1 = i + 2 + rel1;
                        if let Some(rel2) = msg[sep1 + 1..].find('@') {
                            let sep2 = sep1 + 1 + rel2;
                            flush_text(&mut res.tokens, &mut buf, cur_color, cur_size);
                            let base = &msg[i + 2..sep1];
                            let ruby = &msg[sep1 + 1..sep2];
                            if !base.is_empty() {
                                res.tokens.push(MsgToken {
                                    kind: MsgTokenKind::Ruby,
                                    text: base.to_owned(),
                                    ruby: ruby.to_owned(),
                                    color_index: cur_color,
                                    font_size_idx: cur_size,
                                    pause_ms: 0,
                                });
                                res.text.push_str(base);
                            }
                            i = sep2 + 1;
                            continue;
                        }
                    }
                }
                b'c' | b'o' => {
                    let num_end = scan_digits(bytes, i + 2, 3);
                    flush_text(&mut res.tokens, &mut buf, cur_color, cur_size);
                    if num_end > i + 2 {
                        let c_val = msg[i + 2..num_end].parse::<i32>().unwrap_or(0);
                        cur_color = if c_val == 0 { -1 } else { c_val };
                    }
                    i = num_end;
                    continue;
                }
                b's' => {
                    let num_end = scan_digits(bytes, i + 2, 3);
                    if num_end > i + 2 {
                        flush_text(&mut res.tokens, &mut buf, cur_color, cur_size);
                        let s_val = msg[i + 2..num_end].parse::<i32>().unwrap_or(0);
                        cur_size = if (1..=6).contains(&s_val) { s_val } else { 0 };
                        i = num_end;
                        continue;
                    }
                }
                b'm' => {
                    // Native CMessageWindow @mNN (0x6cff70): 2-digit text reveal speed override (0..32)
                    let num_end = scan_digits(bytes, i + 2, 2);
                    if num_end > i + 2 {
                        let spd = msg[i + 2..num_end].parse::<i32>().unwrap_or(16).clamp(0, 32);
                        res.text_speed_override = Some(spd);
                        i = num_end;
                        continue;
                    }
                }
                b'w' | b't' => {
                    let num_end = scan_digits(bytes, i + 2, 4);
                    flush_text(&mut res.tokens, &mut buf, cur_color, cur_size);
                    let ticks = if num_end > i + 2 {
                        msg[i + 2..num_end].parse::<i32>().unwrap_or(20)
                    } else {
                        20
                    };
                    if ticks > 0 {
                        res.tokens.push(MsgToken {
                            kind: MsgTokenKind::PauseMs,
                            text: String::new(),
                            ruby: String::new(),
                            color_index: cur_color,
                            font_size_idx: cur_size,
                            pause_ms: ticks * 10,
                        });
                    }
                    i = num_end;
                    continue;
                }
                b'k' => {
                    flush_text(&mut res.tokens, &mut buf, cur_color, cur_size);
                    // Mid-message `@k` pauses inline until click (`WaitClick`).
                    // Trailing `@k` defers the click wait to an explicit `WaitMessage()` call
                    // so post-SetMessage stand/emoji effects run immediately BEFORE pausing for click.
                    let rest_after = &msg[i + 2..];
                    let has_more_visible = !clean_inline(rest_after).trim().is_empty();
                    if has_more_visible {
                        res.tokens.push(MsgToken {
                            kind: MsgTokenKind::WaitClick,
                            text: String::new(),
                            ruby: String::new(),
                            color_index: cur_color,
                            font_size_idx: cur_size,
                            pause_ms: 0,
                        });
                    } else if !res.has_d_tag && !res.auto_advance_on_end {
                        res.no_wait = true;
                    }
                    i += 2;
                    continue;
                }
                b'd' => {
                    flush_text(&mut res.tokens, &mut buf, cur_color, cur_size);
                    res.has_d_tag = true;
                    res.tokens.push(MsgToken {
                        kind: MsgTokenKind::InstantOn,
                        text: String::new(),
                        ruby: String::new(),
                        color_index: cur_color,
                        font_size_idx: cur_size,
                        pause_ms: 0,
                    });
                    i += 2;
                    continue;
                }
                b'p' => {
                    flush_text(&mut res.tokens, &mut buf, cur_color, cur_size);
                    res.tokens.push(MsgToken {
                        kind: MsgTokenKind::PageBreak,
                        text: String::new(),
                        ruby: String::new(),
                        color_index: cur_color,
                        font_size_idx: cur_size,
                        pause_ms: 0,
                    });
                    i += 2;
                    continue;
                }
                b'e' => {
                    // Native CMessageWindow @e (0x6cf3f0): wait until typing & voice finish, then
                    // auto-advance immediately without click wait (used before AddMessage or rapid lines).
                    res.auto_advance_on_end = true;
                    i += 2;
                    continue;
                }
                b'a' => {
                    // Native CMessageWindow @a (0x6cf390): 2-byte auto-advance tag (waits for typing +
                    // voice + auto delay, or advances early on click). Never consumes following digits.
                    res.auto_advance_auto = true;
                    i += 2;
                    continue;
                }
                b'b' => {
                    let num_end = scan_digits(bytes, i + 2, 2);
                    flush_text(&mut res.tokens, &mut buf, cur_color, cur_size);
                    let flag = if num_end > i + 2 {
                        msg[i + 2..num_end].parse::<i32>().unwrap_or(1)
                    } else {
                        -1
                    };
                    res.tokens.push(MsgToken {
                        kind: MsgTokenKind::BoldToggle,
                        text: String::new(),
                        ruby: String::new(),
                        color_index: cur_color,
                        font_size_idx: cur_size,
                        pause_ms: flag,
                    });
                    i = num_end;
                    continue;
                }
                b'f' | b'g' | b'l' | b'q' => {
                    i = scan_digits(bytes, i + 2, 4);
                    continue;
                }
                b'i' | b'I' => {
                    let num_end = scan_digits(bytes, i + 2, 3);
                    if num_end > i + 2 {
                        flush_text(&mut res.tokens, &mut buf, cur_color, cur_size);
                        let c_val = msg[i + 2..num_end].parse::<i32>().unwrap_or(0);
                        cur_color = if c_val == 0 { -1 } else { c_val };
                        i = num_end;
                        continue;
                    }
                }
                b'h' | b'H' => {
                    let mut j = i + 2;
                    while j < len
                        && (bytes[j].is_ascii_uppercase()
                            || bytes[j].is_ascii_digit()
                            || bytes[j] == b'_')
                    {
                        j += 1;
                    }
                    if j > i + 2 {
                        flush_text(&mut res.tokens, &mut buf, cur_color, cur_size);
                        res.tokens.push(MsgToken {
                            kind: MsgTokenKind::StandExpr,
                            text: msg[i + 2..j].to_owned(),
                            ruby: String::new(),
                            color_index: cur_color,
                            font_size_idx: cur_size,
                            pause_ms: 0,
                        });
                    }
                    i = j;
                    continue;
                }
                b'@' => {
                    buf.push('@');
                    res.text.push('@');
                    i += 2;
                    continue;
                }
                _ => {}
            }
        }
        let ch = msg[i..].chars().next().unwrap();
        buf.push(ch);
        res.text.push(ch);
        i += ch.len_utf8();
    }
    flush_text(&mut res.tokens, &mut buf, cur_color, cur_size);

    res.total_chars = res.tokens.iter().map(MsgToken::char_count).sum();
}

pub fn clean_inline(s: &str) -> String {
    let empty: [String; 3] = Default::default();
    clean_inline_with_names(s, &empty, &[false; 3])
}

pub fn clean_inline_with_names(
    s: &str,
    player_names: &[String; 3],
    changed: &[bool; 3],
) -> String {
    if s.is_empty() {
        return String::new();
    }
    let tmp = replace_name_macros_with_names(s, player_names, changed);
    let (tmp, _) = extract_and_strip_voice_tags(&tmp);
    let mut out = String::with_capacity(tmp.len());
    let bytes = tmp.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    while i < len {
        if bytes[i] == b'@' && i + 1 < len {
            match bytes[i + 1] {
                b'n' => {
                    out.push('\n');
                    i += 2;
                    continue;
                }
                b'r' => {
                    if let Some(rel1) = tmp[i + 2..].find('@') {
                        let sep1 = i + 2 + rel1;
                        if let Some(rel2) = tmp[sep1 + 1..].find('@') {
                            let sep2 = sep1 + 1 + rel2;
                            out.push_str(&tmp[i + 2..sep1]);
                            i = sep2 + 1;
                            continue;
                        }
                    }
                }
                b'k' | b'd' | b'p' | b'e' | b'a' | b'l' => {
                    i += 2;
                    continue;
                }
                b't' | b's' | b'c' | b'w' | b'f' | b'g' | b'b' | b'm' | b'o' | b'q' => {
                    i = scan_digits(bytes, i + 2, 4);
                    continue;
                }
                b'i' | b'I' => {
                    let num_end = scan_digits(bytes, i + 2, 3);
                    if num_end > i + 2 {
                        i = num_end;
                        continue;
                    }
                }
                b'h' | b'H' => {
                    let mut j = i + 2;
                    while j < len
                        && (bytes[j].is_ascii_uppercase()
                            || bytes[j].is_ascii_digit()
                            || bytes[j] == b'_')
                    {
                        j += 1;
                    }
                    i = j;
                    continue;
                }
                b'@' => {
                    out.push('@');
                    i += 2;
                    continue;
                }
                _ => {}
            }
        }
        let ch = tmp[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

pub fn is_opening_quote(ch: char) -> bool {
    matches!(ch, '「' | '『' | '（' | '“' | '"' | '(')
}

pub fn is_kinsoku_head_prohibited(ch: char) -> bool {
    matches!(
        ch,
        '、' | '。'
            | '，'
            | '．'
            | '・'
            | '：'
            | '；'
            | '？'
            | '！'
            | '」'
            | '』'
            | '）'
            | '】'
            | '”'
            | 'っ'
            | 'ゃ'
            | 'ゅ'
            | 'ょ'
            | 'ッ'
            | 'ャ'
            | 'ュ'
            | 'ョ'
            | 'ー'
            | '…'
            | '.'
            | ','
            | '!'
            | '?'
            | '"'
            | '\''
            | ')'
            | ']'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_k_tag_trailing_vs_midline_and_lime_dummy() {
        // Trailing @k defers wait to explicit WaitMessage() so post-SetMessage emoji/stand actions run first
        let trailing = format_message("ヒナタ", "「双子の勘で」@k");
        assert!(trailing.no_wait);
        assert!(!trailing.tokens.iter().any(|t| t.kind == MsgTokenKind::WaitClick));

        // Mid-line @k emits inline WaitClick and keeps normal end-of-message wait
        let mid = format_message("ヒナタ", "「前半」@k「後半」");
        assert!(!mid.no_wait);
        assert!(mid.tokens.iter().any(|t| t.kind == MsgTokenKind::WaitClick));

        // Backlog-only LIME dummy `@d...@k` sets has_d_tag and preserves click wait (`!no_wait`)
        let lime = format_message("結衣", "@dテストメッセージ@k");
        assert!(lime.has_d_tag);
        assert!(!lime.no_wait);

        // `@e` waits for typing to finish then auto-advances (NOT frame-0 skip)
        let auto_e = format_message("", "彼女を笑わせたこと、@e");
        assert!(!auto_e.no_wait);
        assert!(auto_e.auto_advance_on_end);

        // `@m00@a` sets speed override=0 and auto_advance_auto without eating digits after @a
        let aq = format_message("", "@m00@a2026年の記憶");
        assert_eq!(aq.text_speed_override, Some(0));
        assert!(aq.auto_advance_auto);
        assert_eq!(aq.text, "2026年の記憶");

        // Incremental AddMessage preserves original voice and appends only new tokens
        let mut msg = format_message("芹香", "@v09012007「樹君？　@k");
        let empty = [String::new(), String::new(), String::new()];
        let new_v = append_message_segment(&mut msg, "@t0127名前呼びって！？@k", &empty, &[false; 3]);
        assert_eq!(new_v, None);
        assert_eq!(msg.voice_id, "09012007");
        assert_eq!(msg.text, "「樹君？　名前呼びって！？");
    }
}

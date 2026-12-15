//! Subtitle parsing and serialisation: SubRip (SRT), WebVTT (VTT), SubStation Alpha
//! (ASS) and SubStation (SSA).
//!
//! Every format is parsed into the same cue list, so any supported subtitle file can be
//! converted to any other. Formatting that only exists in one format (WebVTT cue
//! settings, ASS styles and effects) is kept when the target supports it and dropped
//! otherwise.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubtitleFormat {
    Srt,
    Vtt,
    Ass,
    Ssa,
}

impl SubtitleFormat {
    pub fn from_extension(extension: &str) -> Option<Self> {
        match extension.trim_start_matches('.').to_ascii_lowercase().as_str() {
            "srt" => Some(Self::Srt),
            "vtt" => Some(Self::Vtt),
            "ass" => Some(Self::Ass),
            "ssa" => Some(Self::Ssa),
            _ => None,
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Srt => "srt",
            Self::Vtt => "vtt",
            Self::Ass => "ass",
            Self::Ssa => "ssa",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Srt => "SubRip",
            Self::Vtt => "WebVTT",
            Self::Ass => "SubStation Alpha",
            Self::Ssa => "SubStation",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Cue {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    /// WebVTT cue settings (kept when the target is WebVTT).
    pub settings: Option<String>,
    pub layer: i32,
    pub style: String,
    pub name: String,
    pub margin_l: i32,
    pub margin_r: i32,
    pub margin_v: i32,
    pub effect: String,
}

impl Cue {
    fn new(start_ms: u64, end_ms: u64, text: String) -> Self {
        Self {
            start_ms,
            end_ms,
            text,
            settings: None,
            layer: 0,
            style: "Default".into(),
            name: String::new(),
            margin_l: 0,
            margin_r: 0,
            margin_v: 0,
            effect: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct SubtitleDocument {
    pub cues: Vec<Cue>,
    /// WebVTT header blocks, or the ASS/SSA sections before `[Events]`.
    pub header: Vec<String>,
    /// True when the text was read from ASS/SSA, where `{...}` is override markup.
    pub from_ass: bool,
}

fn two(value: u64) -> String {
    format!("{value:02}")
}

/// Parses a timestamp in SRT, WebVTT or ASS form and returns milliseconds.
pub fn parse_timestamp(value: &str, format: SubtitleFormat) -> Option<u64> {
    let value = value.trim();
    let (clock, fraction) = match value.split_once([',', '.']) {
        Some((clock, fraction)) => (clock, fraction),
        None => (value, ""),
    };
    let parts: Vec<&str> = clock.split(':').collect();
    let (hours, minutes, seconds) = match parts.as_slice() {
        [h, m, s] => (h.parse::<u64>().ok()?, m.parse::<u64>().ok()?, s.parse::<u64>().ok()?),
        [m, s] if format == SubtitleFormat::Vtt => (0, m.parse::<u64>().ok()?, s.parse::<u64>().ok()?),
        _ => return None,
    };
    if minutes > 59 || seconds > 59 {
        return None;
    }
    let millis = if fraction.is_empty() {
        0
    } else if format == SubtitleFormat::Ass || format == SubtitleFormat::Ssa {
        // Centiseconds.
        let digits: String = fraction.chars().filter(char::is_ascii_digit).take(2).collect();
        digits.parse::<u64>().ok()? * 10
    } else {
        let mut digits: String = fraction.chars().filter(char::is_ascii_digit).take(3).collect();
        while digits.len() < 3 {
            digits.push('0');
        }
        digits.parse::<u64>().ok()?
    };
    Some(((hours * 3600 + minutes * 60 + seconds) * 1000) + millis)
}

pub fn format_timestamp(ms: u64, format: SubtitleFormat) -> String {
    let total_seconds = ms / 1000;
    let millis = ms % 1000;
    let (hours, minutes, seconds) = (total_seconds / 3600, (total_seconds % 3600) / 60, total_seconds % 60);
    match format {
        SubtitleFormat::Srt => format!("{}:{}:{},{:03}", two(hours), two(minutes), two(seconds), millis),
        SubtitleFormat::Vtt => format!("{}:{}:{}.{:03}", two(hours), two(minutes), two(seconds), millis),
        SubtitleFormat::Ass | SubtitleFormat::Ssa => format!("{}:{}:{}.{:02}", hours, two(minutes), two(seconds), millis / 10),
    }
}

fn parse_time_line(line: &str, format: SubtitleFormat) -> Option<(u64, u64, Option<String>)> {
    let (start, rest) = line.split_once("-->")?;
    let mut tokens = rest.split_whitespace();
    let end = tokens.next()?;
    let settings: Vec<&str> = tokens.collect();
    Some((
        parse_timestamp(start.trim(), format)?,
        parse_timestamp(end.trim(), format)?,
        (!settings.is_empty()).then(|| settings.join(" ")),
    ))
}

fn split_blocks(text: &str) -> Vec<Vec<&str>> {
    let mut blocks = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    for line in text.lines() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.trim().is_empty() {
            if !current.is_empty() {
                blocks.push(std::mem::take(&mut current));
            }
        } else {
            current.push(line);
        }
    }
    if !current.is_empty() {
        blocks.push(current);
    }
    blocks
}

fn parse_srt(text: &str) -> Result<SubtitleDocument, String> {
    let mut cues = Vec::new();
    for block in split_blocks(text) {
        let mut lines = block.iter().copied();
        let Some(first) = lines.next() else { continue };
        let time_line = if first.contains("-->") {
            first
        } else {
            match lines.next() {
                Some(second) if second.contains("-->") => second,
                _ => continue,
            }
        };
        let Some((start_ms, end_ms, settings)) = parse_time_line(time_line, SubtitleFormat::Srt) else {
            continue;
        };
        let mut cue = Cue::new(start_ms, end_ms, lines.collect::<Vec<_>>().join("\n"));
        cue.settings = settings;
        cues.push(cue);
    }
    if cues.is_empty() && !text.trim().is_empty() {
        return Err("No subtitle cues were found. Is this a valid SubRip file?".into());
    }
    Ok(SubtitleDocument {
        cues,
        header: Vec::new(),
        from_ass: false,
    })
}

fn parse_vtt(text: &str) -> Result<SubtitleDocument, String> {
    let blocks = split_blocks(text);
    let mut cues = Vec::new();
    let mut header = Vec::new();
    for (index, block) in blocks.iter().enumerate() {
        let first = block.first().copied().unwrap_or("");
        if index == 0 {
            if !first.starts_with("WEBVTT") {
                return Err("This is not a WebVTT file (it must start with “WEBVTT”).".into());
            }
            header.push(first.to_string());
            continue;
        }
        let upper = first.trim_start().to_ascii_uppercase();
        if upper.starts_with("NOTE") || upper.starts_with("STYLE") || upper.starts_with("REGION") {
            header.push(block.join("\n"));
            continue;
        }
        let mut lines = block.iter().copied();
        let Some(first_line) = lines.next() else { continue };
        let time_line = if first_line.contains("-->") {
            first_line
        } else {
            match lines.next() {
                Some(second) if second.contains("-->") => second,
                _ => continue,
            }
        };
        let Some((start_ms, end_ms, settings)) = parse_time_line(time_line, SubtitleFormat::Vtt) else {
            continue;
        };
        let mut cue = Cue::new(start_ms, end_ms, lines.collect::<Vec<_>>().join("\n"));
        cue.settings = settings;
        cues.push(cue);
    }
    Ok(SubtitleDocument {
        cues,
        header,
        from_ass: false,
    })
}

fn parse_ass(text: &str) -> Result<SubtitleDocument, String> {
    let mut header = Vec::new();
    let mut cues = Vec::new();
    let mut in_events = false;
    let mut fields: Vec<String> = Vec::new();
    for raw in text.lines() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_events = trimmed.eq_ignore_ascii_case("[events]");
            if !in_events {
                header.push(line.to_string());
            }
            continue;
        }
        if !in_events {
            if !trimmed.is_empty() {
                header.push(line.to_string());
            }
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("Format:") {
            fields = rest.split(',').map(|field| field.trim().to_ascii_lowercase()).collect();
            continue;
        }
        let Some(rest) = trimmed.strip_prefix("Dialogue:") else { continue };
        let count = fields.len().max(10);
        let parts: Vec<&str> = rest.splitn(count, ',').collect();
        if parts.len() < count {
            continue;
        }
        let get = |name: &str, default: &str| -> String {
            fields
                .iter()
                .position(|field| field == name)
                .and_then(|index| parts.get(index))
                .map(|value| value.trim().to_string())
                .unwrap_or_else(|| default.to_string())
        };
        let number = |name: &str| get(name, "0").parse::<i32>().unwrap_or(0);
        let Some(start_ms) = parse_timestamp(&get("start", ""), SubtitleFormat::Ass) else { continue };
        let Some(end_ms) = parse_timestamp(&get("end", ""), SubtitleFormat::Ass) else { continue };
        let mut cue = Cue::new(start_ms, end_ms, get("text", "").replace("\\N", "\n").replace("\\n", "\n").replace("\\h", " "));
        cue.layer = number("layer");
        cue.style = get("style", "Default");
        cue.name = get("name", "");
        cue.margin_l = number("marginl");
        cue.margin_r = number("marginr");
        cue.margin_v = number("marginv");
        cue.effect = get("effect", "");
        cues.push(cue);
    }
    if cues.is_empty() && !text.contains("[Events]") && !text.contains("[events]") {
        return Err("No [Events] section was found. Is this a valid ASS/SSA file?".into());
    }
    Ok(SubtitleDocument {
        cues,
        header,
        from_ass: true,
    })
}

/// Removes inline markup that SubRip does not understand (WebVTT classes, timestamps, voices).
fn simplify_markup(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '<' {
            out.push(ch);
            continue;
        }
        let mut tag = String::new();
        for next in chars.by_ref() {
            if next == '>' {
                break;
            }
            tag.push(next);
        }
        let name: String = tag.trim_start_matches('/').chars().take_while(|c| c.is_ascii_alphabetic()).collect::<String>().to_ascii_lowercase();
        if matches!(name.as_str(), "b" | "i" | "u") {
            out.push('<');
            out.push_str(&tag);
            out.push('>');
        }
    }
    out
}

/// Removes ASS/SSA override blocks (`{...}`), leaving the visible text.
fn strip_override_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        match rest[open..].find('}') {
            Some(close) => rest = &rest[open + close + 1..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// Override tags SubStation (SSA v4) does not support.
fn filter_ssa_tags(text: &str) -> String {
    const UNSUPPORTED: &[&str] = &[
        "blur", "be", "iclip", "fscx", "fscy", "frx", "fry", "frz", "fax", "fay", "xbord", "ybord", "xshad", "yshad", "fsp", "bord", "shad",
    ];
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let Some(close) = rest[open..].find('}') else {
            out.push_str(&rest[open..]);
            return out;
        };
        let block = &rest[open + 1..open + close];
        let mut kept = String::new();
        for tag in block.split('\\').skip(1) {
            let name: String = tag.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
            if name.is_empty() || UNSUPPORTED.contains(&name.to_ascii_lowercase().as_str()) {
                continue;
            }
            // SSA only knows bold on/off.
            if name == "b" && tag[1..].parse::<i32>().is_ok_and(|weight| weight > 1) {
                kept.push_str("\\b1");
                continue;
            }
            kept.push('\\');
            kept.push_str(tag);
        }
        if !kept.is_empty() {
            out.push('{');
            out.push_str(&kept);
            out.push('}');
        }
        rest = &rest[open + close + 1..];
    }
    out.push_str(rest);
    out
}

const DEFAULT_ASS_HEADER: &str = "[Script Info]\nScriptType: v4.00+\nPlayResX: 384\nPlayResY: 288\nWrapStyle: 0\nScaledBorderAndShadow: yes\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,1,1,2,10,10,10,1\n";

const EVENTS_FORMAT: &str = "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text";

fn header_for_ass(doc: &SubtitleDocument, ssa: bool) -> String {
    let mut header = if doc.header.is_empty() {
        DEFAULT_ASS_HEADER.to_string()
    } else {
        let mut text = doc.header.join("\n");
        if !text.ends_with('\n') {
            text.push('\n');
        }
        text
    };
    if ssa {
        header = header
            .lines()
            .filter(|line| {
                let lower = line.trim().to_ascii_lowercase();
                !lower.starts_with("scaledborderandshadow") && !lower.starts_with("ycbcr matrix")
            })
            .map(|line| {
                let trimmed = line.trim();
                if trimmed.eq_ignore_ascii_case("ScriptType: v4.00+") {
                    "ScriptType: v4.00".to_string()
                } else if trimmed.eq_ignore_ascii_case("[V4+ Styles]") {
                    "[V4 Styles]".to_string()
                } else if trimmed.starts_with("Format:") && trimmed.contains("OutlineColour") {
                    line.replace("OutlineColour", "TertiaryColour")
                } else {
                    line.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        header.push('\n');
    } else {
        header = header
            .lines()
            .map(|line| {
                let trimmed = line.trim();
                if trimmed.eq_ignore_ascii_case("ScriptType: v4.00") {
                    "ScriptType: v4.00+".to_string()
                } else if trimmed.eq_ignore_ascii_case("[V4 Styles]") {
                    "[V4+ Styles]".to_string()
                } else if trimmed.starts_with("Format:") && trimmed.contains("TertiaryColour") {
                    line.replace("TertiaryColour", "OutlineColour")
                } else {
                    line.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        header.push('\n');
    }
    header
}

fn write_ass(doc: &SubtitleDocument, ssa: bool) -> String {
    let format = if ssa { SubtitleFormat::Ssa } else { SubtitleFormat::Ass };
    let mut out = header_for_ass(doc, ssa);
    out.push_str("\n[Events]\n");
    out.push_str(EVENTS_FORMAT);
    out.push('\n');
    for cue in &doc.cues {
        // Braces in plain SubRip/WebVTT text would be read as override markup, so they
        // are replaced; text that came from ASS/SSA keeps its own markup.
        let mut text = if doc.from_ass {
            cue.text.replace('\n', "\\N")
        } else {
            cue.text.replace('\n', "\\N").replace('{', "[").replace('}', "]")
        };
        if ssa {
            text = filter_ssa_tags(&text);
        }
        out.push_str(&format!(
            "Dialogue: {},{},{},{},{},{},{},{},{},{}\n",
            cue.layer,
            format_timestamp(cue.start_ms, format),
            format_timestamp(cue.end_ms, format),
            if cue.style.is_empty() { "Default" } else { &cue.style },
            cue.name,
            cue.margin_l,
            cue.margin_r,
            cue.margin_v,
            cue.effect,
            text
        ));
    }
    out
}

fn write_srt(doc: &SubtitleDocument) -> String {
    let mut out = String::new();
    for (index, cue) in doc.cues.iter().enumerate() {
        out.push_str(&format!("{}\n", index + 1));
        out.push_str(&format!(
            "{} --> {}\n",
            format_timestamp(cue.start_ms, SubtitleFormat::Srt),
            format_timestamp(cue.end_ms, SubtitleFormat::Srt)
        ));
        let text = if doc.from_ass { strip_override_tags(&cue.text) } else { cue.text.clone() };
        out.push_str(&simplify_markup(&text));
        out.push_str("\n\n");
    }
    out
}

fn write_vtt(doc: &SubtitleDocument) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for block in &doc.header {
        if block.starts_with("WEBVTT") {
            continue;
        }
        out.push_str(block);
        out.push_str("\n\n");
    }
    for cue in &doc.cues {
        out.push_str(&format!(
            "{} --> {}{}\n",
            format_timestamp(cue.start_ms, SubtitleFormat::Vtt),
            format_timestamp(cue.end_ms, SubtitleFormat::Vtt),
            cue.settings.as_deref().map(|settings| format!(" {settings}")).unwrap_or_default()
        ));
        let text = if doc.from_ass { strip_override_tags(&cue.text) } else { cue.text.clone() };
        out.push_str(&text);
        out.push_str("\n\n");
    }
    out
}

/// Parses subtitle text in the given format.
pub fn parse(text: &str, format: SubtitleFormat) -> Result<SubtitleDocument, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    match format {
        SubtitleFormat::Srt => parse_srt(text),
        SubtitleFormat::Vtt => parse_vtt(text),
        SubtitleFormat::Ass | SubtitleFormat::Ssa => parse_ass(text),
    }
}

pub fn write(doc: &SubtitleDocument, format: SubtitleFormat) -> String {
    match format {
        SubtitleFormat::Srt => write_srt(doc),
        SubtitleFormat::Vtt => write_vtt(doc),
        SubtitleFormat::Ass => write_ass(doc, false),
        SubtitleFormat::Ssa => write_ass(doc, true),
    }
}

pub fn convert(text: &str, from: SubtitleFormat, to: SubtitleFormat) -> Result<String, String> {
    Ok(write(&parse(text, from)?, to))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRT: &str = "1\n00:00:01,000 --> 00:00:03,500\nHello, <b>world</b>!\nSecond line\n\n2\n00:01:05,250 --> 00:01:06,750\nLater\n";

    const VTT: &str = "WEBVTT\nKind: captions\n\nNOTE This is a comment\n\nintro\n00:00:01.000 --> 00:00:03.500 align:start position:10%\nHello, <c.yellow>world</c>!\nSecond line\n\n00:01:05.250 --> 00:01:06.750\nLater\n";

    const ASS: &str = "[Script Info]\nScriptType: v4.00+\nPlayResX: 384\nPlayResY: 288\nScaledBorderAndShadow: yes\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,1,1,2,10,10,10,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:03.50,Default,,0,0,0,,{\\blur3\\b1}Hello, world!\\NSecond line\nDialogue: 1,0:01:05.25,0:01:06.75,Alt,Speaker,10,10,10,Scroll,Later, with comma\n";

    #[test]
    fn parses_srt() {
        let doc = parse(SRT, SubtitleFormat::Srt).unwrap();
        assert_eq!(doc.cues.len(), 2);
        assert_eq!(doc.cues[0].start_ms, 1000);
        assert_eq!(doc.cues[0].end_ms, 3500);
        assert_eq!(doc.cues[0].text, "Hello, <b>world</b>!\nSecond line");
        assert_eq!(doc.cues[1].start_ms, 65_250);
        assert_eq!(doc.cues[1].end_ms, 66_750);
    }

    #[test]
    fn parses_vtt_with_ids_settings_and_notes() {
        let doc = parse(VTT, SubtitleFormat::Vtt).unwrap();
        assert_eq!(doc.cues.len(), 2);
        assert_eq!(doc.cues[0].settings.as_deref(), Some("align:start position:10%"));
        assert_eq!(doc.cues[0].text, "Hello, <c.yellow>world</c>!\nSecond line");
        assert!(doc.header.iter().any(|block| block.starts_with("NOTE")));
        assert!(parse("1\n00:00:01,000 --> 00:00:02,000\nx", SubtitleFormat::Vtt).is_err());
    }

    #[test]
    fn parses_ass_including_text_with_commas() {
        let doc = parse(ASS, SubtitleFormat::Ass).unwrap();
        assert_eq!(doc.cues.len(), 2);
        assert_eq!(doc.cues[0].start_ms, 1000);
        assert_eq!(doc.cues[0].end_ms, 3500);
        assert_eq!(doc.cues[0].text, "{\\blur3\\b1}Hello, world!\nSecond line");
        assert_eq!(doc.cues[1].style, "Alt");
        assert_eq!(doc.cues[1].name, "Speaker");
        assert_eq!(doc.cues[1].layer, 1);
        assert_eq!(doc.cues[1].effect, "Scroll");
        assert_eq!(doc.cues[1].text, "Later, with comma");
    }

    #[test]
    fn timestamps_round_trip() {
        for format in [SubtitleFormat::Srt, SubtitleFormat::Vtt, SubtitleFormat::Ass] {
            let ms = 3_723_456;
            let text = format_timestamp(ms, format);
            let parsed = parse_timestamp(&text, format).unwrap();
            // ASS has centisecond precision.
            let expected = if format == SubtitleFormat::Ass { ms / 10 * 10 } else { ms };
            assert_eq!(parsed, expected, "{text}");
        }
        assert_eq!(parse_timestamp("00:01:02.500", SubtitleFormat::Vtt), Some(62_500));
        assert_eq!(parse_timestamp("01:02.500", SubtitleFormat::Vtt), Some(62_500));
        assert_eq!(parse_timestamp("1:02:03.45", SubtitleFormat::Ass), Some(3_723_450));
        assert_eq!(parse_timestamp("nonsense", SubtitleFormat::Srt), None);
    }

    #[test]
    fn srt_to_vtt_and_back_keeps_text_and_timing() {
        let vtt = convert(SRT, SubtitleFormat::Srt, SubtitleFormat::Vtt).unwrap();
        assert!(vtt.starts_with("WEBVTT"));
        assert!(vtt.contains("00:00:01.000 --> 00:00:03.500"));
        let back = convert(&vtt, SubtitleFormat::Vtt, SubtitleFormat::Srt).unwrap();
        assert!(back.contains("00:00:01,000 --> 00:00:03,500"));
        assert!(back.contains("Hello, <b>world</b>!"));
        assert!(!back.contains("<c.yellow>"), "WebVTT classes are dropped for SubRip");
    }

    #[test]
    fn vtt_to_srt_drops_cue_settings_and_notes() {
        let srt = convert(VTT, SubtitleFormat::Vtt, SubtitleFormat::Srt).unwrap();
        assert!(!srt.contains("align:start"));
        assert!(!srt.contains("NOTE"));
        assert!(srt.contains("Hello, world!"));
    }

    #[test]
    fn srt_to_ass_creates_a_default_style() {
        let ass = convert(SRT, SubtitleFormat::Srt, SubtitleFormat::Ass).unwrap();
        assert!(ass.contains("[Script Info]"));
        assert!(ass.contains("ScriptType: v4.00+"));
        assert!(ass.contains("[V4+ Styles]"));
        assert!(ass.contains("Style: Default,"));
        assert!(ass.contains("Dialogue: 0,0:00:01.00,0:00:03.50,Default,,0,0,0,,Hello, <b>world</b>!\\NSecond line"));
    }

    #[test]
    fn ass_to_ssa_downgrades_the_header_and_tags() {
        let ssa = convert(ASS, SubtitleFormat::Ass, SubtitleFormat::Ssa).unwrap();
        assert!(ssa.contains("ScriptType: v4.00\n"));
        assert!(!ssa.contains("v4.00+"));
        assert!(ssa.contains("[V4 Styles]"));
        assert!(ssa.contains("TertiaryColour"));
        assert!(!ssa.contains("ScaledBorderAndShadow"));
        assert!(!ssa.contains("\\blur3"), "unsupported override tags are removed");
        assert!(ssa.contains("\\b1"));
        assert!(ssa.contains("Later, with comma"));
        // And back to ASS.
        let ass = convert(&ssa, SubtitleFormat::Ssa, SubtitleFormat::Ass).unwrap();
        assert!(ass.contains("ScriptType: v4.00+"));
        assert!(ass.contains("[V4+ Styles]"));
        assert!(ass.contains("OutlineColour"));
    }

    #[test]
    fn ass_to_srt_keeps_plain_text_only() {
        let srt = convert(ASS, SubtitleFormat::Ass, SubtitleFormat::Srt).unwrap();
        assert!(srt.contains("Hello, world!\nSecond line"));
        assert!(!srt.contains("blur"));
        assert!(srt.contains("Later, with comma"));
    }

    #[test]
    fn empty_and_invalid_input() {
        assert!(parse("", SubtitleFormat::Srt).unwrap().cues.is_empty());
        assert!(parse("just some text", SubtitleFormat::Srt).is_err());
        assert!(parse("just some text", SubtitleFormat::Ass).is_err());
        assert_eq!(write(&SubtitleDocument::default(), SubtitleFormat::Srt), "");
    }
}

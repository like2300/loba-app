//! Lecture des sous-titres SRT, VTT et ASS/SSA.

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cue {
    pub start: f64,
    pub end: f64,
    pub text: String,
    /// Nom donné par le fichier ASS, s'il existe.
    pub speaker: Option<String>,
}

pub fn load(path: &Path) -> Result<Vec<Cue>> {
    let bytes = std::fs::read(path)
        .with_context(|| format!("Impossible de lire {}", path.display()))?;
    let cues = parse(&decode(&bytes));
    if cues.is_empty() {
        bail!("Ce fichier ne contient aucune réplique lisible. Loba accepte SRT, VTT, ASS et SSA.");
    }
    Ok(cues)
}

/// UTF-8, UTF-16 avec marque, ou Windows-1252 (fréquent dans les vieux SRT français).
pub fn decode(bytes: &[u8]) -> String {
    if let Some((encoding, _)) = encoding_rs::Encoding::for_bom(bytes) {
        return encoding.decode(bytes).0.into_owned();
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => encoding_rs::WINDOWS_1252.decode(bytes).0.into_owned(),
    }
}

pub fn parse(text: &str) -> Vec<Cue> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut cues =
        if text.contains("[Events]") { parse_ass(&text) } else { parse_srt(&text) };
    cues.retain(|c| c.end > c.start && c.text.chars().any(char::is_alphanumeric));
    cues.sort_by(|a, b| a.start.total_cmp(&b.start));
    // Les fichiers ASS répètent parfois une ligne sur plusieurs calques.
    cues.dedup_by(|b, a| a.text == b.text && (a.start - b.start).abs() < 0.05);
    cues
}

/// Accepte `h:mm:ss,mmm`, `h:mm:ss.cc` et `mm:ss.mmm`.
fn timestamp(s: &str) -> Option<f64> {
    s.trim().replace(',', ".").split(':').try_fold(0.0, |total, part| {
        part.trim().parse::<f64>().ok().map(|v| total * 60.0 + v)
    })
}

fn parse_srt(text: &str) -> Vec<Cue> {
    let mut cues = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        let Some((from, to)) = line.split_once("-->") else { continue };
        let to = to.split_whitespace().next().unwrap_or("");
        let (Some(start), Some(end)) = (timestamp(from), timestamp(to)) else { continue };
        let mut body = Vec::new();
        while let Some(next) = lines.peek() {
            if next.trim().is_empty() || next.contains("-->") {
                break;
            }
            body.push(strip_markup(lines.next().unwrap_or_default()));
        }
        // Sans ligne vide, le numéro du bloc suivant termine ce bloc.
        if lines.peek().is_some_and(|l| l.contains("-->"))
            && body.last().is_some_and(|l| l.trim().parse::<u32>().is_ok())
        {
            body.pop();
        }
        push_lines(&mut cues, start, end, &body, None);
    }
    cues
}

fn parse_ass(text: &str) -> Vec<Cue> {
    let mut cues = Vec::new();
    let mut in_events = false;
    let mut fields: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_events = line.eq_ignore_ascii_case("[Events]");
        } else if in_events && let Some(format) = line.strip_prefix("Format:") {
            fields = format.split(',').map(|f| f.trim().to_lowercase()).collect();
        } else if in_events && let Some(event) = line.strip_prefix("Dialogue:") {
            // Le texte est toujours le dernier champ et peut contenir des virgules.
            let values: Vec<&str> = event.splitn(fields.len().max(1), ',').collect();
            let get = |name: &str| {
                let i = fields.iter().position(|f| f == name)?;
                values.get(i).map(|v| v.trim())
            };
            let (Some(start), Some(end), Some(raw)) = (
                get("start").and_then(timestamp),
                get("end").and_then(timestamp),
                get("text"),
            ) else {
                continue;
            };
            if is_not_dialogue(get("style").unwrap_or(""), get("effect").unwrap_or(""), raw) {
                continue;
            }
            let speaker = get("name")
                .or_else(|| get("actor"))
                .filter(|n| !n.is_empty())
                .map(str::to_string);
            let clean = strip_ass_tags(raw);
            let body: Vec<String> =
                clean.replace("\\n", "\\N").split("\\N").map(strip_markup).collect();
            push_lines(&mut cues, start, end, &body, speaker);
        }
    }
    cues
}

/// Panneaux, génériques et karaoké : on ne les lit pas à voix haute.
fn is_not_dialogue(style: &str, effect: &str, text: &str) -> bool {
    const WORDS: [&str; 16] = [
        "sign", "panneau", "title", "titre", "song", "chanson", "lyrics", "paroles", "kara",
        "romaji", "kanji", "note", "credit", "staff", "generique", "générique",
    ];
    let style = style.to_lowercase();
    let is_theme = style
        .split(|c: char| !c.is_alphabetic())
        .any(|w| matches!(w, "op" | "ed" | "opening" | "ending" | "ts"));
    is_theme
        || WORDS.iter().any(|w| style.contains(w))
        || effect.to_lowercase().contains("karaoke")
        || ["\\pos(", "\\move(", "\\k", "\\p1", "\\p2", "\\p4"].iter().any(|t| text.contains(t))
}

fn strip_ass_tags(s: &str) -> String {
    let mut depth = 0u32;
    s.chars()
        .filter(|c| match c {
            '{' => {
                depth += 1;
                false
            }
            '}' if depth > 0 => {
                depth -= 1;
                false
            }
            _ => depth == 0,
        })
        .collect::<String>()
        .replace("\\h", " ")
}

/// Retire les balises HTML et les indications sonores comme `[musique]`.
fn strip_markup(s: &str) -> String {
    let s = strip_ass_tags(s);
    let mut out = String::new();
    let mut rest = s.as_str();
    while let Some(c) = rest.chars().next() {
        let close = match c {
            // « <3 » n'est pas une balise.
            '<' if rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/') => '>',
            '[' => ']',
            _ => '\0',
        };
        if close != '\0' && let Some(end) = rest.find(close) {
            rest = &rest[end + 1..];
        } else {
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    let out = out.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&nbsp;", " ");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Ajoute une réplique, ou deux quand le bloc est un dialogue à tirets.
fn push_lines(cues: &mut Vec<Cue>, start: f64, end: f64, lines: &[String], speaker: Option<String>) {
    let lines: Vec<&str> = lines.iter().map(|l| l.trim()).filter(|l| !l.is_empty()).collect();
    if lines.iter().any(|l| l.contains(['♪', '♫'])) {
        return;
    }
    let dash = |l: &str| l.starts_with(['-', '–', '—']);
    let undash = |l: &str| l.trim_start_matches(['-', '–', '—', ' ']).to_string();
    let dialogue = lines.len() > 1 && lines.iter().filter(|l| dash(l)).count() > 1;

    let mut parts: Vec<String> = Vec::new();
    for line in &lines {
        match parts.last_mut() {
            Some(last) if !(dialogue && dash(line)) => {
                last.push(' ');
                last.push_str(line);
            }
            _ => parts.push(undash(line)),
        }
    }
    let total: usize = parts.iter().map(|p| p.chars().count()).sum();
    let mut at = start;
    for text in parts {
        let share = text.chars().count() as f64 / total.max(1) as f64;
        let next = at + (end - start) * share;
        cues.push(Cue { start: at, end: next, text, speaker: speaker.clone() });
        at = next;
    }
}

/// Reconnaît le français à ses petits mots. L'étiquette d'une piste est souvent fausse ou absente.
pub fn is_french(cues: &[Cue]) -> bool {
    const WORDS: [&str; 24] = [
        "je", "tu", "il", "elle", "nous", "vous", "est", "et", "les", "des", "une", "pas", "ne", "ce",
        "ça", "dans", "mais", "pour", "avec", "moi", "toi", "oui", "j", "qu",
    ];
    let (mut all, mut french) = (0, 0);
    for cue in cues {
        for word in cue.text.to_lowercase().split(|c: char| !c.is_alphabetic()).filter(|w| !w.is_empty()) {
            all += 1;
            french += WORDS.contains(&word) as usize;
        }
    }
    all < 5 || french * 100 >= all * 6
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srt_basic_and_markup() {
        let c = parse("1\r\n00:00:01,500 --> 00:00:03,000\r\n<i>Bonjour,</i>\r\nça va ?\r\n\r\n2\r\n00:01:00,000 --> 00:01:02,000\r\n[musique]\r\n");
        assert_eq!(c.len(), 1);
        assert_eq!(c[0], Cue { start: 1.5, end: 3.0, text: "Bonjour, ça va ?".into(), speaker: None });
    }

    #[test]
    fn srt_without_blank_line_keeps_blocks_apart() {
        let c = parse("1\n00:00:01,000 --> 00:00:02,000\nUn\n2\n00:00:03,000 --> 00:00:04,000\nDeux\n");
        assert_eq!(c.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), ["Un", "Deux"]);
    }

    #[test]
    fn dash_dialogue_becomes_two_cues() {
        let c = parse("1\n00:00:00,000 --> 00:00:04,000\n- Viens !\n- Jamais.\n");
        assert_eq!(c.len(), 2);
        assert_eq!(c[1].text, "Jamais.");
        assert!((c[1].start - 2.0).abs() < 0.3);
        assert_eq!(c[1].end, 4.0);
    }

    #[test]
    fn ass_reads_names_and_skips_signs() {
        let c = parse("[Script Info]\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:00:01.00,0:00:02.50,Default,Aiko,0,0,0,,{\\i1}Oui, bien\\Nsûr{\\i0}\n\
Dialogue: 0,0:00:01.00,0:00:02.50,Signs,,0,0,0,,École\n\
Dialogue: 0,0:00:05.00,0:00:06.00,OP - Romaji,,0,0,0,,la la\n\
Comment: 0,0:00:01.00,0:00:02.50,Default,,0,0,0,,note\n\
Dialogue: 0,0:00:07.00,0:00:08.00,Default,,0,0,0,,{\\pos(1,2)}Gare\n");
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].text, "Oui, bien sûr");
        assert_eq!(c[0].speaker.as_deref(), Some("Aiko"));
    }

    #[test]
    fn language_is_found_from_the_words() {
        let cues = |t: &str| vec![Cue { start: 0.0, end: 1.0, text: t.into(), speaker: None }];
        assert!(is_french(&cues("Je ne comprends pas pourquoi tu fais toujours ça. Dépêche-toi !")));
        assert!(!is_french(&cues("I don't understand why you always do that. Hurry up, the train is here!")));
        assert!(!is_french(&cues("No entiendo por qué siempre haces eso. Date prisa, que el tren se va.")));
        assert!(!is_french(&cues("どうしていつもそうなの 早く して よ 電車が 来る")));
    }

    #[test]
    fn heart_and_latin1() {
        assert_eq!(strip_markup("Je t'aime <3 fort"), "Je t'aime <3 fort");
        assert_eq!(decode(b"\xe9t\xe9"), "été");
    }
}

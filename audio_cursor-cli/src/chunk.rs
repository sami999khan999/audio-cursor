//! Splits text into pieces the speech service takes, at sentence, line or word
//! breaks, and rewrites Markdown and code so they are spoken, not spelled out.
//!
//! A port of the VS Code extension's `chunk.js`; `tests/parity` holds its output.
//! Sizes count UTF-16 units, as they do there. Line endings must be `\n`.

use fancy_regex::Regex;
use std::sync::LazyLock;

#[derive(Debug, Clone, PartialEq)]
pub struct Chunk {
    /// Byte range in the text that was split.
    pub start: usize,
    pub end: usize,
    pub spoken: String,
}

type Rules = LazyLock<Vec<(Regex, &'static str)>>;

fn rules(list: &[(&str, &'static str)]) -> Vec<(Regex, &'static str)> {
    list.iter().map(|(re, to)| (Regex::new(re).expect(re), *to)).collect()
}

fn apply(rules: &Rules, text: &str) -> String {
    rules.iter().fold(text.to_string(), |text, (re, to)| re.replace_all(&text, *to).into_owned())
}

static CODE: Rules = LazyLock::new(|| {
    rules(&[
        (r"===\s*", " strictly equals "),
        (r"!==\s*", " not strictly equals "),
        (r"==\s*", " equals "),
        (r"!=\s*", " not equals "),
        (r"=>\s*", " arrow "),
        (r"&&", " and "),
        (r"\|\|", " or "),
        (r"\+\+", " plus plus "),
        (r"--", " minus minus "),
        (r"//\s*", " comment: "),
        (r"[{}\[\]()<>]", " "),
        (r"[-_]{3,}", " "),
        (r"\s+", " "),
    ])
});

static MARKDOWN: Rules = LazyLock::new(|| {
    rules(&[
        // Images and links: keep the words, drop the targets
        (r"!\[\]\([^)]*\)", " Image. "),
        (r"!\[([^\]]+)\]\([^)]*\)", " Image: ${1}. "),
        (r"\[([^\]]+)\]\([^)]*\)", "${1}"),
        (r"\[([^\]]+)\]\[[^\]]*\]", "${1}"),
        (r"<https?://[^>]+>", " link "),
        // Reference definitions and footnote markers
        (r"(?m)^\s{0,3}\[[^\]]+\]:\s*\S+.*$", " "),
        (r"\[\^[^\]]+\]", ""),
        // Block syntax
        (r"(?m)^\s{0,3}#{1,6}\s+", ""),
        (r"(?m)[ \t]+#{1,6}[ \t]*$", ""),
        (r"(?m)^\s*(?:={3,}|-{3,})\s*$", " "),
        (r"(?m)^\s{0,3}>\s?", ""),
        (r"(?m)^\s*([-*_])(?:\s*\1){2,}\s*$", " "),
        (r"(?m)^\s*[-*+]\s+", ""),
        (r"(?m)^\s*[0-9]+[.)]\s+", ""),
        (r"(?m)^\s*\[[ xX]\]\s+", ""),
        // Tables read as comma-separated cells
        (r"(?m)^\s*\|?[\s:|\-]{5,}\|?\s*$", " "),
        (r"[ \t]*\|[ \t]*", ", "),
        (r"(?m)^[ \t]*,[ \t]*", ""),
        (r"(?m),[ \t]*$", ""),
        // Inline emphasis and code
        (r"`([^`]+)`", "${1}"),
        (r"(\*\*\*|___)(.+?)\1", "${2}"),
        (r"(\*\*|__)(.+?)\1", "${2}"),
        (r"(?<![0-9A-Za-z_*])\*(?!\s)([^*\n]+?)(?<!\s)\*(?![0-9A-Za-z_*])", "${1}"),
        (r"~~(.+?)~~", "${1}"),
        // Leftover HTML and entities
        (r"</?[a-zA-Z][^>]*>", " "),
        (r"&nbsp;", " "),
        (r"&amp;", " and "),
        (r"&[a-z]+;", " "),
        // A backslash escape keeps its character, not the backslash
        (r"\\([\\`*_{}\[\]()#+\-.!|>~])", "${1}"),
        // Markers still attached to words; a lone " * " is arithmetic
        (r"(?<=\S)[*#`~]+|[*#`~]+(?=\S)", ""),
        (r"(^|\s)_+", "${1}"),
        (r"_+(?=\s|$)", ""),
        // Tidy up
        (r"[ \t]{2,}", " "),
        (r"\n{3,}", "\n\n"),
    ])
});

static SENTENCE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[.!?]+\s+").unwrap());
static LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n+").unwrap());
static SPACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());
static FENCE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[ \t]{0,3}(`{3,}|~{3,})(.*)$").unwrap());
static LOOKS_MARKDOWN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s{0,3}(#{1,6}\s|[-*+]\s|[0-9]+\.\s|>\s|```)").unwrap());

pub fn looks_like_markdown(text: &str) -> bool {
    LOOKS_MARKDOWN.is_match(text).unwrap_or(false)
}

fn units(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// The byte length of the first `limit` UTF-16 units, never inside a character.
fn prefix(text: &str, limit: usize) -> usize {
    let mut count = 0;
    for (at, c) in text.char_indices() {
        count += c.len_utf16();
        if count > limit {
            return at;
        }
    }
    text.len()
}

/// Where to cut `text`, which is longer than `limit`.
fn split_point(text: &str, limit: usize) -> usize {
    let window = &text[..prefix(text, limit)];
    for (re, at_least) in [(&*SENTENCE, 20), (&*LINE, 10), (&*SPACE, 0)] {
        let last = re.find_iter(window).filter_map(Result::ok).last().map_or(0, |m| m.end());
        if units(&window[..last]) > at_least {
            return last;
        }
    }
    window.len()
}

struct Region {
    start: usize,
    end: usize,
    spoken: &'static str,
}

/// Front matter, fenced code and HTML comments: spans that can only be told
/// from the whole document, so each becomes a chunk of its own.
fn markdown_regions(text: &str) -> Vec<Region> {
    let mut lines = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        lines.push((at, at + line.len(), line.trim_end_matches('\n')));
        at += line.len();
    }
    let fence = |body: &str| -> Option<(String, String)> {
        let found = FENCE.captures(body).ok()??;
        Some((found[1].to_string(), found[2].to_string()))
    };

    let mut regions = Vec::new();
    let mut i = 0;
    let trimmed = |body: &str| body.trim_end_matches([' ', '\t']).to_string();
    if lines.len() > 1 && trimmed(lines[0].2) == "---" {
        let close = lines[1..].iter().position(|l| matches!(trimmed(l.2).as_str(), "---" | "..."));
        if let Some(close) = close {
            regions.push(Region { start: 0, end: lines[close + 1].1, spoken: " " });
            i = close + 2;
        }
    }
    while i < lines.len() {
        if let Some((marker, _)) = fence(lines[i].2) {
            let start = lines[i].0;
            let close = (i + 1..lines.len()).find(|&j| {
                fence(lines[j].2).is_some_and(|(m, info)| {
                    m[..1] == marker[..1] && m.len() >= marker.len() && info.trim().is_empty()
                })
            });
            let end = close.map_or(text.len(), |j| lines[j].1);
            regions.push(Region { start, end, spoken: " Code block. " });
            i = close.unwrap_or(lines.len());
        }
        i += 1;
    }

    // Comments, only outside the regions above: `<!--` in a code block is code.
    let mut gaps = Vec::new();
    let mut from = 0;
    for region in &regions {
        gaps.push((from, region.start));
        from = region.end;
    }
    gaps.push((from, text.len()));
    for (mut cursor, to) in gaps {
        while let Some(open) = text[cursor..to].find("<!--").map(|x| x + cursor) {
            let end = text[open + 4..to].find("-->").map_or(to, |x| open + 4 + x + 3);
            regions.push(Region { start: open, end, spoken: " " });
            cursor = end;
        }
    }
    regions.sort_by_key(|r| r.start);
    regions
}

/// Split `text` into chunks of at most `size` units that cover all of it.
pub fn chunk_text(text: &str, size: usize, code: bool, markdown: bool) -> Vec<Chunk> {
    let limit = size.max(50);
    let mut chunks = Vec::new();
    let plain = |chunks: &mut Vec<Chunk>, from: usize, to: usize| {
        let mut at = from;
        while at < to {
            let rest = &text[at..to];
            let end = if units(rest) <= limit { to } else { at + split_point(rest, limit) };
            let mut spoken = text[at..end].to_string();
            if markdown {
                spoken = apply(&MARKDOWN, &spoken);
            }
            if code {
                spoken = apply(&CODE, &spoken);
            }
            chunks.push(Chunk { start: at, end, spoken });
            at = end;
        }
    };
    let mut cursor = 0;
    if markdown {
        for region in markdown_regions(text) {
            plain(&mut chunks, cursor, region.start);
            chunks.push(Chunk { start: region.start, end: region.end, spoken: region.spoken.into() });
            cursor = region.end;
        }
    }
    plain(&mut chunks, cursor, text.len());
    absorb_silent(chunks)
}

/// Fold chunks with nothing to say into a neighbour, so none is sent.
fn absorb_silent(chunks: Vec<Chunk>) -> Vec<Chunk> {
    let silent = |c: &Chunk| c.spoken.trim().is_empty();
    if chunks.len() < 2 || chunks.iter().all(silent) {
        return chunks;
    }
    let mut out: Vec<Chunk> = Vec::new();
    let mut leading = None;
    for mut chunk in chunks {
        if silent(&chunk) {
            match out.last_mut() {
                Some(previous) => previous.end = chunk.end,
                None => leading = leading.or(Some(chunk.start)),
            }
            continue;
        }
        if let Some(start) = leading.take() {
            chunk.start = start;
        }
        out.push(chunk);
    }
    out
}

/// Byte offsets where sentences start, the first always 0.
pub fn sentence_starts(text: &str) -> Vec<usize> {
    static BREAK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[.!?]+\s+|[。！？]+\s*|\n+").unwrap());
    let mut starts = vec![0];
    starts.extend(BREAK.find_iter(text).filter_map(Result::ok).map(|m| m.end()));
    starts.retain(|&at| at < text.len() || at == 0);
    starts.dedup();
    starts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(serde::Deserialize)]
    struct Case {
        text: String,
        size: usize,
        code: bool,
        markdown: bool,
        chunks: Vec<(String, String)>,
    }

    #[test]
    fn matches_the_extension() {
        let cases: Vec<Case> =
            serde_json::from_str(include_str!("../tests/parity/chunks.json")).unwrap();
        assert!(cases.len() > 50);
        for case in cases {
            let ours: Vec<(String, String)> = chunk_text(&case.text, case.size, case.code, case.markdown)
                .into_iter()
                .map(|c| (case.text[c.start..c.end].to_string(), c.spoken))
                .collect();
            assert_eq!(ours, case.chunks, "size {} code {} markdown {}", case.size, case.code, case.markdown);
        }
    }

    #[test]
    fn never_cuts_inside_a_character() {
        let text = "😀".repeat(500);
        let chunks = chunk_text(&text, 51, false, false);
        assert_eq!(chunks.iter().map(|c| c.spoken.as_str()).collect::<String>(), text);
    }

    #[test]
    fn finds_sentences() {
        assert_eq!(sentence_starts("One. Two!\nThree"), [0, 5, 10]);
        assert_eq!(sentence_starts(""), [0]);
    }
}

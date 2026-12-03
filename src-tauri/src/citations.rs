//! Inline source citations for the deliverable writer.
//!
//! The writer never sees a URL it can trust: the materials are bounded,
//! compacted step payloads, so asking for a link invites a hallucinated one.
//! It cites by HANDLE instead — [`stamp_handles`] gives every citable row in
//! the materials a `cite` field (`"s2:0"` = the first hit of step `s2`,
//! `"s3"` = the page a `web_read` step read), the writer appends
//! `⟦cite:s2:0⟧` after a claim taken from that row, and
//! [`resolve_citations`] turns each token into a numbered markdown link
//! (`[[1]](https://…)`) built from the run's FULL step outputs — never from
//! the preview the model saw, whose trailing hits may be omitted.
//!
//! A token naming a step or hit the run never produced is DROPPED: a broken
//! citation must never reach the reader. The link text is `[n]`, so plain
//! text, copy and PDF export degrade to a normal citation marker instead of a
//! raw token.

use std::collections::HashMap;
use std::sync::LazyLock;

use serde_json::Value;
use regex::Regex;

/// Tool whose output carries ranked public-web hits.
const SEARCH_TOOL: &str = "web_search";
/// Tool whose output carries one read page.
const READ_TOOL: &str = "web_read";
/// Field [`stamp_handles`] writes and the writer copies.
pub const HANDLE_FIELD: &str = "cite";

const TOKEN_OPEN: char = '⟦';
const TOKEN_CLOSE: char = '⟧';

/// One citable public-web source from a run's step outputs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CitedSource {
    /// Plan step that produced it.
    pub step_id: String,
    /// Hit index inside a `web_search` envelope; `None` for a read page.
    pub index: Option<usize>,
    pub url: String,
    /// Display title (falls back to the host when the engine gave none).
    pub title: String,
}

/// Sources described by one completed step's output. Empty for a tool that
/// does not produce public-web sources, or an unparseable body.
pub fn sources_from_step(step_id: &str, tool: &str, output: &str) -> Vec<CitedSource> {
    let Ok(value) = serde_json::from_str::<Value>(output.trim()) else {
        return Vec::new();
    };
    match tool {
        SEARCH_TOOL => search_hits(&value)
            .iter()
            .enumerate()
            .filter_map(|(index, hit)| hit_source(step_id, index, hit))
            .collect(),
        READ_TOOL => page_source(step_id, &value).into_iter().collect(),
        _ => Vec::new(),
    }
}

/// Give every citable row in a step's (already clipped) output the handle the
/// writer must copy verbatim. Returns whether anything was stamped.
pub fn stamp_handles(value: &mut Value, step_id: &str, tool: &str) -> bool {
    let handle = |index: Option<usize>| match index {
        Some(i) => format!("{step_id}:{i}"),
        None => step_id.to_string(),
    };
    match tool {
        SEARCH_TOOL => {
            let Some(hits) = ({
                let hits = value.get_mut("hits").and_then(Value::as_array_mut);
                match hits {
                    Some(hits) => Some(hits),
                    None => value.get_mut("results").and_then(Value::as_array_mut),
                }
            }) else {
                return false;
            };
            let mut stamped = false;
            for (index, hit) in hits.iter_mut().enumerate() {
                if let Some(obj) = hit.as_object_mut() {
                    obj.insert(HANDLE_FIELD.into(), Value::String(handle(Some(index))));
                    stamped = true;
                }
            }
            stamped
        }
        READ_TOOL => {
            let citable = page_url(value).is_some();
            if !citable {
                return false;
            }
            value
                .as_object_mut()
                .map(|obj| {
                    obj.insert(HANDLE_FIELD.into(), Value::String(handle(None)));
                })
                .is_some()
        }
        _ => false,
    }
}

/// Replace every `⟦cite:<step>[:<hit>]⟧` token with a numbered markdown link
/// to the source it names. Tokens resolving to nothing are removed, and any
/// malformed leftover is stripped, so no raw token can reach the deliverable.
pub fn resolve_citations(text: &str, sources: &[CitedSource]) -> String {
    let normalized = normalize_ascii_tokens(text);
    if !normalized.contains(TOKEN_OPEN) {
        return normalized;
    }
    let by_ref: HashMap<(&str, Option<usize>), &CitedSource> = sources
        .iter()
        .map(|s| ((s.step_id.as_str(), s.index), s))
        .collect();
    // One number per distinct URL, assigned by first appearance — the same
    // page cited twice keeps one number.
    let mut numbers: HashMap<String, usize> = HashMap::new();
    let mut out = String::with_capacity(normalized.len() + 64);
    let mut last = 0usize;
    for caps in TOKEN.captures_iter(&normalized) {
        let whole = caps.get(0).expect("whole token");
        out.push_str(&normalized[last..whole.start()]);
        last = whole.end();
        let Some(step_id) = caps.name("step").map(|m| m.as_str()) else {
            continue;
        };
        let index = caps.name("index").and_then(|m| m.as_str().parse().ok());
        let Some(source) = by_ref.get(&(step_id, index)) else {
            continue; // unknown step/hit — drop the token, never a dead link
        };
        let key = url_key(&source.url);
        let next = numbers.len() + 1;
        let number = *numbers.entry(key).or_insert(next);
        out.push_str(&cite_link(number, source));
    }
    out.push_str(&normalized[last..]);
    strip_dangling_tokens(&out)
}

/// `[[cite:s2:0]]` — the ASCII spelling a model reaches for when it will not
/// reproduce the ⟦⟧ brackets — is accepted as the same token.
static ASCII_TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\[\[\s*cite\s*:\s*(?P<step>[A-Za-z0-9_.-]+)\s*(?::\s*(?P<index>\d+)\s*)?\]\]")
        .expect("ascii citation token regex")
});

static TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"⟦\s*cite\s*:\s*(?P<step>[A-Za-z0-9_.-]+)\s*(?::\s*(?P<index>\d+)\s*)?⟧",
    )
    .expect("citation token regex")
});

/// Any token-shaped leftover naming a cite (a truncated handle, a typo the
/// strict token regex does not match) — stripped after resolution.
static DANGLING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)⟦[^⟧\n]*cite[^⟧\n]*⟧").expect("dangling citation token regex")
});

fn normalize_ascii_tokens(text: &str) -> String {
    if !text.contains("[[") {
        return text.to_string();
    }
    ASCII_TOKEN
        .replace_all(text, |caps: &regex::Captures| {
            let step = caps.name("step").map(|m| m.as_str()).unwrap_or_default();
            match caps.name("index").map(|m| m.as_str()) {
                Some(index) => format!("{TOKEN_OPEN}cite:{step}:{index}{TOKEN_CLOSE}"),
                None => format!("{TOKEN_OPEN}cite:{step}{TOKEN_CLOSE}"),
            }
        })
        .into_owned()
}

fn strip_dangling_tokens(text: &str) -> String {
    if !text.contains(TOKEN_OPEN) {
        return text.to_string();
    }
    DANGLING.replace_all(text, "").into_owned()
}

fn search_hits(value: &Value) -> &[Value] {
    value
        .get("hits")
        .or_else(|| value.get("results"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

fn page_url(value: &Value) -> Option<&str> {
    value
        .get("url")
        .and_then(Value::as_str)
        .filter(|u| u.trim() != "")
}

fn hit_source(step_id: &str, index: usize, hit: &Value) -> Option<CitedSource> {
    let url = hit
        .get("url")
        .or_else(|| hit.get("link"))
        .and_then(Value::as_str)
        .filter(|u| u.trim() != "")?;
    let title = hit
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| host_label(url));
    Some(CitedSource {
        step_id: step_id.to_string(),
        index: Some(index),
        url: url.trim().to_string(),
        title,
    })
}

fn page_source(step_id: &str, value: &Value) -> Option<CitedSource> {
    let url = page_url(value)?;
    let title = value
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| host_label(url));
    Some(CitedSource {
        step_id: step_id.to_string(),
        index: None,
        url: url.trim().to_string(),
        title,
    })
}

/// `host` without `www.` — the title fallback when an engine gives none.
fn host_label(url: &str) -> String {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let host = rest.split(['/', '?', '#']).next().unwrap_or("").trim();
    host.strip_prefix("www.").unwrap_or(host).to_string()
}

/// Dedupe key: a fragment and a trailing slash carry no identity.
fn url_key(url: &str) -> String {
    let base = url.split('#').next().unwrap_or(url);
    base.trim_end_matches('/').to_string()
}

fn cite_link(number: usize, source: &CitedSource) -> String {
    let title = markdown_title(&source.title);
    let destination = markdown_destination(&source.url);
    if title.is_empty() {
        format!("[[{number}]]({destination})")
    } else {
        format!("[[{number}]]({destination} \"{title}\")")
    }
}

/// A link title cannot carry quotes or newlines.
fn markdown_title(title: &str) -> String {
    title
        .chars()
        .map(|c| match c {
            '"' => '\'',
            '\n' | '\r' | '\t' => ' ',
            c => c,
        })
        .collect::<String>()
        .trim()
        .to_string()
}

/// A destination with a space or bracket must ride angle brackets or the
/// markdown link ends early.
fn markdown_destination(url: &str) -> String {
    let encoded: String = url
        .chars()
        .map(|c| match c {
            ' ' | '\n' | '\r' | '\t' => "%20".to_string(),
            '<' => "%3C".to_string(),
            '>' => "%3E".to_string(),
            c => c.to_string(),
        })
        .collect();
    if encoded.contains('(') || encoded.contains(')') {
        format!("<{encoded}>")
    } else {
        encoded
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn search_output() -> String {
        json!({
            "query": "gold price",
            "engine": "tavily",
            "count": 2,
            "hits": [
                {"url": "https://example.com/gold", "title": "Gold hits record", "snippet": "…"},
                {"url": "https://news.test/commodities", "title": "Commodities", "snippet": "…"}
            ]
        })
        .to_string()
    }

    #[test]
    fn sources_come_from_the_full_search_envelope() {
        let sources = sources_from_step("s2", SEARCH_TOOL, &search_output());
        assert_eq!(sources.len(), 2);
        assert_eq!(sources[0].step_id, "s2");
        assert_eq!(sources[0].index, Some(0));
        assert_eq!(sources[0].url, "https://example.com/gold");
        assert_eq!(sources[0].title, "Gold hits record");
        assert_eq!(sources[1].index, Some(1));
    }

    #[test]
    fn a_read_page_is_one_source_without_an_index() {
        let output = json!({
            "url": "https://www.wikipedia.org/wiki/Gold",
            "engine": "webview",
            "chars": 4000,
            "title": "Gold - Wikipedia"
        })
        .to_string();
        let sources = sources_from_step("s3", READ_TOOL, &output);
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].index, None);
        assert_eq!(sources[0].title, "Gold - Wikipedia");
    }

    #[test]
    fn a_body_without_a_url_yields_no_source() {
        assert!(sources_from_step("s9", READ_TOOL, "plain failure text").is_empty());
        assert!(sources_from_step("s9", "data_ta", r#"{"kind":"ta"}"#).is_empty());
    }

    #[test]
    fn stamping_gives_every_hit_the_handle_the_writer_copies() {
        let mut value: Value = serde_json::from_str(&search_output()).unwrap();
        assert!(stamp_handles(&mut value, "s2", SEARCH_TOOL));
        assert_eq!(value["hits"][0][HANDLE_FIELD], "s2:0");
        assert_eq!(value["hits"][1][HANDLE_FIELD], "s2:1");
    }

    #[test]
    fn stamping_a_read_page_names_the_step_alone() {
        let mut value = json!({"url": "https://example.com/a", "content": "…"});
        assert!(stamp_handles(&mut value, "s4", READ_TOOL));
        assert_eq!(value[HANDLE_FIELD], "s4");
    }

    #[test]
    fn a_token_becomes_a_numbered_link_to_its_source() {
        let sources = sources_from_step("s2", SEARCH_TOOL, &search_output());
        let text = "Gold rose 2% ⟦cite:s2:1⟧ last week.";
        assert_eq!(
            resolve_citations(text, &sources),
            "Gold rose 2% [[1]](https://news.test/commodities \"Commodities\") last week."
        );
    }

    #[test]
    fn the_same_page_keeps_one_number_across_citations() {
        let sources = sources_from_step("s2", SEARCH_TOOL, &search_output());
        let text = "A ⟦cite:s2:0⟧ then B ⟦cite:s2:1⟧ then A again ⟦cite:s2:0⟧";
        let out = resolve_citations(text, &sources);
        assert!(out.contains("A [[1]](https://example.com/gold \"Gold hits record\")"));
        assert!(out.contains("B [[2]](https://news.test/commodities \"Commodities\")"));
        assert!(out.contains("A again [[1]](https://example.com/gold \"Gold hits record\")"));
    }

    #[test]
    fn unknown_steps_and_hits_are_dropped_not_linked() {
        let sources = sources_from_step("s2", SEARCH_TOOL, &search_output());
        let text = "Real ⟦cite:s2:0⟧ invented ⟦cite:s9:0⟧ off-by-one ⟦cite:s2:7⟧ done";
        let out = resolve_citations(text, &sources);
        assert!(out.contains("[[1]](https://example.com/gold"));
        assert!(!out.contains("s9"));
        assert!(!out.contains("s2:7"));
        assert!(out.contains("done"));
    }

    #[test]
    fn a_read_page_token_needs_no_hit_index() {
        let sources = sources_from_step("s3", READ_TOOL, r#"{"url":"https://example.com/x","title":"X"}"#);
        let text = "Claim ⟦cite:s3⟧.";
        assert_eq!(resolve_citations(text, &sources), "Claim [[1]](https://example.com/x \"X\").");
    }

    #[test]
    fn the_ascii_spelling_is_the_same_token() {
        let sources = sources_from_step("s2", SEARCH_TOOL, &search_output());
        let out = resolve_citations("Claim [[cite:s2:0]].", &sources);
        assert_eq!(out, "Claim [[1]](https://example.com/gold \"Gold hits record\").");
    }

    #[test]
    fn a_malformed_leftover_token_never_reaches_the_reader() {
        let sources = sources_from_step("s2", SEARCH_TOOL, &search_output());
        let out = resolve_citations("Claim ⟦cite: s2 ⟧ and ⟦cite:s2:0⟧.", &sources);
        assert!(!out.contains(TOKEN_OPEN), "leftover token: {out}");
        assert!(out.contains("[[1]](https://example.com/gold"));
    }

    #[test]
    fn text_without_tokens_is_untouched() {
        let sources = sources_from_step("s2", SEARCH_TOOL, &search_output());
        let text = "Plain markdown with a [link](https://example.com/gold) and no citations.";
        assert_eq!(resolve_citations(text, &sources), text);
    }

    #[test]
    fn quotes_in_a_title_are_neutralised() {
        let output = json!({"url": "https://example.com/q", "title": "Say \"hi\""}).to_string();
        let sources = sources_from_step("s1", READ_TOOL, &output);
        let out = resolve_citations("x ⟦cite:s1⟧", &sources);
        assert!(out.contains("\"Say 'hi'\""));
    }

    #[test]
    fn a_destination_with_brackets_is_angle_wrapped() {
        let output = json!({"url": "https://example.com/a_(b)", "title": "T"}).to_string();
        let sources = sources_from_step("s1", READ_TOOL, &output);
        let out = resolve_citations("x ⟦cite:s1⟧", &sources);
        assert!(out.contains("(<https://example.com/a_(b)>"), "got {out}");
    }
}

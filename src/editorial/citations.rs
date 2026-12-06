use std::collections::HashMap;
use std::sync::LazyLock;

use anyhow::{Result, bail, ensure};
use regex::Regex;

static ARTICLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^[ \t]*(art\.|§)\s*(\d+[a-z]*)\s*\.").unwrap());
static SUBUNITS: LazyLock<[Regex; 3]> = LazyLock::new(|| {
    [
        Regex::new(r"(?im)^[ \t]*(?:§\s*)?(\d+[a-z]*)\s*\.").unwrap(),
        Regex::new(r"(?im)^[ \t]*(\d+[a-z]*)\s*\)").unwrap(),
        Regex::new(r"(?im)^[ \t]*([a-z])\s*\)").unwrap(),
    ]
});
static TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)art\.|§|ust\.|pkt|lit\.|paragraf|\d+[a-z]*|\b[a-z]\b").unwrap()
});
static IMPLICIT_ARTICLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(i|oraz)\s+(\d+[a-z]*)\s+ust\.").unwrap());

// Multiple sections may share a number, for example in separate schedules.
fn sections(text: &str) -> HashMap<(String, String), Vec<&str>> {
    let mut starts = Vec::new();
    let mut offset = 0;
    let mut quote_depth = 0usize;
    for line in text.split_inclusive('\n') {
        if quote_depth == 0
            && let Some(m) = ARTICLE.captures(line)
        {
            let key = (m[1].to_lowercase(), m[2].to_lowercase());
            starts.push((key, offset, offset + m.get(0).unwrap().end()));
        }
        quote_depth =
            (quote_depth + line.matches('„').count()).saturating_sub(line.matches('”').count());
        offset += line.len();
    }
    let mut result: HashMap<_, Vec<&str>> = HashMap::new();
    for (i, (key, _, start)) in starts.iter().enumerate() {
        let end = starts.get(i + 1).map_or(text.len(), |next| next.1);
        result
            .entry(key.clone())
            .or_default()
            .push(text[*start..end].trim_start());
    }
    result
}

fn children<'a>(parents: &[&'a str], level: usize, number: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    for parent in parents {
        let mut markers = SUBUNITS[level - 1].captures_iter(parent).peekable();
        while let Some(m) = markers.next() {
            if m[1].eq_ignore_ascii_case(number) {
                let end = markers
                    .peek()
                    .map_or(parent.len(), |next| next.get(0).unwrap().start());
                out.push(parent[m.get(0).unwrap().end()..end].trim_start());
            }
        }
    }
    out
}

pub(super) fn validate(text: &str, citation: &str) -> Result<()> {
    let mut citation = IMPLICIT_ARTICLE
        .replace_all(citation, "$1 art. $2 ust.")
        .to_lowercase();
    if citation.starts_with('§') {
        citation = citation.replace("art. ", "§ ");
    }
    let tree = sections(text);
    let mut active: [Vec<&str>; 4] = Default::default();
    let mut level = None;
    let mut label = "";
    let mut expect_number = false;
    let mut found = false;
    for token in TOKEN.find_iter(&citation).map(|m| m.as_str()) {
        let next = match token {
            "art." | "§" => Some(0),
            "ust." | "paragraf" => Some(1),
            "pkt" => Some(2),
            "lit." => Some(3),
            _ => None,
        };
        if let Some(depth) = next {
            level = Some(depth);
            label = token;
            expect_number = true;
            continue;
        }
        if token == "i" && !(level == Some(3) && expect_number) {
            continue;
        }
        let Some(depth) = level else {
            bail!("Brak głównej jednostki w cytowaniu: {citation}");
        };
        if depth == 0 {
            active[0] = tree
                .get(&(label.to_owned(), token.to_owned()))
                .cloned()
                .unwrap_or_default();
        } else {
            let parent = active[..depth]
                .iter()
                .rev()
                .find(|p| !p.is_empty())
                .map(Vec::as_slice)
                .unwrap_or_default();
            active[depth] = children(parent, depth, token);
        }
        for deeper in &mut active[depth + 1..] {
            deeper.clear();
        }
        ensure!(
            !active[depth].is_empty(),
            "Nie potwierdzono jednostki {label} {token} w źródle: {citation}"
        );
        expect_number = false;
        found = true;
    }
    ensure!(
        found && !expect_number,
        "Cytowanie wymaga artykułu lub paragrafu."
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn traverses_subunits_and_excludes_quoted_amendments() {
        let text = "§ 1. Zmiany:\n1) wprowadza się zapis:\n„§ 11. Pierwszy.\n§ 12. Drugi.”;\n2) następna zmiana.\n§ 2. Ogłasza się.";
        validate(text, "§ 1 pkt 2").unwrap();
        assert!(validate(text, "§ 1 pkt 3").is_err());
        assert!(validate(text, "§ 12").is_err());
        let ordinary = "Art. 19. 1. Kierujący pojazdem:\n1) uważnie:\na) obserwuje,\nb) zwalnia.\n2. Pozostali.";
        validate(ordinary, "art. 19 ust. 1 pkt 1 lit. a, b").unwrap();
        assert!(validate(ordinary, "art. 19 ust. 2 pkt 1").is_err());
        assert!(validate(ordinary, "art. 19 ust. 1 pkt 1 lit. c").is_err());
    }
}

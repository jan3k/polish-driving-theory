use super::validation::{DOCUMENTS, hash, normalized};
use crate::files::atomic_write;
use anyhow::{Context, Result, bail, ensure};
use html5ever::{ParseOpts, tendril::TendrilSink, tree_builder::TreeBuilderOpts};
use regex::Regex;
use scraper::{Html, HtmlTreeSink, Selector};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    path::Path,
    process::Command,
    sync::LazyLock,
    thread,
};

static REGISTRY_ORDER: LazyLock<Vec<String>> = LazyLock::new(|| {
    serde_json::from_str::<serde_json::Map<String, Value>>(include_str!(
        "../../resources/documents.json"
    ))
    .expect("document registry")
    .into_iter()
    .map(|(key, _)| key)
    .collect()
});
static CHALLENGE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new("(?i)please solve this captcha|verify you are human|checking your browser before accessing|potwierdź, że jesteś człowiekiem").unwrap()
});
static FOOTER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"©Kancelaria Sejmu\s+s\.\s*\d+/\d+\s+\d{4}-\d{2}-\d{2}").unwrap());
static UNIT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^[ \t]*(Art\.|§)\s*(\d+[a-z]*)\.").unwrap());

pub(super) fn download(url: &str) -> Result<Vec<u8>> {
    let output = Command::new("curl")
        .args([
            "--disable",
            "--fail",
            "--location",
            "--silent",
            "--show-error",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--retry",
            "2",
            "--max-time",
            "60",
            url,
        ])
        .output()
        .context("run curl")?;
    ensure!(
        output.status.success(),
        "{}: {}",
        url,
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(output.stdout)
}

pub(super) fn extension(key: &str, url: &str) -> &'static str {
    if url.ends_with("pdf") || key == "onz-oswietlenie" {
        "pdf"
    } else {
        "html"
    }
}

pub(super) fn visible_text(raw: &[u8]) -> Result<String> {
    let opts = ParseOpts {
        tree_builder: TreeBuilderOpts {
            scripting_enabled: false,
            ..Default::default()
        },
        ..Default::default()
    };
    let document = html5ever::parse_document(HtmlTreeSink::new(Html::new_document()), opts)
        .one(String::from_utf8_lossy(raw).as_ref());
    for name in ["article", "main", "body"] {
        let selector = Selector::parse(name).unwrap();
        let mut visible = String::new();
        for container in document.select(&selector) {
            if container
                .ancestors()
                .any(|a| a.value().as_element().is_some_and(|el| el.name() == name))
            {
                continue;
            }
            for node in container.descendants() {
                if node.ancestors().any(|a| {
                    a.value()
                        .as_element()
                        .is_some_and(|el| matches!(el.name(), "style" | "script"))
                }) {
                    continue;
                }
                if let Some(text) = node.value().as_text() {
                    visible.push_str(text);
                } else if node
                    .value()
                    .as_element()
                    .is_some_and(|el| matches!(el.name(), "h2" | "h3" | "h4" | "p" | "li"))
                {
                    visible.push('\n');
                }
            }
        }
        let visible = visible.trim();
        if visible.chars().count() > 120 {
            ensure!(
                !CHALLENGE.is_match(visible),
                "Serwis wyświetlił stronę weryfikacji dostępu zamiast materiału źródłowego."
            );
            return Ok(visible.to_owned());
        }
    }
    bail!("W odpowiedzi serwera brakuje tekstu źródła.")
}

fn extract_pdf(raw: &[u8]) -> Result<String> {
    use std::{io::Write, process::Stdio};
    let mut child = Command::new("pdftotext")
        .args(["-layout", "-", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("run pdftotext")?;
    let mut input = child.stdin.take().context("pdftotext input")?;
    let output = thread::scope(|scope| -> Result<_> {
        let writer = scope.spawn(move || input.write_all(raw));
        let out = child.wait_with_output()?;
        ensure!(
            out.status.success(),
            "pdftotext: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
        writer.join().expect("PDF input worker")?;
        Ok(out.stdout)
    })?;
    Ok(String::from_utf8(output)?)
}

fn fetch(dir: &Path, key: &str, refresh: bool) -> Result<String> {
    let url = &DOCUMENTS[key][1];
    let ext = extension(key, url);
    let path = dir.join(format!("{key}.{ext}"));
    let text_path = path.with_extension("txt");
    let existing = match fs::read(&path) {
        Ok(v) => Some(v),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    let downloaded = if refresh || existing.is_none() {
        Some(download(url)?)
    } else {
        None
    };
    let raw = downloaded.as_ref().or(existing.as_ref()).unwrap();
    let changed = Some(raw) != existing.as_ref();
    if ext == "pdf" {
        ensure!(raw.starts_with(b"%PDF"), "Expected PDF from {url}");
    }
    if changed || !text_path.try_exists()? || text_path.metadata()?.len() == 0 {
        let extracted = if ext == "pdf" {
            extract_pdf(raw)?
        } else {
            visible_text(raw)?
        };
        ensure!(!extracted.trim().is_empty(), "No text extracted from {url}");
        if changed {
            if let Some(old) = existing.as_ref() {
                let history = dir.join("history").join(hash(old));
                fs::create_dir_all(&history)?;
                fs::copy(&path, history.join(path.file_name().unwrap()))?;
                if text_path.try_exists()? {
                    fs::copy(&text_path, history.join(text_path.file_name().unwrap()))?;
                }
            }
            if text_path.try_exists()? {
                fs::remove_file(&text_path)?;
            }
            atomic_write(&path, raw)?;
        }
        atomic_write(&text_path, extracted.as_bytes())?;
    } else if refresh && ext == "html" {
        visible_text(raw)?;
    }
    Ok(hash(raw))
}

pub(super) fn parallel<T: Sync, R: Send>(items: &[T], action: impl Fn(&T) -> R + Sync) -> Vec<R> {
    thread::scope(|scope| {
        let action = &action;
        let workers = items
            .chunks(items.len().div_ceil(4).max(1))
            .map(|chunk| scope.spawn(move || chunk.iter().map(action).collect::<Vec<_>>()))
            .collect::<Vec<_>>();
        workers
            .into_iter()
            .flat_map(|w| w.join().expect("source worker"))
            .collect()
    })
}

fn blocks(key: &str, title: &str, url: &str, digest: &str, doc: &str) -> Vec<Value> {
    let doc = doc.replace('\u{a0}', " ");
    let doc = FOOTER.replace_all(&doc, " ");
    let mut starts = Vec::new();
    for m in UNIT.captures_iter(&doc) {
        starts.push((m.get(0).unwrap().start(), format!("{} {}", &m[1], &m[2])));
    }
    let mut parts = Vec::new();
    if starts.is_empty() {
        let mut pos = 0;
        for (i, c) in doc.char_indices() {
            if i > 0 && !c.is_whitespace() && doc.as_bytes()[i - 1] == b'\n' {
                parts.push((&doc[pos..i - 1], String::new()));
                pos = i;
            }
        }
        parts.push((&doc[pos..], String::new()));
        parts.retain(|(part, _)| part.chars().count() > 35);
        for (part, label) in &mut parts {
            *label = part
                .split_whitespace()
                .take(10)
                .collect::<Vec<_>>()
                .join(" ");
        }
    } else {
        for (i, (start, label)) in starts.iter().enumerate() {
            parts.push((
                &doc[*start..starts.get(i + 1).map_or(doc.len(), |x| x.0)],
                label.clone(),
            ));
        }
    }
    let mut result = Vec::new();
    for (part, unit) in parts {
        let chars: Vec<_> = normalized(part).chars().collect();
        for offset in (0..chars.len()).step_by(820) {
            let text: String = chars[offset.saturating_sub(100)..chars.len().min(offset + 820)]
                .iter()
                .collect();
            result.push(
                json!({"key":key,"title":title,"unit":unit,"url":url,"hash":digest,"text":text}),
            );
        }
    }
    result
}

pub(super) fn run(data: &Path, args: &[String]) -> Result<()> {
    ensure!(
        args.iter()
            .all(|arg| matches!(arg.as_str(), "index" | "--refresh")),
        "expected sources [index] [--refresh]"
    );
    let refresh = args.iter().any(|a| a == "--refresh");
    let dir = data.join("sources");
    fs::create_dir_all(&dir)?;
    let lock = OpenOptions::new()
        .append(true)
        .create(true)
        .open(dir.join("index.lock"))?;
    lock.lock()?;
    let mut available = BTreeMap::new();
    let mut errors = BTreeMap::new();
    let results = parallel(&REGISTRY_ORDER, |key| fetch(&dir, key, refresh));
    for (key, result) in REGISTRY_ORDER.iter().zip(results) {
        match result {
            Ok(digest) => {
                available.insert(key, digest);
            }
            Err(e) => {
                errors.insert(key, format!("{e:#}"));
                let path = dir.join(format!("{}.{}", key, extension(key, &DOCUMENTS[key][1])));
                if path.with_extension("txt").is_file()
                    && let Ok(raw) = fs::read(path)
                {
                    available.insert(key, hash(raw));
                }
            }
        }
    }
    atomic_write(
        &dir.join("index-status.json"),
        &serde_json::to_vec_pretty(&json!({"available":available,"errors":errors}))?,
    )?;
    ensure!(
        !available.is_empty(),
        "No source documents available; see {}",
        dir.join("index-status.json").display()
    );
    let mut extracts = Vec::new();
    for key in REGISTRY_ORDER.iter() {
        if let Some(digest) = available.get(key) {
            let [title, url] = &DOCUMENTS[key];
            extracts.extend(blocks(
                key,
                title,
                url,
                digest,
                &fs::read_to_string(dir.join(format!("{key}.txt")))?,
            ));
        }
    }
    atomic_write(&dir.join("extracts.json"), &serde_json::to_vec(&extracts)?)?;
    println!(
        "{} extracts from {} documents ({} retrieval errors)",
        extracts.len(),
        available.len(),
        errors.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn text_excludes_scripts_and_preserves_paragraph_boundaries() {
        let repeated = "Zażółć gęślą jaźń. ".repeat(9);
        let markup = format!(
            "<main>skip<article><p>{repeated}<em>example</em> phrase</p><script>hidden</script><noscript><span>fallback</span></noscript><p>end</p></article></main>"
        );
        assert_eq!(
            visible_text(markup.as_bytes()).unwrap(),
            format!("{repeated}example phrasefallback\nend")
        );
        let challenge =
            format!("<html><body>You must verify you are human. {repeated}</body></html>");
        assert!(visible_text(challenge.as_bytes()).is_err());
    }
    #[test]
    fn extracts_keep_unicode_boundaries_and_article_numbers() {
        let text = format!(
            "Wprowadzenie\nArt. 1. {}\nArt. 2. Druga część.",
            "ą".repeat(900)
        );
        let out = blocks("a", "Akt", "url", "sha", &text);
        assert_eq!(out.len(), 3);
        assert_eq!(out[1]["unit"], "Art. 1");
        assert_eq!(out[1]["text"].as_str().unwrap().chars().count(), 188);
        assert_eq!(out[2]["unit"], "Art. 2");
    }
}

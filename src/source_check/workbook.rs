use anyhow::{Context, Result, bail, ensure};
use calamine::{Data, Reader, Xlsx};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Cursor;

const REQUIRED: [&str; 10] = [
    "Numer pytania",
    "Pytanie",
    "Odpowiedź A",
    "Odpowiedź B",
    "Odpowiedź C",
    "Poprawna odp",
    "Media",
    "Zakres struktury",
    "Liczba punktów",
    "Kategorie",
];

struct Record<'a> {
    columns: &'a HashMap<String, usize>,
    cells: &'a [Data],
}
impl Record<'_> {
    fn get(&self, key: &str) -> String {
        self.cells
            .get(self.columns[key])
            .map(ToString::to_string)
            .unwrap_or_default()
    }

    fn revision(&self, id: i64, assets: &HashMap<String, String>) -> Result<String> {
        let answer = self.get("Poprawna odp").trim().to_uppercase();
        let kind = match answer.as_str() {
            "T" | "N" => "TN",
            "A" | "B" | "C" => "ABC",
            _ => bail!("Nieznany klucz"),
        };
        let mut options = json!({});
        for (letter, name) in [
            ("A", "Odpowiedź A"),
            ("B", "Odpowiedź B"),
            ("C", "Odpowiedź C"),
        ] {
            let value = self.get(name);
            ensure!(
                (kind == "TN") == value.trim().is_empty(),
                "Niepoprawne warianty odpowiedzi."
            );
            options[letter] = json!(value);
        }
        if kind == "TN" {
            options = json!({"T":"Tak","N":"Nie"});
        }
        let scope = match self.get("Zakres struktury").trim().to_lowercase().as_str() {
            "podstawowy" => "basic",
            "specjalistyczny" | "specajlistyczny" => "special",
            _ => bail!("Nieznany zakres pytania."),
        };
        let points = self.get("Liczba punktów");
        let points = match points.trim() {
            "1" => 1,
            "2" => 2,
            "3" => 3,
            _ => bail!("Niepoprawna liczba punktów"),
        };
        let media = self.get("Media");
        ensure!(
            !media.contains(['/', '\\', '\0']) && media != "." && media != "..",
            "Nieprawidłowa nazwa medium"
        );
        let mut q = json!({
            "id":id,"text":self.get("Pytanie"),"options":options,"answer":answer,"scope":scope,
            "points":points,"kind":kind,"media":media,"mediaFingerprint":assets.get(&media).map(String::as_str).unwrap_or("")
        });
        // Published revision identifiers use compact JSON with recursively sorted keys.
        q.sort_all_objects();
        Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(&q)?)))
    }
}

pub(super) fn revisions(
    payload: &[u8],
    assets: &HashMap<String, String>,
) -> Result<BTreeMap<i64, String>> {
    let mut book = Xlsx::new(Cursor::new(payload)).context("Nie można odczytać katalogu XLSX.")?;
    let mut incoming = BTreeMap::new();
    for sheet in ["katalog", "W trakcie weryfikacji"] {
        if sheet != "katalog" && !book.sheet_names().iter().any(|name| name == sheet) {
            continue;
        }
        let range = book
            .worksheet_range(sheet)
            .context("Brak oczekiwanego arkusza katalogu.")?;
        let mut rows = range.rows();
        let header = rows.next().context("Pusty arkusz katalogu.")?;
        let mut columns = HashMap::new();
        for (idx, cell) in header.iter().enumerate() {
            let name = cell.to_string();
            if !name.is_empty() {
                ensure!(
                    columns.insert(name, idx).is_none(),
                    "Powtórzona kolumna w {sheet}"
                );
            }
        }
        ensure!(
            REQUIRED.iter().all(|k| columns.contains_key(*k)),
            "Niepoprawne kolumny w {sheet}"
        );
        let mut seen = HashSet::new();
        for cells in rows {
            let record = Record {
                columns: &columns,
                cells,
            };
            let number = record.get("Numer pytania");
            let wording = record.get("Pytanie");
            if number.is_empty() && wording.is_empty() {
                ensure!(
                    !columns
                        .keys()
                        .any(|k| k != "Lp" && !record.get(k).is_empty()),
                    "Niekompletny wiersz w {sheet}"
                );
                continue;
            }
            ensure!(
                !wording.trim().is_empty(),
                "Niekompletny wiersz w {sheet}, nr {number}"
            );
            let id = number
                .trim()
                .parse::<i64>()
                .context("Niepoprawny numer pytania.")?;
            ensure!(
                id > 0 && id.to_string() == number.trim(),
                "Niepoprawny numer pytania {number}"
            );
            ensure!(seen.insert(id), "Powtórzony numer {id} w {sheet}");
            if sheet == "katalog"
                && record
                    .get("Kategorie")
                    .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
                    .any(|token| token.eq_ignore_ascii_case("B"))
            {
                incoming.insert(
                    id,
                    record
                        .revision(id, assets)
                        .with_context(|| format!("ID {id}"))?,
                );
            }
        }
    }
    ensure!(!incoming.is_empty(), "Brak aktywnych pytań B");
    Ok(incoming)
}

pub(super) fn differences(
    published: &BTreeMap<i64, (String, bool)>,
    incoming: &BTreeMap<i64, String>,
) -> Value {
    let mut added = vec![];
    let mut changed = vec![];
    let mut restored = vec![];
    for (id, rev) in incoming {
        match published.get(id) {
            None => added.push(id),
            Some((_, false)) => restored.push(id),
            Some((old, true)) if old != rev => changed.push(id),
            _ => {}
        }
    }
    let removed: Vec<_> = published
        .iter()
        .filter(|(id, (_, active))| *active && !incoming.contains_key(id))
        .map(|(id, _)| id)
        .collect();
    json!({"added":added,"changed":changed,"restored":restored,"removed":removed})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_revisions_using_publication_history() {
        let published = BTreeMap::from([
            (2, ("old".to_owned(), true)),
            (3, ("same".to_owned(), false)),
            (4, ("same".to_owned(), true)),
            (5, ("old".to_owned(), false)),
        ]);
        let incoming = BTreeMap::from([
            (1, "new".to_owned()),
            (2, "changed".to_owned()),
            (3, "same".to_owned()),
        ]);
        assert_eq!(
            differences(&published, &incoming),
            json!({"added":[1], "changed":[2], "restored":[3], "removed":[4]})
        );
    }
}

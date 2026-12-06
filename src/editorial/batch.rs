use super::{commands::now, explanation, validation::encode};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use regex::Regex;
use rusqlite::{Connection, TransactionBehavior, params};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
    sync::LazyLock,
    time::Instant,
};

const DEFAULT_MODEL: &str = "qwen3-vl:4b-instruct";
const ENDPOINT: &str = "http://127.0.0.1:11765/api/chat";
const STOP_WORDS: &str = "jest czy tym tej mogą może jeżeli masz sytuacji kierującego kierujący kierując pojazdu pojazdem samochodem osobowym powinieneś wymienionych poniższych postąpić odpowiedź prawo jazdy droga drodze";
static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{L}{3,}").unwrap());
static STOP: LazyLock<BTreeSet<&'static str>> =
    LazyLock::new(|| STOP_WORDS.split_whitespace().collect());

fn init(db: &Connection) -> Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS editorial_work(
         id INTEGER, rev TEXT, evidence TEXT NOT NULL, candidate TEXT, state TEXT DEFAULT 'awaiting',
         reason TEXT DEFAULT '', seconds REAL DEFAULT 0, model TEXT, processed TEXT, PRIMARY KEY(id,rev));
        CREATE TABLE IF NOT EXISTS editorial_trials(
         seq INTEGER PRIMARY KEY, id INTEGER NOT NULL, rev TEXT NOT NULL, model TEXT,
         processed TEXT NOT NULL, seconds REAL NOT NULL, evidence TEXT, candidate TEXT, state TEXT NOT NULL, reason TEXT NOT NULL);
        INSERT INTO editorial_trials(id,rev,model,processed,seconds,evidence,candidate,state,reason)
          SELECT w.id,w.rev,w.model,w.processed,w.seconds,NULL,w.candidate,w.state,w.reason
          FROM editorial_work w WHERE w.processed IS NOT NULL AND NOT EXISTS
          (SELECT 1 FROM editorial_trials t WHERE t.id=w.id AND t.rev=w.rev);")?;
    Ok(())
}

fn words(text: &str) -> BTreeSet<String> {
    WORD.find_iter(&text.to_lowercase())
        .map(|m| m.as_str())
        .filter(|w| !STOP.contains(w))
        .map(|w| w.chars().take(5).collect())
        .collect()
}

fn prepare(db: &mut Connection, data: &Path) -> Result<()> {
    let blocks: Vec<Value> = serde_json::from_slice(
        &fs::read(data.join("sources/extracts.json"))
            .context("index source documents with 'prawko sources' first")?,
    )?;
    let mut index: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, block) in blocks.iter().enumerate() {
        for word in words(
            block["text"]
                .as_str()
                .context("missing source extract text")?,
        ) {
            index.entry(word).or_default().push(i);
        }
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    {
        let mut stmt =
            tx.prepare("SELECT id,rev,text,options FROM questions WHERE active=1 ORDER BY id")?;
        let mut rows = stmt.query([])?;
        let mut upsert=tx.prepare("INSERT INTO editorial_work(id,rev,evidence) VALUES(?,?,?)
                ON CONFLICT(id,rev) DO UPDATE SET evidence=excluded.evidence WHERE editorial_work.processed IS NULL")?;
        while let Some(row) = rows.next()? {
            let mut query: String = row.get(2)?;
            let options: BTreeMap<String, String> =
                serde_json::from_str(&row.get::<_, String>(3)?)?;
            for value in options.values() {
                query.push(' ');
                query.push_str(value);
            }
            let mut scores = HashMap::new();
            for word in words(&query) {
                if let Some(matches) = index.get(&word) {
                    let weight = ((1 + blocks.len()) as f64 / (1 + matches.len()) as f64).ln();
                    for &i in matches {
                        *scores.entry(i).or_insert(0.0) += weight;
                    }
                }
            }
            let mut scored: Vec<_> = scores.into_iter().collect();
            let compare =
                |a: &(usize, f64), b: &(usize, f64)| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0));
            if scored.len() > 45 {
                scored.select_nth_unstable_by(45, compare);
                scored.truncate(45);
            }
            scored.sort_by(compare);
            let mut units = BTreeSet::new();
            let picks: Vec<_> = scored
                .iter()
                .map(|(i, _)| &blocks[*i])
                .filter(|block| units.insert((block["key"].as_str(), block["unit"].as_str())))
                .take(5)
                .cloned()
                .collect();
            upsert.execute(params![
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                encode(&Value::Array(picks))
            ])?;
        }
    }
    tx.commit()?;
    Ok(())
}

fn preview(data: &Path, rel: &str) -> Result<String> {
    let path = data.join(rel).canonicalize()?;
    ensure!(
        path.starts_with(data.canonicalize()?) && path.is_file(),
        "invalid editorial media path"
    );
    let filter = if path.extension().is_some_and(|ext| ext == "mp4") {
        let output = Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-show_entries",
                "format=duration",
                "-of",
                "csv=p=0",
            ])
            .arg(&path)
            .output()?;
        ensure!(
            output.status.success(),
            "ffprobe: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let duration: f64 = std::str::from_utf8(&output.stdout)?.trim().parse()?;
        ensure!(
            duration.is_finite() && duration > 0.0,
            "invalid video duration"
        );
        format!(
            "fps=1/{},scale=360:-2,tile=3x4",
            (duration / 12.0).max(0.04)
        )
    } else {
        "scale='min(iw,960)':-2".into()
    };
    let output = Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-v",
            "error",
            "-timelimit",
            "45",
            "-threads",
            "1",
            "-i",
        ])
        .arg(path)
        .args([
            "-filter_threads",
            "1",
            "-vf",
            &filter,
            "-frames:v",
            "1",
            "-threads",
            "1",
            "-c:v",
            "mjpeg",
            "-f",
            "image2pipe",
            "-",
        ])
        .output()?;
    ensure!(
        output.status.success() && !output.stdout.is_empty(),
        "Brak obrazu do oględzin. {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(STANDARD.encode(output.stdout))
}

fn verdict(
    q: &Value,
    sources: &[Value],
    candidate: &Value,
    choices: &serde_json::Map<String, Value>,
) -> (&'static str, &'static str) {
    if candidate["choice"] != q["answer"] {
        return (
            "needs_review",
            "Niezależna odpowiedź modelu różni się od klucza lub materiał był niejednoznaczny.",
        );
    }
    let quote = candidate["quote"].as_str().unwrap_or("").trim();
    let source = candidate["source"]
        .as_u64()
        .and_then(|i| i.checked_sub(1))
        .and_then(|i| sources.get(i as usize));
    if quote.chars().count() < 12
        || !source.is_some_and(|s| {
            s["text"]
                .as_str()
                .is_some_and(|text| text.to_lowercase().contains(&quote.to_lowercase()))
        })
    {
        return (
            "needs_review",
            "Nie potwierdzono cytatu w materiale źródłowym.",
        );
    }
    if !candidate["options"].as_object().is_some_and(|map| {
        map.len() == choices.len()
            && choices.keys().all(|key| {
                map.get(key)
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.trim().is_empty())
            })
    }) {
        return ("needs_review", "Brak uzasadnienia wszystkich opcji.");
    }
    (
        "draft",
        "Szkic do niezależnego sprawdzenia źródła oraz zgodności z obrazem.",
    )
}

fn draft(
    q: &Value,
    data: &Path,
    sources: &[Value],
    model: &str,
    endpoint: &str,
) -> Result<(Value, &'static str, String)> {
    let choices: Value =
        serde_json::from_str(q["options"].as_str().context("missing answer options")?)?;
    let options = choices.as_object().context("expected answer options")?;
    let keys: Vec<_> = options.keys().cloned().collect();
    let references = sources
        .iter()
        .enumerate()
        .map(|(i, r)| {
            format!(
                "{}. {}, {}. {}",
                i + 1,
                r["title"].as_str().unwrap_or(""),
                r["unit"].as_str().unwrap_or(""),
                r["text"].as_str().unwrap_or("")
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let prompt = format!(
        "Oceń zadanie na polskie prawo jazdy. Rozwiąż je samodzielnie po polsku na podstawie materiału i fragmentów niżej. Jeśli nie widać istotnego szczegółu lub żaden fragment nie uzasadnia odpowiedzi, wybierz ?. Podaj konkret obserwowany na materiale, numer użytego źródła i krótki dosłowny fragment źródła jako dowód. Uzasadnij każdą opcję jednym zdaniem. Film przedstawiono na kolejnych kadrach, od lewej do prawej.\n{}\n{}\n{references}",
        q["text"].as_str().context("missing question text")?,
        encode(&choices)
    );
    let variants: Vec<_> = keys
        .iter()
        .map(String::as_str)
        .chain(std::iter::once("?"))
        .collect();
    let fields = json!({"choice":{"type":"string","enum":variants},"source":{"type":"integer"},"quote":{"type":"string"},"observation":{"type":"string"},"summary":{"type":"string"},"options":{"type":"object","properties":options.keys().map(|k|(k.clone(),json!({"type":"string"}))).collect::<serde_json::Map<_,_>>(),"required":keys}});
    let mut message = json!({"role":"user","content":prompt});
    if q["media"].as_str().is_some_and(|m| !m.is_empty()) {
        message["images"] = json!([preview(
            data,
            q["path"].as_str().context("missing media path")?
        )?]);
    }
    let payload = json!({"model":model,"messages":[message],"stream":false,"format":{"type":"object","properties":fields,"required":fields.as_object().unwrap().keys().collect::<Vec<_>>()},
        "options":{"temperature":0,"seed":7,"num_ctx":8192,"num_predict":550},"keep_alive":"5m"});
    let mut child = Command::new("curl")
        .args([
            "--disable",
            "--fail",
            "--silent",
            "--show-error",
            "--noproxy",
            "*",
            "--max-time",
            "240",
            "-H",
            "Content-Type: application/json",
            "--data-binary",
            "@-",
            endpoint,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let wrote = child
        .stdin
        .take()
        .context("curl input")?
        .write_all(&serde_json::to_vec(&payload)?);
    let response = child.wait_with_output()?;
    ensure!(
        response.status.success(),
        "local model request failed: {}",
        String::from_utf8_lossy(&response.stderr).trim()
    );
    wrote?;
    let response: Value = serde_json::from_slice(&response.stdout)?;
    let candidate: Value = serde_json::from_str(
        response["message"]["content"]
            .as_str()
            .context("missing model output")?,
    )?;
    let (state, reason) = verdict(q, sources, &candidate, options);
    Ok((candidate, state, reason.into()))
}

#[derive(Default)]
struct Settings {
    limit: Option<usize>,
    ids: BTreeSet<i64>,
    retry: bool,
    model: String,
}

impl Settings {
    fn parse(args: &[String]) -> Result<Self> {
        let mut config = Self {
            model: DEFAULT_MODEL.to_owned(),
            ..Default::default()
        };
        let mut it = args.iter().peekable();
        while let Some(arg) = it.next() {
            match arg.as_str() {
                "--limit" => {
                    config.limit = Some(it.next().context("--limit requires a number")?.parse()?)
                }
                "--model" => config.model = it.next().context("--model requires a name")?.clone(),
                "--retry" => config.retry = true,
                "--ids" => {
                    while it.peek().is_some_and(|a| !a.starts_with("--")) {
                        config.ids.insert(it.next().unwrap().parse()?);
                    }
                }
                _ => bail!("unknown draft option {arg}"),
            }
        }
        ensure!(
            !config.model.trim().is_empty() && !config.model.to_lowercase().contains("cloud"),
            "Wymagany jest model lokalny."
        );
        Ok(config)
    }
}

fn process(db: &mut Connection, data: &Path, settings: Settings) -> Result<()> {
    let rows=crate::learning::rows(db,"SELECT q.id,q.rev,q.text,q.answer,q.options,q.media,w.evidence,w.state,a.path,a.status FROM editorial_work w JOIN questions q USING(id,rev)
           LEFT JOIN assets a ON a.name=q.media WHERE q.active=1 AND (? OR w.state='awaiting') ORDER BY q.id",[settings.retry])?;
    let mut count = 0;
    for q in rows {
        if settings.limit.is_some_and(|l| l > 0 && count >= l) {
            break;
        }
        let id = q["id"].as_i64().unwrap();
        let rev = q["rev"].as_str().unwrap();
        if !settings.ids.is_empty() && !settings.ids.contains(&id) {
            continue;
        }
        if settings.ids.is_empty()
            && matches!(
                explanation(db, id, rev)?["status"].as_str(),
                Some("human_reviewed" | "source_checked" | "disputed")
            )
        {
            continue;
        }
        if q["media"].as_str().is_some_and(|m| !m.is_empty())
            && (q["status"] != "ready" || q["path"].as_str().is_none_or(str::is_empty))
        {
            continue;
        }
        let start = Instant::now();
        let raw = q["evidence"].as_str().context("missing evidence")?;
        let sources: Vec<Value> = serde_json::from_str(raw)?;
        let (candidate, state, reason) = draft(&q, data, &sources, &settings.model, ENDPOINT)
            .unwrap_or_else(|e| (Value::Null, "needs_review", format!("{e:#}")));
        let timestamp = now();
        let elapsed = start.elapsed().as_secs_f64();
        let output = encode(&candidate);
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("INSERT INTO editorial_trials (id,rev,model,processed,seconds,evidence,candidate,state,reason) VALUES(?,?,?,?,?,?,?,?,?)",params![id,rev,settings.model,timestamp,elapsed,raw,output,state,reason])?;
        tx.execute("UPDATE editorial_work SET candidate=?,state=?,reason=?,seconds=?,model=?,processed=? WHERE id=? AND rev=?",params![output,state,reason,elapsed,settings.model,timestamp,id,rev])?;
        tx.commit()?;
        count += 1;
        println!("{id} {state} {reason}");
    }
    Ok(())
}

pub(super) fn run(db: &mut Connection, data: &Path, args: &[String]) -> Result<()> {
    let action = args
        .first()
        .context("expected prepare, draft, report or export")?
        .as_str();
    if action != "draft" {
        ensure!(args.len() == 1, "unexpected arguments");
    }
    let _writer = if matches!(action, "prepare" | "draft") {
        let lock = fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(data.join("editorial-batch.lock"))?;
        lock.lock()?;
        Some(lock)
    } else {
        None
    };
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    init(&tx)?;
    tx.commit()?;
    match action {
        "prepare" => prepare(db, data)?,
        "draft" => process(db, data, Settings::parse(&args[1..])?)?,
        "report" => {}
        "export" => {
            for row in crate::learning::rows(
                db,
                "SELECT w.*,q.text,q.options,q.answer,q.media FROM editorial_work w JOIN questions q USING(id,rev) WHERE q.active ORDER BY q.id",
                [],
            )? {
                println!("{}", row);
            }
            return Ok(());
        }
        _ => bail!("unknown batch action {action}"),
    }
    let states:BTreeMap<String,i64>=db.prepare("SELECT state,count(*) FROM editorial_work JOIN questions USING(id,rev) WHERE active GROUP BY state")?.query_map([],|r|Ok((r.get(0)?,r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    let (trials, seconds): (i64, f64) = db.query_row(
        "SELECT COUNT(*),COALESCE(SUM(seconds),0.0) FROM editorial_trials",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    println!(
        "{}",
        json!({"questions":states.values().sum::<i64>(),"states":states,"model_trials":trials,"model_seconds":(seconds*100.0).round()/100.0,"paid_cost_pln":0})
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_supported_independent_answer_is_a_draft() {
        let q = json!({"answer":"N"});
        let sources = [json!({"text":"Sprawdza zgodność z rzeczywistym źródłem."})];
        let choices = json!({"T":"Tak","N":"Nie"});
        let mut candidate = json!({"source":1,"choice":"N","quote":"zgodność z rzeczywistym","options":{"T":"Opis T","N":"Opis N"}});
        assert_eq!(
            verdict(&q, &sources, &candidate, choices.as_object().unwrap()).0,
            "draft"
        );
        candidate["source"] = json!(0);
        assert_eq!(
            verdict(&q, &sources, &candidate, choices.as_object().unwrap()).0,
            "needs_review"
        );
    }
    #[test]
    fn local_draft_receives_the_question_and_source_before_comparing_with_the_key() -> Result<()> {
        use std::{
            io::{BufRead, BufReader, Read},
            net::TcpListener,
        };
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let url = format!("http://{}/api/chat", listener.local_addr()?);
        let source =
            json!({"title":"Test","unit":"1","text":"Sprawdza zgodność z rzeczywistym źródłem."});
        let q = json!({"text":"Czy wolno?","answer":"N","options":"{\"T\":\"Tak\",\"N\":\"Nie\"}"});
        std::thread::scope(|scope| -> Result<()> {
            let handler=scope.spawn(||->Result<()> {
                let (mut client,_)=listener.accept()?;
                let mut reader=BufReader::new(&client);
                let mut size=None;
                loop {
                    let mut line=String::new();
                    if reader.read_line(&mut line)?==0 || line=="\r\n" {break;}
                    if let Some((name,value))=line.split_once(':') && name.eq_ignore_ascii_case("content-length") {
                        size=Some(value.trim().parse::<usize>()?);
                    }
                }
                let mut body=vec![0;size.context("missing payload")?];reader.read_exact(&mut body)?;
                let payload:Value=serde_json::from_slice(&body)?;
                assert_eq!(payload["model"],"local-model");
                assert!(payload["messages"][0]["content"].as_str().unwrap().contains("Czy wolno?"));
                assert_eq!(payload["format"]["properties"]["choice"]["enum"],json!(["T","N","?"]));
                let candidate=json!({"source":1,"choice":"T","quote":"zgodność z rzeczywistym","options":{"T":"Opis T","N":"Opis N"}});
                let response=json!({"message":{"content":candidate.to_string()}}).to_string();
                write!(client,"HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",response.len(),response)?;
                Ok(())
            });
            let (_, state, _) = draft(&q, Path::new("."), &[source], "local-model", &url)?;
            handler.join().unwrap()?;
            assert_eq!(state, "needs_review");
            Ok(())
        })
    }
}

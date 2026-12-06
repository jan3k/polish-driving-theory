use super::*;
const START: i64 = 1_796_500_000_000;

fn database() -> Result<Connection> {
    let db = Connection::open_in_memory()?;
    db.execute_batch("CREATE TABLE questions(id INTEGER PRIMARY KEY, rev TEXT, text TEXT, options TEXT,
         answer TEXT, scope TEXT, kind TEXT, points INTEGER, media TEXT, topic TEXT, issue TEXT, active INTEGER);
         CREATE TABLE assets(name TEXT PRIMARY KEY, path TEXT, status TEXT, bytes INTEGER, fingerprint TEXT, details TEXT);
         CREATE TABLE asset_versions(name TEXT, fingerprint TEXT, path TEXT);")?;
    crate::learning::init(&db)?;
    crate::editorial::init(&db)?;
    let mut id = 0;
    for (scope, quotas) in [
        ("basic", [(3, 10), (2, 6), (1, 4)]),
        ("special", [(3, 6), (2, 4), (1, 2)]),
    ] {
        for (p, n) in quotas {
            for _ in 0..n + 1 {
                id += 1;
                let (kind, options, answer) = if scope == "basic" {
                    ("TN", json!({"T":"Tak","N":"Nie"}), "T")
                } else {
                    ("ABC", json!({"A":"a","B":"b","C":"c"}), "A")
                };
                db.execute(
                    "INSERT INTO questions VALUES(?,'v1','Treść',?,?,?,?,?,'','Temat','',1)",
                    params![id, options.to_string(), answer, scope, kind, p],
                )?;
            }
        }
    }
    db.execute(
        "UPDATE questions SET topic=CASE WHEN id%3=0 THEN 'Y' ELSE 'X' END",
        [],
    )?;
    Ok(db)
}

fn create(db: &Connection, c: Value) -> Result<Value> {
    handle_at(db, "POST", "/api/sessions", &c, START)
}

fn read(db: &Connection, s: &Value, now: i64) -> Result<Value> {
    handle_at(
        db,
        "GET",
        &format!("/api/sessions/{}", s["id"].as_str().unwrap()),
        &json!({}),
        now,
    )
}

fn send(db: &Connection, s: &Value, mut body: Value, now: i64) -> Result<Value> {
    body["position"] = s["position"].clone();
    body["round"] = s["round"].clone();
    handle_at(
        db,
        "POST",
        &format!("/api/sessions/{}/event", s["id"].as_str().unwrap()),
        &body,
        now,
    )
}

fn event(db: &Connection, s: &Value, action: &str, now: i64) -> Result<Value> {
    send(db, s, json!({"action":action}), now)
}

#[test]
fn exam_has_official_quotas_and_68_point_pass_threshold() -> Result<()> {
    for target in [67, 68] {
        let db = database()?;
        db.execute_batch(
            "UPDATE questions SET issue='sprzeczność' WHERE id=1;
                          UPDATE questions SET media='missing.wmv' WHERE id=12;",
        )?;
        let mut s = create(&db, json!({"mode":"exam"}))?;
        let mut lose = 74 - target;
        let mut counts = HashMap::<(String, i64), usize>::new();
        for index in 0..32 {
            let q = s["question"].clone();
            let basic = index < 20;
            let scope = if basic { "basic" } else { "special" };
            let points = q["points"].as_i64().unwrap();
            assert_eq!(q["scope"], scope);
            assert_eq!(q["media"], "");
            assert_eq!(q["issue"], "");
            *counts.entry((scope.to_owned(), points)).or_default() += 1;
            assert!(q.get("answer").is_none());
            assert!(s["feedback"].is_null());
            s = event(&db, &s, "ready", START)?;
            if basic {
                assert_eq!(s["phase"], "read");
                s = event(&db, &s, "start", START)?;
            }
            let choice = if points <= lose {
                lose -= points;
                if basic { "N" } else { "C" }
            } else if basic {
                "T"
            } else {
                "A"
            };
            s = send(&db, &s, json!({"action":"select","choice":choice}), START)?;
            s = event(&db, &s, "submit", START)?;
        }
        assert_eq!(counts[&("basic".to_owned(), 3)], 10);
        assert_eq!(counts[&("basic".to_owned(), 2)], 6);
        assert_eq!(counts[&("basic".to_owned(), 1)], 4);
        assert_eq!(counts[&("special".to_owned(), 3)], 6);
        assert_eq!(counts[&("special".to_owned(), 2)], 4);
        assert_eq!(counts[&("special".to_owned(), 1)], 2);
        assert_eq!(s["status"], "finished");
        assert_eq!(s["result"]["maxScore"], 74);
        assert_eq!(s["result"]["score"], target);
        assert_eq!(s["result"]["passed"], target == 68);
    }
    Ok(())
}

#[test]
fn exam_timeouts_and_media_failures_do_not_grade_undelivered_video() -> Result<()> {
    let db = database()?;
    let s = create(&db, json!({"mode":"exam"}))?;
    let s = event(&db, &s, "ready", START)?;
    let s = read(&db, &s, START + 35_000)?;
    assert_eq!(s["phase"], "loading");
    assert_eq!(s["position"], 2);
    assert_eq!(dashboard(&db)?["solved"], 0);
    let done = read(&db, &s, START + 25 * 60_000)?;
    assert_eq!(done["result"]["items"].as_array().unwrap().len(), 32);
    assert_eq!(dashboard(&db)?["solved"], 1);
    assert_eq!(done["result"]["maxScore"], 74);
    assert_eq!(done["result"]["score"], 0);
    db.execute("DELETE FROM study_attempt", [])?;
    db.execute_batch(r#"INSERT INTO assets VALUES ('a b.wmv','video.mp4','ready',10,'v','{"web":{"duration":12}}');
          INSERT INTO asset_versions VALUES ('a b.wmv','v','video.mp4'); UPDATE questions SET media='a b.wmv';"#)?;
    for scenario in ["never_started", "stalled", "late_error"] {
        let mut s = create(&db, json!({"mode":"exam"}))?;
        assert_eq!(s["question"]["mediaUrl"], "/media/a%20b.wmv?v=v");
        s = event(&db, &s, "ready", START)?;
        s = event(&db, &s, "start", START)?;
        assert_eq!(event(&db, &s, "videoEnded", START)?["phase"], "media");
        if scenario != "never_started" {
            s = event(&db, &s, "videoPlaying", START)?;
        }
        if scenario == "late_error" {
            s = event(&db, &s, "videoEnded", START + 12_000)?;
            assert_eq!(s["phase"], "answer");
            assert_eq!(s["deadline"], START + 12_000 + 15_000);
            s = event(&db, &s, "mediaError", START + 45_000)?;
        } else {
            s = read(&db, &s, START + 30_000)?;
        }
        assert_eq!(s["status"], "technical");
        assert!(s["result"].is_null() && s["examDeadline"].is_null());
        assert!(event(&db, &s, "finish", START + 46_000).is_err());
    }
    let attempts: i64 = db.query_row("SELECT COUNT(*) FROM study_attempt", [], |r| r.get(0))?;
    assert_eq!(attempts, 0);
    Ok(())
}

#[test]
fn exam_playback_rate_preserves_media_progress_and_exam_deadlines() -> Result<()> {
    let db = database()?;
    db.execute_batch(r#"INSERT INTO assets VALUES ('film.wmv','film.mp4','ready',10,'v','{"web":{"duration":12}}');
          INSERT INTO asset_versions VALUES ('film.wmv','v','film.mp4'); UPDATE questions SET media='film.wmv';"#)?;
    let exam = create(&db, json!({"mode":"exam"}))?;
    db.execute(
        "UPDATE study_session SET config=json_remove(config,'$.playbackRate')",
        [],
    )?;
    assert_eq!(read(&db, &exam, START)?["playbackRate"], 1.0);
    let mut s = event(&db, &exam, "ready", START)?;
    let rate = |value| json!({"action":"playbackRate","playbackRate":value});
    assert!(send(&db, &s, rate(0.0), START).is_err());
    s = send(&db, &s, rate(2.0), START)?;
    s = event(&db, &s, "start", START)?;
    s = event(&db, &s, "videoPlaying", START)?;
    assert_eq!(s["deadline"], START + 6_000 + VIDEO_GRACE_MS);
    s = send(&db, &s, rate(0.5), START + 2_000)?;
    assert_eq!(s["mediaStartedAt"], START - 6_000);
    assert_eq!(s["deadline"], START + 18_000 + VIDEO_GRACE_MS);
    assert_eq!(read(&db, &s, START + 14_000)?["phase"], "media");
    assert_eq!(
        event(&db, &s, "videoEnded", START + 15_000)?["phase"],
        "media"
    );
    s = event(&db, &s, "videoEnded", START + 18_000)?;
    assert_eq!(s["phase"], "answer");
    assert_eq!(s["deadline"], START + 33_000);
    assert_eq!(s["examDeadline"], START + 25 * 60_000);
    s = event(&db, &s, "submit", START + 19_000)?;
    s = event(&db, &s, "ready", START + 19_000)?;
    s = event(&db, &s, "start", START + 19_000)?;
    s = event(&db, &s, "videoPlaying", START + 19_000)?;
    assert_eq!(s["playbackRate"], 0.5);
    assert_eq!(s["deadline"], START + 19_000 + 24_000 + VIDEO_GRACE_MS);
    s = send(&db, &s, rate(0.25), START + 46_000)?;
    assert_eq!(s["deadline"], START + 48_000);
    assert_eq!(read(&db, &s, START + 48_001)?["status"], "technical");
    assert_eq!(create(&db, json!({"mode":"exam"}))?["playbackRate"], 1.0);
    Ok(())
}

#[test]
fn study_can_select_or_submit_before_video_loads_without_changing_exam_or_image_rules() -> Result<()>
{
    let db = database()?;
    db.execute_batch(
        "INSERT INTO assets VALUES ('film.wmv','film.mp4','ready',10,'v','{}');
        INSERT INTO asset_versions VALUES ('film.wmv','v','film.mp4');
        UPDATE questions SET media='film.wmv';",
    )?;
    let early = json!({"action":"select", "choice":"T", "beforeVideo":true});
    let quick = json!({"action":"submit", "choice":"N", "beforeVideo":true});
    for mode in ["study", "mastery"] {
        let s = create(&db, json!({"mode":mode, "ids":[1], "timed":true}))?;
        let wait = send(&db, &s, json!({"action":"select", "choice":"T"}), START)?;
        assert_eq!(wait["phase"], "loading");
        assert!(wait["selected"].is_null() && wait["deadline"].is_null());
        let chosen = send(&db, &s, early.clone(), START + 10_000)?;
        assert_eq!(chosen["phase"], "answer");
        assert_eq!(chosen["selected"], "T");
        assert_eq!(read(&db, &chosen, START + 11_000)?["selected"], "T");
        let loaded = event(&db, &chosen, "ready", START + 12_000)?;
        assert_eq!(loaded["deadline"], chosen["deadline"]);
        let answer = event(&db, &loaded, "submit", START + 13_000)?;
        assert_eq!(answer["feedback"]["correct"], true);
        let late = event(&db, &answer, "mediaError", START + 15_000)?;
        assert_eq!(late["phase"], "feedback");
        assert_eq!(
            event(&db, &late, "submit", START + 16_000)?["feedback"],
            answer["feedback"]
        );
        let s = create(&db, json!({"mode":mode, "ids":[1,2]}))?;
        let blocked = send(&db, &s, json!({"action":"submit","choice":"N"}), START)?;
        assert_eq!(blocked["phase"], "loading");
        let submitted = send(&db, &s, quick.clone(), START)?;
        assert_eq!(submitted["phase"], "feedback");
        assert_eq!(submitted["feedback"]["selected"], "N");
        assert_eq!(submitted["feedback"]["correct"], false);
        assert_eq!(
            send(&db, &s, quick.clone(), START)?["feedback"],
            submitted["feedback"]
        );
        let next = event(&db, &submitted, "next", START)?;
        let stale = send(&db, &s, quick.clone(), START)?;
        assert_eq!(next["position"], 2);
        assert_eq!(stale["phase"], "loading");
        assert!(stale["selected"].is_null());
    }
    let attempts: i64 = db.query_row("SELECT COUNT(*) FROM study_attempt", [], |r| r.get(0))?;
    assert_eq!(attempts, 4);
    let exam = create(&db, json!({"mode":"exam"}))?;
    assert_eq!(send(&db, &exam, early.clone(), START)?["phase"], "loading");
    assert_eq!(send(&db, &exam, quick.clone(), START)?["phase"], "loading");
    db.execute_batch(
        "INSERT INTO assets VALUES ('photo.jpg','photo.jpg','ready',10,'v','{}');
        INSERT INTO asset_versions VALUES ('photo.jpg','v','photo.jpg');
        UPDATE questions SET media='photo.jpg' WHERE id=1;",
    )?;
    let image = create(&db, json!({"ids":[1]}))?;
    assert_eq!(send(&db, &image, early, START)?["phase"], "loading");
    assert_eq!(send(&db, &image, quick, START)?["phase"], "loading");
    Ok(())
}

#[test]
fn mastery_repeats_uncertain_and_incorrect_answers_and_preserves_first_round() -> Result<()> {
    let db = database()?;
    let mut s = create(&db, json!({"mode":"mastery","ids":[1,2]}))?;
    for (round, choice, confidence) in [
        (1, "T", "uncertain"),
        (1, "N", "sure"),
        (2, "T", "sure"),
        (2, "T", "sure"),
    ] {
        assert_eq!(s["round"], round);
        s = event(&db, &s, "ready", START)?;
        let answered = send(
            &db,
            &s,
            json!({"action":"submit","choice":choice,"confidence":confidence}),
            START,
        )?;
        assert_eq!(answered["phase"], "feedback");
        s = event(&db, &answered, "next", START)?;
        assert_eq!(
            event(&db, &answered, "next", START)?["position"],
            s["position"]
        );
    }
    assert_eq!(s["result"]["firstRound"], json!({"correct":1,"total":2}));
    assert_eq!(s["result"]["correct"], 3);
    assert_eq!(s["result"]["total"], 4);
    Ok(())
}

fn request(db: &Connection, method: &str, path: &str, body: Value) -> Result<Value> {
    let tx = db.unchecked_transaction()?;
    let result = crate::learning::handle(&tx, method, path, &body, &HashMap::new())?;
    tx.commit()?;
    Ok(result)
}
fn dashboard(db: &Connection) -> Result<Value> {
    request(db, "GET", "/api/dashboard", json!({}))
}

#[test]
fn hints_share_vetted_cues_online_and_offline_without_disclosing_the_solution() -> Result<()> {
    let db = database()?;
    db.execute_batch(
        r#"INSERT INTO assets VALUES ('a.wmv','a.mp4','ready',10,'v','{"web":{"duration":12}}');
          INSERT INTO asset_versions VALUES ('a.wmv','v','a.mp4');
          UPDATE questions SET media='a.wmv',topic='Tramwaje' WHERE id=1;"#,
    )?;
    let mut record = json!({"status":"source_checked","rev":"v1","timestamp_seconds":8.9,
        "unit":"art. 26 ust. 6","url":"https://api.sejm.gov.pl/eli/acts/DU/1997/602/text/U/D19970602Lj.pdf",
        "summary":"Rozwiązanie z klucza.","options":{"T":"Uzasadnienie wyboru."}});
    db.execute(
        "INSERT INTO editorial_history(id,rev,payload,digest,saved_at) VALUES(1,'v1',?,?,'now')",
        params![record.to_string(), "0".repeat(64)],
    )?;
    let config = json!({"ids":[1],"autoHints":true});
    let state = create(&db, config.clone())?;
    let pack = request(&db, "POST", "/api/offline/pack", config)?;
    let hint = state["question"]["hint"].as_str().unwrap();
    assert_eq!(hint, pack["items"][0]["question"]["hint"]);
    assert!(hint.starts_with("Przyjrzyj się sytuacji w chwili 0:08,9"));
    assert!(hint.contains("art. 26 ust. 6 (Prawo o ruchu drogowym)"));
    assert!(!hint.contains("Rozwiązanie") && !hint.contains("Uzasadnienie"));
    let q = json!({"rev":"v1","topic":"Tramwaje","media":"a.wmv","durationMs":12000});
    for (field, value) in [("status", "disputed"), ("status", "draft"), ("rev", "old")] {
        let mut unverified = record.clone();
        unverified[field] = json!(value);
        assert_eq!(study_hint(&q, &unverified), topic_hint(&q));
    }
    record["status"] = json!("human_reviewed");
    record["timestamp_seconds"] = json!(15);
    record["unit"] = json!("art. 26 ust. 6 — wskazanie odpowiedzi");
    assert_eq!(study_hint(&q, &record), topic_hint(&q));
    db.execute("DROP TABLE editorial_history", [])?;
    assert_eq!(
        read(&db, &state, START)?["question"]["hint"],
        topic_hint(&q)
    );
    Ok(())
}

#[test]
fn hints_are_scoped_to_the_current_practice_item_and_survive_resume() -> Result<()> {
    let db = database()?;
    let session = create(&db, json!({"ids":[1,2],"autoHints":true,"timed":true}))?;
    assert!(session["question"]["hint"].is_string());
    assert_eq!(session["hinted"], false);
    let ready = event(&db, &session, "ready", START)?;
    let shown = event(&db, &ready, "hintShown", START + 15_000)?;
    assert_eq!(shown["phase"], "answer");
    assert!(shown["selected"].is_null());
    assert_eq!(read(&db, &shown, START + 16_000)?["hinted"], true);
    assert_eq!(
        event(&db, &shown, "hintShown", START + 16_000)?["deadline"],
        ready["deadline"]
    );
    let graded = send(
        &db,
        &shown,
        json!({"action":"submit","choice":"T"}),
        START + 17_000,
    )?;
    assert_eq!(graded["feedback"]["correct"], true);
    let next = event(&db, &graded, "next", START + 18_000)?;
    assert_eq!(next["hinted"], false);
    assert_eq!(
        event(&db, &shown, "hintShown", START + 18_000)?["hinted"],
        false
    );
    let next = event(&db, &next, "ready", START + 18_000)?;
    send(
        &db,
        &next,
        json!({"action":"submit","choice":"T","hinted":true}),
        START + 34_000,
    )?;
    let aided: i64 = db.query_row(
        "SELECT COUNT(*) FROM study_attempt WHERE hinted=1 AND correct=1",
        [],
        |r| r.get(0),
    )?;
    assert_eq!(aided, 2);
    let disabled = create(&db, json!({"ids":[1]}))?;
    assert!(disabled["question"].get("hint").is_none());
    let disabled = event(&db, &disabled, "ready", START)?;
    event(&db, &disabled, "hintShown", START + 16_000)?;
    send(
        &db,
        &disabled,
        json!({"action":"submit","choice":"T","hinted":true}),
        START + 16_001,
    )?;
    let hinted: bool = db.query_row(
        "SELECT hinted FROM study_attempt WHERE sid=?",
        [disabled["id"].as_str().unwrap()],
        |r| r.get(0),
    )?;
    assert!(!hinted);
    let exam = create(&db, json!({"mode":"exam","autoHints":true}))?;
    let exam = event(&db, &exam, "ready", START)?;
    let exam = event(&db, &exam, "start", START)?;
    let exam = event(&db, &exam, "hintShown", START + 1000)?;
    assert!(exam["question"].get("hint").is_none() && exam.get("hinted").is_none());
    Ok(())
}

#[test]
fn clearing_confirmed_sessions_preserves_attempts_results_and_new_sessions() -> Result<()> {
    let db = database()?;
    let completed = create(&db, json!({"mode":"exam"}))?;
    let completed = event(&db, &completed, "ready", START)?;
    let completed = event(&db, &completed, "start", START)?;
    let completed = send(
        &db,
        &completed,
        json!({"action":"submit","choice":"T"}),
        START,
    )?;
    let completed = event(&db, &completed, "finish", START)?;
    let study = create(&db, json!({"ids":[1,2]}))?;
    let study = event(&db, &study, "ready", START)?;
    let study = send(&db, &study, json!({"action":"submit","choice":"T"}), START)?;
    let mastery = create(&db, json!({"mode":"mastery","ids":[1]}))?;
    let exam = create(&db, json!({"mode":"exam"}))?;
    let exam = event(&db, &exam, "ready", START)?;
    let exam = event(&db, &exam, "start", START)?;
    let exam = send(&db, &exam, json!({"action":"submit","choice":"T"}), START)?;
    let interrupted = create(&db, json!({"mode":"exam"}))?;
    db.execute("UPDATE study_item SET snapshot=json_set(snapshot,'$.media','missing.wmv') WHERE sid=? AND pos=1", [interrupted["id"].as_str()])?;
    assert_eq!(
        event(&db, &interrupted, "mediaError", START)?["status"],
        "technical"
    );
    let before = dashboard(&db)?;
    let ids = &before["clearableSessionIds"];
    assert_eq!(before["openSessions"].as_array().unwrap().len(), 3);
    assert_eq!(ids.as_array().unwrap().len(), 4);
    let just_finished = event(&db, &mastery, "finish", START)?;
    let new_session = create(&db, json!({"ids":[1]}))?;
    let older_backup = request(&db, "GET", "/api/backup", json!({}))?;
    let payload = json!({"ids":ids});
    assert!(request(&db, "POST", "/api/sessions/clear", json!({})).is_err());
    assert_eq!(
        request(&db, "POST", "/api/sessions/clear", payload.clone())?["cleared"],
        3
    );
    assert_eq!(
        request(&db, "POST", "/api/sessions/clear", payload)?["cleared"],
        0
    );
    assert!(event(&db, &study, "next", START).is_err());
    assert!(read(&db, &exam, START).is_err());
    assert_eq!(
        read(&db, &mastery, START)?["result"],
        just_finished["result"]
    );
    let after = dashboard(&db)?;
    assert_eq!(after["clearableSessionIds"], json!([new_session["id"]]));
    assert_eq!(after["exams"], before["exams"]);
    assert_eq!(read(&db, &completed, START)?["result"], completed["result"]);
    let backup = request(&db, "GET", "/api/backup", json!({}))?;
    assert_eq!(
        backup["tables"]["study_attempt"],
        older_backup["tables"]["study_attempt"]
    );
    assert!(
        backup["tables"]["study_item"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["sid"] == exam["id"] && i["submitted"].is_i64())
    );
    request(&db, "POST", "/api/restore", older_backup.clone())?;
    assert_eq!(
        dashboard(&db)?["clearableSessionIds"],
        after["clearableSessionIds"]
    );
    let restored = database()?;
    request(&restored, "POST", "/api/restore", older_backup)?;
    request(&restored, "POST", "/api/restore", backup.clone())?;
    let imported = request(&restored, "GET", "/api/backup", json!({}))?;
    for (table, expected) in backup["tables"].as_object().unwrap() {
        let rows = imported["tables"][table].as_array().unwrap();
        let expected = expected.as_array().unwrap();
        assert_eq!(rows.len(), expected.len(), "{table}");
        assert!(expected.iter().all(|row| rows.contains(row)), "{table}");
    }
    Ok(())
}

#[test]
fn sets_are_complete_unique_and_topic_balanced() -> Result<()> {
    use std::collections::BTreeSet;
    let db = database()?;
    let mut c = config(&json!({"order":"ordered","count":"all","topics":["X","Y","X"]}))?;
    let questions = pool(&db, &c)?;
    let ids = |qs: &[Value]| -> Vec<i64> { qs.iter().map(|q| q["id"].as_i64().unwrap()).collect() };
    let ordered = ids(&queue(&c, questions.clone())?);
    assert_eq!(ordered, (1..=questions.len() as i64).collect::<Vec<_>>());
    c["order"] = json!("random");
    let shuffled = ids(&queue(&c, questions.clone())?);
    assert_eq!(shuffled.len(), ordered.len());
    assert_eq!(
        shuffled.into_iter().collect::<BTreeSet<_>>(),
        ordered.into_iter().collect()
    );
    c["order"] = json!("balanced");
    c["count"] = json!(10);
    let balanced = queue(&c, questions.clone())?;
    assert_eq!(balanced.len(), 10);
    assert_eq!(balanced.iter().filter(|q| q["topic"] == "X").count(), 5);
    c["count"] = json!(100);
    assert!(queue(&c, questions.clone()).is_err());
    let count = request(&db, "POST", "/api/pool", json!({"topics":["Y","Y"]}))?;
    assert_eq!(count["available"], questions.len() / 3);
    Ok(())
}

#[test]
fn selection_resume_marks_feedback_and_stale_event_retries() -> Result<()> {
    let db = database()?;
    let mut s = create(&db, json!({"count":2}))?;
    assert!(s["question"].get("answer").is_none());
    assert!(s["feedback"].is_null());
    request(
        &db,
        "POST",
        "/api/question/1",
        json!({"note":"Moja uwaga","bookmarked":true}),
    )?;
    s = event(&db, &s, "ready", START)?;
    send(&db, &s, json!({"action":"select","choice":"N"}), START)?;
    s = read(&db, &s, START)?;
    assert_eq!(s["selected"], "N");
    assert_eq!(s["question"]["note"], "Moja uwaga");
    s = send(
        &db,
        &s,
        json!({"action":"submit","choice":"T","confidence":"guess"}),
        START,
    )?;
    assert_eq!(s["feedback"]["answer"], "T");
    assert_eq!(s["feedback"]["correct"], true);
    assert!(s["feedback"]["explanation"].is_object());
    assert_eq!(
        send(&db, &s, json!({"action":"submit","choice":"N"}), START)?["feedback"],
        s["feedback"]
    );
    for _ in 0..2 {
        assert_eq!(event(&db, &s, "next", START)?["position"], 2);
    }
    assert_eq!(dashboard(&db)?["guessed"], 1);
    assert_eq!(
        request(&db, "POST", "/api/pool", json!({"state":"bookmarked"}))?["available"],
        1
    );
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM study_attempt", [], |r| r
            .get::<_, usize>(0))?,
        1
    );
    Ok(())
}

#[test]
fn interrupted_learning_restores_from_legacy_backup_and_can_skip_without_score() -> Result<()> {
    let db = database()?;
    db.execute("UPDATE questions SET media='missing.wmv' WHERE id=2", [])?;
    let earlier = create(&db, json!({"ids":[1]}))?;
    let mut s = handle_at(
        &db,
        "POST",
        "/api/sessions",
        &json!({"ids":[1,2]}),
        START + 1000,
    )?;
    s = event(&db, &s, "ready", START + 1000)?;
    s = send(
        &db,
        &s,
        json!({"action":"submit","choice":"T"}),
        START + 1000,
    )?;
    s = event(&db, &s, "next", START + 1000)?;
    assert_eq!(s["question"]["mediaReady"], false);
    assert!(event(&db, &s, "ready", START + 1000).is_err());
    s = event(&db, &s, "mediaError", START + 1000)?;
    assert_eq!(s["phase"], "technical");
    assert!(s["deadline"].is_null());
    let mut saved = request(&db, "GET", "/api/backup", json!({}))?;
    for row in saved["tables"]["study_session"].as_array_mut().unwrap() {
        row.as_object_mut().unwrap().remove("media_started");
    }
    db.execute_batch("DELETE FROM study_session; DELETE FROM study_item;")?;
    request(&db, "POST", "/api/restore", saved)?;
    let d = dashboard(&db)?;
    assert_eq!(d["activeSession"]["id"], s["id"]);
    assert!(
        d["openSessions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["id"] == earlier["id"])
    );
    let finished = event(&db, &s, "skip", START + 1001)?;
    assert_eq!(finished["result"]["total"], 1);
    assert_eq!(finished["result"]["correct"], 1);
    let d = dashboard(&db)?;
    assert_eq!(d["activeSession"]["id"], earlier["id"]);
    assert_eq!(d["wrong"], 0);
    Ok(())
}

#[test]
fn backups_from_same_millisecond_merge_later_selection() -> Result<()> {
    let db = database()?;
    let mut s = create(&db, json!({"ids":[1]}))?;
    s = event(&db, &s, "ready", START)?;
    let before = request(&db, "GET", "/api/backup", json!({}))?;
    send(&db, &s, json!({"action":"select","choice":"N"}), START)?;
    let after = request(&db, "GET", "/api/backup", json!({}))?;
    let updated = |backup: &Value| {
        backup["tables"]["study_session"][0]["updated"]
            .as_i64()
            .unwrap()
    };
    assert!(updated(&after) > updated(&before));
    db.execute_batch("DELETE FROM study_item; DELETE FROM study_session;")?;
    request(&db, "POST", "/api/restore", before)?;
    request(&db, "POST", "/api/restore", after)?;
    assert_eq!(read(&db, &s, START)?["selected"], "N");
    Ok(())
}

#[test]
fn mastery_counts_distinct_days_and_retains_historical_question_after_revision() -> Result<()> {
    let db = database()?;
    const DAY: i64 = 86_400_000;
    let first = now_ms() - 12 * DAY;
    let mut old = Value::Null;
    for (offset, mastered) in [(0, 0), (0, 0), (1, 0), (2, 1)] {
        let clock = first + offset * DAY;
        let s = handle_at(&db, "POST", "/api/sessions", &json!({"ids":[1]}), clock)?;
        let s = event(&db, &s, "ready", clock)?;
        old = send(
            &db,
            &s,
            json!({"action":"submit","choice":"T","confidence":"sure"}),
            clock,
        )?;
        assert_eq!(dashboard(&db)?["mastered"], mastered);
    }
    assert_eq!(dashboard(&db)?["due"], 1);
    db.execute("UPDATE questions SET rev='nowa', answer='N' WHERE id=1", [])?;
    let d = dashboard(&db)?;
    assert_eq!(d["changed"], 1);
    assert_eq!(d["solved"], 0);
    assert_eq!(read(&db, &old, now_ms())?["feedback"]["answer"], "T");
    Ok(())
}

#[test]
fn progress_import_merges_attempts_preserves_newer_cursor_and_rejects_bad_scores() -> Result<()> {
    let db = database()?;
    let s = create(&db, json!({"ids":[1,2]}))?;
    let s = event(&db, &s, "ready", START)?;
    let s = send(&db, &s, json!({"action":"submit","choice":"T"}), START)?;
    request(
        &db,
        "POST",
        "/api/question/1",
        json!({"bookmarked":true,"note":"A"}),
    )?;
    let backup = request(&db, "GET", "/api/backup", json!({}))?;
    event(&db, &s, "next", START + 1000)?;
    request(&db, "POST", "/api/restore", backup.clone())?;
    assert_eq!(read(&db, &s, START + 1000)?["position"], 2);
    db.execute("DELETE FROM study_attempt", [])?;
    request(&db, "POST", "/api/restore", backup.clone())?;
    let d = dashboard(&db)?;
    assert_eq!(d["solved"], 1);
    assert_eq!(d["bookmarked"], 1);
    let mut invalid = backup;
    invalid["tables"]["study_attempt"][0]["correct"] = json!(20);
    assert!(request(&db, "POST", "/api/restore", invalid).is_err());
    assert_eq!(dashboard(&db)?["solved"], 1);
    Ok(())
}

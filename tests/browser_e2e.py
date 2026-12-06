"""Ścieżki E2E na izolowanej kopii lokalnego katalogu; uruchom bezpośrednio.

python tests/browser_e2e.py --browser webkit
python tests/browser_e2e.py --browser chromium --executable '/ścieżka/do/chrome'
"""
import argparse
import contextlib
import json
import os
from pathlib import Path
import shutil
import sqlite3
import tempfile
import time

from playwright.sync_api import sync_playwright, expect
import rust_server


ROOT = Path(__file__).resolve().parents[1]


def copy_data(source, target):
    """SQLite backup obejmuje WAL. Twarde dowiązania wskazują niezmienne pliki mediów."""
    with contextlib.closing(sqlite3.connect(source / "prawko.sqlite")) as db:
        with contextlib.closing(sqlite3.connect(target / "prawko.sqlite")) as copied:
            db.backup(copied)
            paths = copied.execute("SELECT DISTINCT path FROM asset_versions WHERE path IS NOT NULL")
            for (relative,) in paths:
                src = source / relative
                dst = target / relative
                if relative and src.is_file() and not dst.exists():
                    dst.parent.mkdir(parents=True, exist_ok=True)
                    try:
                        os.link(src, dst)
                    except OSError:
                        shutil.copyfile(src, dst)
    for name in ("source-check.json", "import-report.json", "media-report.json"):
        if (source / name).is_file():
            shutil.copyfile(source / name, target / name)


def wait_js(page, expression, arg=None, timeout=20):
    # WebKit wykonuje wait_for_function przez eval blokowany przez CSP aplikacji.
    until = time.monotonic() + timeout
    while time.monotonic() < until:
        if page.evaluate(expression, arg):
            return
        page.wait_for_timeout(100)
    raise AssertionError(f"Warunek przeglądarkowy nie zaszedł: {expression}")


def check_enlarged_video(page, paused):
    video = page.locator("#question-media")
    before = video.evaluate("m => { window.observedVideo = m; return m.currentTime }")
    page.get_by_role("button", name="Powiększ film").click()
    close = page.get_by_role("button", name="Zmniejsz film")
    expect(close).to_be_visible()
    assert video.evaluate("(m,paused) => m === window.observedVideo && m.paused === paused", paused)
    assert page.locator("#media-box").evaluate("b => b.getBoundingClientRect().width >= innerWidth - 2")
    if not paused:
        wait_js(page, "t => document.querySelector('video').currentTime >= t + .2", arg=before)
    close.click()
    after = video.evaluate("m => m.currentTime")
    assert video.evaluate("(m,paused) => m === window.observedVideo && m.paused === paused", paused)
    if paused:
        assert abs(after - before) < .15
    else:
        assert after >= before


def check_editor(page, url, target, token):
    writes = []
    def monitor(request):
        if request.method == "POST" and request.url.endswith("/api/admin/explanation"):
            writes.append(request)
    page.on("request", monitor)
    try:
        for pattern, tag in (("%.jp%", "img"), ("%.wmv", "video")):
            with contextlib.closing(sqlite3.connect(target / "prawko.sqlite")) as db:
                row = db.execute("""SELECT q.id FROM questions q
                    JOIN editorial_work w USING(id,rev) JOIN assets a ON a.name=q.media
                    WHERE q.active AND a.status='ready' AND lower(q.media) LIKE ?
                      AND json_type(w.candidate)='object' AND json_array_length(w.evidence)>0
                      AND EXISTS(SELECT 1 FROM editorial_history h WHERE h.id=q.id AND h.rev=q.rev)
                    ORDER BY q.id LIMIT 1""", (pattern,)).fetchone()
                assert row, "Brak rzeczywistego szkicu i opracowania do testu interfejsu."
            qid = row[0]
            endpoint = url + f"/api/admin/question?id={qid}"
            headers = {"X-Admin-Token": token}
            assert page.request.get(endpoint).status == 403
            data = page.request.get(endpoint, headers=headers).json()
            old, work = data["explanation"], data["work"]
            page.get_by_label("Numer pytania w katalogu MI").fill(str(qid))
            page.get_by_role("button", name="Otwórz pytanie").click()
            expect(page.locator(".editor-question h2")).to_have_text(data["question"]["text"])
            media = page.locator(".editor-media " + tag)
            expect(media).to_be_visible()
            if tag == "img":
                wait_js(page, "document.querySelector('.editor-media img')?.naturalWidth > 0")
            else:
                wait_js(page, "document.querySelector('.editor-media video')?.readyState >= 1")
                assert media.evaluate("m => m.controls && m.duration > 0")
            assert media.evaluate("m => getComputedStyle(m).objectFit === 'contain'")
            summary = page.get_by_label("Uzasadnienie odpowiedzi z klucza MI")
            status = page.get_by_label("Stan opracowania")
            expect(summary).to_have_value(old["summary"])
            page.locator("details.evidence summary").first.click()
            expect(page.locator("details.evidence blockquote").first).to_have_text(work["evidence"][0]["text"])
            page.get_by_role("button", name="Wstaw dane źródła do edytora").first.click()
            expect(page.get_by_label("Tytuł źródła")).to_have_value(work["evidence"][0]["title"])
            expect(status).to_have_value("draft")
            page.get_by_role("button", name="Wczytaj bieżące opracowanie do edytora").click()
            expect(status).to_have_value(old["status"])
            page.get_by_role("button", name="Wczytaj szkic do edytora").click()
            expect(summary).to_have_value(work["candidate"]["summary"])
            expect(status).to_have_value("draft")
            for key, text in work["candidate"]["options"].items():
                expect(page.get_by_label("Uzasadnienie opcji " + key, exact=True)).to_have_value(text)
            assert page.request.get(endpoint, headers=headers).json()["explanation"] == old
            assert not writes
            if tag == "video":
                # Zapis tylko na tymczasowej kopii. Serwerowy klucz i prywatny rekord nie zmieniają się.
                page.get_by_role("button", name="Zatwierdź i zapisz opracowanie").click()
                expect(page.locator("#toast")).to_contain_text("Zapisano opracowanie")
                expect(summary).to_have_value(work["candidate"]["summary"])
                after = page.request.get(endpoint, headers=headers).json()
                assert after["work"] == work and after["explanation"]["status"] == "draft"
                assert after["explanation"]["answer"] == data["question"]["answer"]
                assert len(writes) == 1
            assert page.evaluate("document.documentElement.scrollWidth <= window.innerWidth")
            print(f"Warsztat: {qid}, {tag}, źródło, bieżące opracowanie i prywatny szkic OK")
    finally:
        page.remove_listener("request", monitor)


def check_admin(page, url, target):
    assert page.request.get(url + "/api/admin/report").status == 403
    assert page.request.post(url + "/api/admin/check", data={}).status == 403
    page.goto(url + "/#/admin")
    field = page.get_by_label("Token administratora")
    field.fill("niepoprawny-token-testowy")
    page.get_by_role("button", name="Otwórz panel").click()
    expect(page.locator("#toast")).to_contain_text("poprawny token")
    expect(page.locator("#check-source")).to_have_count(0)
    token = (target / ".admin-token").read_text().strip()
    for _ in range(2):
        field.fill(token)
        page.get_by_role("button", name="Otwórz panel").click()
        expect(page.get_by_role("button", name="Sprawdź aktualizację")).to_be_visible()
        assert page.evaluate("token => ![localStorage,sessionStorage].some(s => Object.values(s).some(v => v.includes(token)))", token)
        if _ == 0:
            check_editor(page, url, target, token)
            page.reload()
        else:
            page.get_by_role("button", name="Zablokuj panel").click()
        expect(field).to_be_visible()


def example_exam_video(page, url):
    for _ in range(48):
        session = page.request.post(url + "/api/sessions", data={"mode": "exam"}).json()
        if session["question"]["mediaType"] == "video":
            return session
    raise AssertionError("Losowanie nie dało filmu podstawowego.")


@contextlib.contextmanager
def hold_video_requests(page):
    pending = []
    holding = True

    def intercept(route):
        if holding:
            pending.append(route)
        else:
            route.continue_()

    def release():
        nonlocal holding
        holding = False
        while pending:
            pending.pop(0).continue_()

    page.route("**/media/**", intercept)
    try:
        yield release
    finally:
        release()
        page.unroute("**/media/**", intercept)


def check_study_video_timing(browser, url, target, case):
    # A dedicated context also intercepts the real WebKit media loader before the first frame.
    mobile = browser.browser_type.name == "webkit"
    with browser.new_context(service_workers="block", is_mobile=mobile, has_touch=mobile,
                             viewport={"width": 390 if mobile else 1440, "height": 844 if mobile else 960}) as ctx:
        page = ctx.new_page()
        page.goto(url + "/#/ustawienia")
        mode = page.locator("#video-answer-mode")
        expect(mode).to_have_value("ready")
        qid, correct = case
        choices = page.locator("[data-choice]")
        for scenario in ("ready", "switch", "immediate"):
            study_mode = "mastery" if scenario == "immediate" else "study"
            session = page.request.post(url + "/api/sessions", data={"ids": [qid], "mode": study_mode}).json()
            assert session["mode"] == study_mode
            with hold_video_requests(page) as release:
                with page.expect_request("**/media/**"):
                    page.goto(url + "/#/sesja/" + session["id"], wait_until="commit")
                video = page.locator("#question-media")
                expect(video).to_be_attached()
                expect(mode).to_have_value("immediate" if scenario == "immediate" else "ready")
                assert video.evaluate("m => m.readyState === 0")
                if scenario != "immediate":
                    assert choices.evaluate_all(
                        "nodes => nodes.every(b => b.disabled || b.closest('[inert], :disabled, [hidden]'))"
                    ), "Przed pierwszą klatką w trybie oczekiwania można wybrać odpowiedź."
                if scenario == "ready":
                    release()
                    wait_js(page, "document.querySelector('#question-media')?.readyState >= 2")
                    assert video.evaluate("m => m.paused && !m.ended")
                elif scenario == "switch":
                    mode.select_option("immediate")
                page.locator(f'[data-choice="{correct}"]').click(timeout=5000)
                page.locator("#submit-choice").click()
                expect(page.get_by_role("heading", name="Poprawna odpowiedź")).to_be_visible()
                if scenario != "ready":
                    assert video.evaluate("m => m.readyState === 0")
                    release()
                    wait_js(page, "document.querySelector('#question-media')?.readyState >= 2")
                    expect(page.get_by_role("heading", name="Poprawna odpowiedź")).to_be_visible()
            with contextlib.closing(sqlite3.connect(target / "prawko.sqlite")) as db:
                count = db.execute("SELECT COUNT(*) FROM study_attempt WHERE sid=?", (session["id"],)).fetchone()[0]
                assert count == 1
            page.goto(url + "/#/ustawienia")
            page.reload()
            expect(mode).to_have_value("ready" if scenario == "ready" else "immediate")
    print("Odpowiedź przed pobraniem filmu oraz po pierwszej klatce, zmiana i trwałość preferencji OK")


def check_media_failure(page, url, target):
    with contextlib.closing(sqlite3.connect(target / "prawko.sqlite")) as db:
        for kind in ("image", "video", "exam"):
            if kind == "exam":
                session = example_exam_video(page, url)
                qid = session["question"]["id"]
            else:
                qid = db.execute("""SELECT q.id FROM questions q JOIN assets a ON a.name=q.media
                    WHERE q.active AND a.status='ready' AND lower(q.media) LIKE ? ORDER BY q.id DESC LIMIT 1""",
                    ("%.jp%" if kind == "image" else "%.wmv",)).fetchone()[0]
                session = page.request.post(url + "/api/sessions", data={"ids": [qid], "count": "all"}).json()
            path = db.execute("SELECT a.path FROM questions q JOIN assets a ON a.name=q.media WHERE q.id=?", (qid,)).fetchone()[0]
            original = target / path
            missing = original.with_suffix(".missing-for-test")
            original.rename(missing)
            try:
                page.goto(url + "/#/sesja/" + session["id"])
                expected = "Błąd materiału przerwał egzamin bez oceny" if kind == "exam" else "Próba nie została oceniona"
                expect(page.locator("#phase")).to_contain_text(expected)
                expect(page.locator("[data-choice]")).to_have_count(0)
                assert db.execute("SELECT COUNT(*) FROM study_attempt WHERE sid=?", (session["id"],)).fetchone()[0] == 0
            finally:
                missing.rename(original)
            if kind == "exam":
                expect(page.get_by_role("link", name="Nowy egzamin")).to_be_visible()
            else:
                page.get_by_role("button", name="Wczytaj ponownie").click()
                expect(page.locator("[data-choice]").first).to_be_enabled()
                page.locator("[data-choice]").first.click()
                expect(page.locator("#submit-choice")).to_be_enabled()


def check_exam_video(page, url):
    page.goto(url + "/#/ustawienia")
    page.locator("#video-answer-mode").select_option("immediate")
    session = example_exam_video(page, url)
    page.goto(url + "/#/sesja/" + session["id"])
    expect(page.locator("#video-answer-mode")).to_have_count(0)
    expect(page.locator("#media-box")).to_be_hidden()
    page.locator("#start-material").click()
    media = page.locator("video")
    expect(media).to_be_visible()
    assert not media.evaluate("m => m.controls || m.loop")
    if page.locator("#play-video").is_visible():
        page.locator("#play-video").click()
    wait_js(page, "document.querySelector('video').currentTime > .1")
    expect(page.locator("[data-choice]")).to_have_count(0)
    check_enlarged_video(page, paused=False)
    page.wait_for_selector("[data-choice]", timeout=100000)
    assert media.evaluate("m => m.ended && m.currentTime > m.duration - .2")
    page.reload()
    wait_js(page, "document.querySelector('video')?.readyState >= 2 && document.querySelector('video').currentTime > document.querySelector('video').duration - .2")
    assert page.locator("video").evaluate("m => m.paused && !m.controls")
    expect(page.locator(".feedback")).to_have_count(0)
    return session["question"]["id"]


def download_pack(page, url, media, subset=None):
    page.goto(url + "/#/kreator")
    page.select_option('select[name=media]', media)
    page.select_option('select[name=order]', "ordered")
    page.select_option('select[name=count]', "10")
    if subset:
        topic, kind, points = subset
        page.select_option('select[name=kind]', kind)
        page.select_option('select[name=points]', str(points))
        page.locator(".topic-select summary").click()
        topics = page.locator("input[name=topics]")
        values = topics.evaluate_all("inputs => inputs.map(input => input.value)")
        topics.nth(values.index(topic)).check()
    expect(page.locator("#launch")).to_be_enabled()
    page.locator("#prepare").click()
    page.locator("#download-pack").click()
    page.get_by_role("link", name="Otwórz pakiety offline").click(timeout=90000)


def check_offline_video_timing(page, url, target, disconnect, reconnect):
    with contextlib.closing(sqlite3.connect(target / "prawko.sqlite")) as db:
        # Select a small real pack so transfer of unrelated videos does not dominate the test.
        subset = db.execute("""SELECT q.topic,q.kind,q.points FROM questions q
            JOIN assets a ON a.name=q.media WHERE q.active AND a.status='ready'
              AND lower(q.media) LIKE '%.wmv' AND q.topic != ''
            GROUP BY q.topic,q.kind,q.points ORDER BY COUNT(*),MIN(q.id) LIMIT 1""").fetchone()
    assert subset
    download_pack(page, url, "video", subset)
    # Delay only the pack's real Cache Storage read, keeping its verified video bytes intact.
    page.evaluate("""() => {
        const match = Cache.prototype.match;
        const gate = new Promise(resolve => {
            window.releaseCachedVideo = () => { Cache.prototype.match = match; resolve(); };
        });
        Cache.prototype.match = async function (...args) {
            if (String(args[0]).includes('/media/')) {
                window.awaitingCachedVideo = true;
                await gate;
            }
            return match.apply(this, args);
        };
    }""")
    disconnect()
    try:
        page.get_by_role("link", name="Ucz się", exact=True).click()
        wait_js(page, "window.awaitingCachedVideo === true")
        mode = page.locator("#video-answer-mode")
        mode.select_option("ready")
        first = page.locator("[data-k]").first
        expect(first).to_be_disabled()
        mode.select_option("immediate")
        first.click()
        page.locator("#local-submit").click()
        expect(page.locator("#local-feedback .feedback")).to_be_visible()
        expect(page.locator("#offline-media video")).to_have_count(0)
        page.evaluate("window.releaseCachedVideo()")
        wait_js(page, "document.querySelector('#offline-media video')?.readyState >= 2")
        expect(page.locator("#local-feedback .feedback")).to_be_visible()
        page.goto(url + "/#/offline")
        expect(page.locator(".offline-status p")).to_contain_text("1")
    finally:
        reconnect()
    page.locator("#sync").click()
    expect(page.locator(".offline-status p")).to_contain_text("0")
    page.get_by_role("button", name="Usuń", exact=True).click()
    expect(page.get_by_role("heading", name="Nie masz jeszcze pakietów")).to_be_visible()
    page.goto(url + "/#/ustawienia")
    page.locator("#video-answer-mode").select_option("ready")
    print("Odpowiedź przed odczytem filmu z pamięci offline i synchronizacja OK")


def check_theme_before_app(browser, url):
    # Hold the main application out of the first frame, as on a slow connection.
    mobile = browser.browser_type.name == "webkit"
    context = browser.new_context(color_scheme="light", service_workers="block",
                                  viewport={"width": 390 if mobile else 1440, "height": 900},
                                  is_mobile=mobile, has_touch=mobile)
    page = context.new_page()
    documents = []
    page.on("request", lambda r: documents.append(r.url) if r.resource_type == "document" else None)
    try:
        page.route("**/app.js", lambda route: route.abort())
        page.goto(url + "/#/ustawienia")
        light = page.locator("body").evaluate("b => getComputedStyle(b).backgroundColor")
        page.evaluate("localStorage.setItem('prawko-theme', 'dark')")
        page.reload()
        dark = page.evaluate("""() => {
            const sample = document.createElement('span');
            sample.style.backgroundColor = 'var(--bg)';
            document.body.append(sample);
            const color = getComputedStyle(sample).backgroundColor;
            sample.remove();
            return color;
        }""")
        assert dark != light and dark != "rgba(0, 0, 0, 0)"
        expect(page.locator("body")).to_have_css("background-color", dark)
        expect(page.locator("html")).to_have_css("color-scheme", "dark")
        expect(page.locator("#main")).not_to_contain_text("Otwieranie pulpitu")
        expect(page.locator("#breadcrumb")).not_to_contain_text("Pulpit")
        assert "Pulpit" not in page.title()
        page.unroute("**/app.js")
        settings_requests = []
        page.route("**/api/dashboard", lambda route: settings_requests.append(route), times=1)
        with page.expect_request("**/api/dashboard"):
            page.reload()
        expect(page.locator("main h1")).to_have_text("Ustawienia")
        expect(page.locator("#appearance")).to_have_count(0)
        settings_requests.pop().continue_()
        expect(page.locator("#appearance")).to_have_value("dark")
        count = len(documents)
        page.emulate_media(color_scheme="dark")
        page.locator("#theme-button").click()
        expect(page.locator("html")).to_have_attribute("data-theme", "light")
        page.locator("#appearance").select_option("system")
        expect(page.locator("html")).to_have_attribute("data-theme", "dark")
        topics_requests = []
        page.route("**/api/topics", lambda route: topics_requests.append(route), times=1)
        nav = page.locator("#quick-nav" if mobile else "#nav")
        with page.expect_request("**/api/topics"):
            nav.get_by_role("link", name="Tematy", exact=True).click()
        expect(page.locator("main h1")).to_have_text("Tematy")
        expect(page.locator("#appearance")).to_have_count(0)
        page.go_back()
        expect(page.locator("#appearance")).to_have_value("system")
        with page.expect_request_finished(predicate=lambda req: req.url.endswith("/api/topics")):
            topics_requests.pop().continue_()
        page.evaluate("new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)))")
        expect(page.locator("main h1")).to_have_text("Ustawienia")
        page.goto(url + "/#/baza")
        expect(page.locator("#q")).to_be_visible()
        expect(page.locator("html")).to_have_attribute("data-theme", "dark")
        assert len(documents) == count
        page.emulate_media(color_scheme="light")
        expect(page.locator("html")).to_have_attribute("data-theme", "light")
    finally:
        context.close()


def run(browser, url, target, disconnect_server, reconnect_server, screenshot=None, admin_only=False):
    started = int(time.time() * 1000)
    mobile = browser.browser_type.name == "webkit"
    context = browser.new_context(viewport={"width": 390 if mobile else 1440, "height": 844 if mobile else 960},
                                  is_mobile=mobile, has_touch=mobile, locale="pl-PL")
    page = context.new_page()
    errors = []
    page.on("pageerror", lambda e: errors.append(str(e)))
    page.on("dialog", lambda d: d.accept())
    page.set_default_timeout(20000)
    if admin_only:
        check_admin(page, url, target)
        assert not errors, errors
        context.close()
        return
    with contextlib.closing(sqlite3.connect(target / "prawko.sqlite")) as db:
        cases = {}
        for typ, pattern in (("image", "%.jp%"), ("video", "%.wmv")):
            cases[typ] = db.execute("""SELECT q.id,q.answer FROM questions q JOIN assets a ON a.name=q.media
                                    WHERE q.active=1 AND a.status='ready' AND lower(q.media) LIKE ?
                                    ORDER BY q.id LIMIT 1""", (pattern,)).fetchone()
        assert all(cases.values()), cases
        total = db.execute("SELECT COUNT(*) FROM questions WHERE active=1").fetchone()[0]
    check_theme_before_app(browser, url)
    check_study_video_timing(browser, url, target, cases["video"])
    opened = time.monotonic()
    page.goto(url)
    try:
        expect(page.get_by_role("heading", name="Twój pulpit")).to_be_visible(timeout=20000)
    except AssertionError:
        print("Pulpit:", page.locator("body").inner_text()[:1000], errors,
              page.evaluate("performance.getEntriesByType('resource').map(e=>[e.name.replace(location.origin,''), Math.round(e.duration)])"))
        raise
    print(f"Pulpit załadowany w {time.monotonic() - opened:.2f} s")
    if screenshot:
        page.screenshot(path=screenshot, full_page=True)
    assert page.evaluate("document.documentElement.scrollWidth <= window.innerWidth")
    if mobile:
        quick_nav = page.locator("#quick-nav")
        expect(quick_nav.get_by_role("link", name="Pulpit")).to_have_attribute("aria-current", "page")
        quick_nav.get_by_role("link", name="Tematy").click()
        expect(quick_nav.get_by_role("link", name="Tematy")).to_have_attribute("aria-current", "page")
        page.locator("#menu-button").click()
        expect(page.locator("#close-menu")).to_be_visible()
        page.keyboard.press("Escape")
        expect(page.locator("#menu-button")).to_be_focused()
        page.locator("#menu-button").click()
        page.locator("#nav a[href='#/baza']").click()
    else:
        page.goto(url + "/#/baza")
    page.locator("#next").click()
    expect(page.locator("#matches")).to_contain_text("25–48")
    expect(page.locator("#matches")).to_be_focused()
    page.reload()
    expect(page.locator("#matches")).to_contain_text("25–48")
    page.locator("#q").fill(str(cases["image"][0]))
    expect(page.locator("#clear-filters")).to_be_visible()
    page.goto(url + "/#/tematy")
    page.go_back()
    expect(page.locator("#q")).to_have_value(str(cases["image"][0]))
    page.locator("#clear-filters").click()
    expect(page.locator("#q")).to_have_value("")
    expect(page.locator("#matches")).to_contain_text("1–24")
    for kind, (qid, correct) in cases.items():
        page.goto(url + "/#/baza")
        page.locator("#q").fill(str(qid))
        try:
            page.locator(f'[data-id="{qid}"]').click()
        except Exception:
            print("Wyniki wyszukiwania", page.locator("#q").input_value(), page.locator("main").inner_text()[:1000], errors)
            raise
        if mobile:
            expect(page.locator("#quick-nav")).to_be_hidden()
        media = page.locator("#question-media")
        expect(media).to_be_visible()
        expect(page.locator("#submit-choice")).to_be_disabled()
        box = page.locator("#media-box").bounding_box()
        answers = page.locator("#answer-area").bounding_box()
        assert box and answers
        if mobile:
            assert answers["y"] >= box["y"] + box["height"] - 1
            if page.locator(".binary-choices").count():
                yes, no = page.locator("[data-choice]").all()
                assert abs(yes.bounding_box()["y"] - no.bounding_box()["y"]) < 1
        else:
            assert answers["x"] >= box["x"] + box["width"] - 1
        assert page.evaluate("document.documentElement.scrollWidth <= innerWidth")
        expect(page.locator(".feedback")).to_have_count(0)
        if kind == "video":
            media.evaluate("(m) => m.play()")
            wait_js(page, "document.querySelector('video').currentTime > .1")
            media.evaluate("(m) => m.pause()")
            check_enlarged_video(page, paused=True)
        else:
            assert media.evaluate("(m) => m.complete && m.naturalWidth > 0 && getComputedStyle(m).objectFit==='contain'")
            page.get_by_role("button", name="Powiększ zdjęcie").click()
            expect(page.locator("dialog img")).to_be_visible()
            page.get_by_role("button", name="Zamknij", exact=True).click()
        page.locator(f'[data-choice="{correct}"]').click()
        expect(page.locator("#submit-choice")).to_be_enabled()
        page.reload()
        expect(page.locator(f'[data-choice="{correct}"]')).to_have_attribute("aria-pressed", "true")
        page.locator('[name=confidence][value=sure]').check()
        page.locator("#submit-choice").click()
        expect(page.get_by_role("heading", name="Poprawna odpowiedź")).to_be_visible()
        page.locator("#bookmark").click()
        expect(page.locator("#bookmark")).to_contain_text("Usuń")
        page.locator("#next-question").click()
        expect(page.get_by_role("heading", name="Podsumowanie sesji")).to_be_visible()
    print("Nauka ze zdjęciem i filmem OK")
    download_pack(page, url, "image")
    page.get_by_role("link", name="Ucz się", exact=True).click()
    ctx_has_sw = page.evaluate("navigator.serviceWorker.ready.then(()=>!!navigator.serviceWorker.controller)")
    assert ctx_has_sw, "Service worker nie przejął strony"
    pack_url = page.url
    cache_state = page.evaluate("caches.keys()")
    shell = next(k for k in cache_state if k.startswith("prawko-shell-"))
    pack = next(k for k in cache_state if k.startswith("prawko-pakiet-"))
    asset_count = page.evaluate("k => caches.open(k).then(c=>c.keys()).then(v=>v.length)", pack)
    assert asset_count > 0
    # Odłączenie samego originu działa też w WebKit i nie generuje zdarzenia online.
    disconnect_server()
    page.reload()
    expect(page.get_by_role("heading", name="Nauka offline")).to_be_visible()
    wait_js(page, "document.querySelector('#offline-media img')?.naturalWidth > 0")
    page.locator("[data-k]").first.click()
    page.locator("#local-submit").click()
    expect(page.locator(".feedback")).to_be_visible()
    page.goto(url + "/#/offline")
    expect(page.locator(".offline-status p")).to_contain_text("1")
    print("Pobrano zestaw, rozwiązano offline")
    sw = target / "test-ui-shell" / "sw.js"
    new_shell = shell + "-test-aktualizacji"
    sw.write_text(sw.read_text().replace(shell, new_shell))
    reconnect_server()
    page.evaluate("navigator.serviceWorker.ready.then(r=>r.update()).then(()=>true)")
    wait_js(page, "([a,b,p]) => caches.keys().then(keys=>!keys.includes(a) && keys.includes(b) && keys.includes(p))", arg=[shell,new_shell,pack])
    assert page.evaluate("k=>caches.open(k).then(c=>c.keys()).then(v=>v.length)", pack) == asset_count
    disconnect_server()
    page.goto(pack_url)
    page.reload()
    expect(page.locator(".feedback")).to_be_visible()
    wait_js(page, "document.querySelector('#offline-media img')?.naturalWidth > 0")
    page.locator("#local-next").click()
    expect(page.locator("main")).to_contain_text("Pytanie 2 z")
    page.goto(url + "/#/offline")
    expect(page.locator(".offline-status p")).to_contain_text("1")
    reconnect_server()
    expect(page.locator("#sync")).to_be_enabled()
    page.locator("#sync").click()
    expect(page.locator(".offline-status p")).to_contain_text("0")
    page.locator("#sync").click()
    with contextlib.closing(sqlite3.connect(target / "prawko.sqlite")) as db:
        assert db.execute("SELECT COUNT(*) FROM study_attempt WHERE mode='offline' AND at>=?", (started,)).fetchone()[0] == 1
    page.get_by_role("button", name="Usuń", exact=True).click()
    expect(page.get_by_role("heading", name="Nie masz jeszcze pakietów")).to_be_visible()
    assert pack not in page.evaluate("caches.keys()")
    print("Aktualizacja i synchronizacja OK")
    check_offline_video_timing(page, url, target, disconnect_server, reconnect_server)
    check_admin(page, url, target)
    print("Ochrona dostępu OK")
    check_media_failure(page, url, target)
    print("Awaria materiału i ponowienie OK")
    exam_video = check_exam_video(page, url)
    page.goto(url + "/#/statystyki")
    expect(page.get_by_role("heading", name="Historia egzaminów")).to_be_visible()
    page.goto(url + "/#/egzamin")
    page.locator("#begin-exam").click()
    expect(page.locator(".session-type")).to_contain_text("Egzamin próbny")
    expect(page.locator(".session-progress")).to_contain_text("1 z 32")
    expect(page.locator(".feedback")).to_have_count(0)
    page.locator("#finish").click()
    expect(page.get_by_role("heading", name="Wynik egzaminu")).to_be_visible()
    page.goto(url + "/#/zrodla")
    expect(page.get_by_role("heading", name="Opracowanie autorskie")).to_be_visible()
    assert not errors, errors
    context.close()
    print(f"{browser.browser_type.name}: {total} pytań; zdjęcie {cases['image'][0]}, film {cases['video'][0]}, "
          f"film egzaminacyjny {exam_video}, powiększenie, ostatni kadr, awaria/ponowienie, ochrona panelu, "
          "odpowiedzi przy filmie online i offline, aktualizacja PWA i jednokrotna synchronizacja OK")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--browser", choices=("chromium", "webkit"), default="webkit")
    parser.add_argument("--executable")
    parser.add_argument("--data", type=Path, default=ROOT / "data")
    parser.add_argument("--screenshot")
    parser.add_argument("--server-bin", type=Path, help="Ścieżka do programu prawko zbudowanego przez Cargo")
    parser.add_argument("--admin-only", action="store_true")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as temp:
        target = Path(temp)
        copy_data(args.data, target)
        shutil.copytree(ROOT / "web", target / "test-ui-shell")
        port = rust_server.available_port()
        url = f"http://127.0.0.1:{port}"
        with (target / "server.log").open("w") as log:
            server = None

            def launch():
                nonlocal server
                server = rust_server.launch(target, port, log, web=target / "test-ui-shell", binary=args.server_bin)

            def stop():
                rust_server.stop(server)

            try:
                launch()
                with sync_playwright() as pw:
                    launcher = getattr(pw, args.browser)
                    browser = launcher.launch(executable_path=args.executable)
                    try:
                        run(browser, url, target, stop, launch, args.screenshot, args.admin_only)
                    finally:
                        browser.close()
            finally:
                stop()


if __name__ == "__main__":
    main()

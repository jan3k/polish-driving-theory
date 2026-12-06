import assert from "node:assert/strict";
import fs from "node:fs/promises";
import path from "node:path";
import { expect } from "@playwright/test";
import { until } from "./media.mjs";

async function checkEditor(page, { url, db }, token) {
  const writes = [];
  const monitor = r => { if (r.method() === "POST" && r.url().endsWith("/api/admin/explanation")) writes.push(r); };
  page.on("request", monitor);
  try {
    for (const [pattern, tag] of [["%.jp%", "img"], ["%.wmv", "video"]]) {
      const { id } = db.prepare(`SELECT q.id FROM questions q JOIN editorial_work w USING(id,rev) JOIN assets a ON a.name=q.media
        WHERE q.active AND a.status='ready' AND lower(q.media) LIKE ? AND json_type(w.candidate)='object'
        AND json_array_length(w.evidence)>0 AND EXISTS(SELECT 1 FROM editorial_history h WHERE h.id=q.id AND h.rev=q.rev)
        ORDER BY q.id LIMIT 1`).get(pattern);
      const endpoint = url + "/api/admin/question?id=" + id;
      const headers = { "X-Admin-Token": token };
      assert.equal((await page.request.get(endpoint)).status(), 403);
      const read = async () => (await page.request.get(endpoint, { headers })).json();
      const { question, explanation, work } = await read();
      await page.getByLabel("Numer pytania w katalogu MI").fill(String(id));
      await page.getByRole("button", { name: "Otwórz pytanie" }).click();
      await expect(page.locator(".editor-question h2")).toHaveText(question.text);
      const media = page.locator(".editor-media " + tag);
      await expect(media).toBeVisible();
      if (tag === "img") await until(page, () => document.querySelector(".editor-media img")?.naturalWidth > 0);
      else {
        await until(page, () => document.querySelector(".editor-media video")?.readyState >= 1);
        assert.ok(await media.evaluate(m => m.controls && m.duration > 0));
      }
      assert.equal(await media.evaluate(m => getComputedStyle(m).objectFit), "contain");
      const summary = page.getByLabel("Uzasadnienie odpowiedzi z klucza MI");
      const status = page.getByLabel("Stan opracowania");
      await expect(summary).toHaveValue(explanation.summary);
      await page.locator("details.evidence summary").first().click();
      await expect(page.locator("details.evidence blockquote").first()).toHaveText(work.evidence[0].text);
      await page.getByRole("button", { name: "Wstaw dane źródła do edytora" }).first().click();
      await expect(page.getByLabel("Tytuł źródła")).toHaveValue(work.evidence[0].title);
      await expect(status).toHaveValue("draft");
      await page.getByRole("button", { name: "Wczytaj bieżące opracowanie do edytora" }).click();
      await expect(status).toHaveValue(explanation.status);
      await page.getByRole("button", { name: "Wczytaj szkic do edytora" }).click();
      await expect(summary).toHaveValue(work.candidate.summary);
      await expect(status).toHaveValue("draft");
      for (const [key, value] of Object.entries(work.candidate.options)) {
        await expect(page.getByLabel("Uzasadnienie opcji " + key, { exact: true })).toHaveValue(value);
      }
      assert.deepEqual((await read()).explanation, explanation);
      assert.equal(writes.length, 0);
      if (tag === "video") {
        await page.getByRole("button", { name: "Zatwierdź i zapisz opracowanie" }).click();
        await expect(page.locator("#toast")).toContainText("Zapisano opracowanie");
        await expect(summary).toHaveValue(work.candidate.summary);
        const after = await read();
        assert.deepEqual(after.work, work);
        assert.equal(after.explanation.status, "draft");
        assert.equal(after.explanation.answer, question.answer);
        assert.equal(writes.length, 1);
      }
      assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth));
    }
  } finally {
    page.off("request", monitor);
  }
}

export async function checkAdmin(page, fixture) {
  const { url, target } = fixture;
  assert.equal((await page.request.get(url + "/api/admin/report")).status(), 403);
  assert.equal((await page.request.post(url + "/api/admin/check", { data: {} })).status(), 403);
  await page.goto(url + "/#/admin");
  const field = page.getByLabel("Token administratora");
  const open = page.getByRole("button", { name: "Otwórz panel" });
  await field.fill("niepoprawny-token-testowy");
  await open.click();
  await expect(page.locator("#toast")).toContainText("poprawny token");
  await expect(page.locator("#check-source")).toHaveCount(0);
  const token = (await fs.readFile(path.join(target, ".admin-token"), "utf8")).trim();
  for (const action of ["reload", "lock"]) {
    await field.fill(token);
    await open.click();
    await expect(page.getByRole("button", { name: "Sprawdź aktualizację" })).toBeVisible();
    assert.ok(await page.evaluate(t => ![localStorage, sessionStorage].some(s => Object.values(s).some(v => v.includes(t))), token));
    if (action === "reload") {
      await checkEditor(page, fixture, token);
      await page.reload();
    } else await page.getByRole("button", { name: "Zablokuj panel" }).click();
    await expect(field).toBeVisible();
  }
}

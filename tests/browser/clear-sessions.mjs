import assert from "node:assert/strict";
import { expect } from "@playwright/test";

export async function checkClearSessions(context, { url, db }) {
  const page = await context.newPage();
  try {
    const post = async (path, data) => {
      const response = await page.request.post(url + "/api/sessions" + path, { data });
      assert.equal(response.status(), 200);
      return response.json();
    };
    const dashboard = async () => (await page.request.get(url + "/api/dashboard")).json();
    const question = db.prepare("SELECT id,answer FROM questions WHERE active AND media='' ORDER BY id LIMIT 1").get();
    const finished = await post("", { mode: "exam" });
    await post("/" + finished.id + "/event", { action: "finish", position: 1, round: 1 });
    const exam = await post("", { mode: "exam" });
    const study = await post("", { ids: [question.id] });
    const eventPath = "/" + study.id + "/event";
    await post(eventPath, { action: "ready", position: 1, round: 1 });
    const graded = await post(eventPath, { action: "submit", choice: question.answer, position: 1, round: 1 });
    assert.equal(graded.feedback.correct, true);

    const before = await dashboard();
    assert.ok(before.clearableSessionIds.includes(study.id));
    assert.ok(before.clearableSessionIds.includes(exam.id));
    assert.ok(before.exams.some(result => result.id === finished.id));
    const attempts = db.prepare("SELECT COUNT(*) AS count FROM study_attempt");
    const attemptsBefore = attempts.get().count;
    await page.goto(url + "/#/");
    const clear = page.locator("#clear-sessions");
    await expect(clear).toBeVisible();
    const start = await page.locator("#hero-start").boundingBox();
    const remove = await clear.boundingBox();
    assert.ok(start.x + start.width <= remove.x || remove.x + remove.width <= start.x ||
      start.y + start.height <= remove.y || remove.y + remove.height <= start.y);
    for (const accept of [false, true]) {
      const prompt = page.waitForEvent("dialog");
      const click = clear.click();
      const dialog = await prompt;
      const message = dialog.message();
      if (accept) await dialog.accept();
      else await dialog.dismiss();
      await click;
      assert.equal(dialog.type(), "confirm");
      assert.ok(message.includes("(" + before.clearableSessionIds.length.toLocaleString("pl-PL") + ")"));
      if (!accept) {
        await expect(clear).toBeVisible();
        assert.deepEqual((await dashboard()).clearableSessionIds.sort(), before.clearableSessionIds.sort());
      }
    }

    await expect(page.locator("#hero-start")).toContainText("Zacznij trening");
    await expect(clear).toBeHidden();
    await page.reload();
    await expect(page.locator("#hero-start")).toContainText("Zacznij trening");
    await expect(clear).toBeHidden();
    const after = await dashboard();
    assert.deepEqual(after.clearableSessionIds, []);
    assert.deepEqual(after.openSessions, []);
    assert.equal(after.activeSession, null);
    assert.deepEqual(after.exams, before.exams);
    assert.equal(after.solved, before.solved);
    assert.equal(attempts.get().count, attemptsBefore);
    assert.equal(db.prepare("SELECT correct FROM study_attempt WHERE sid=?").get(study.id).correct, 1);
    await page.goto(url + "/#/statystyki");
    await page.locator(`[href="#/sesja/${finished.id}"]`).click();
    await expect(page.getByRole("heading", { name: "Wynik egzaminu" })).toBeVisible();
  } finally {
    await page.close();
  }
}

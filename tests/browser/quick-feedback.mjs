import assert from "node:assert/strict";
import { expect } from "@playwright/test";

async function openSession(page, url, ids, mode = "study") {
  const response = await page.request.post(url + "/api/sessions", { data: { mode, ids, order: "ordered" } });
  assert.equal(response.status(), 200);
  const session = await response.json();
  await page.goto(url + "/#/sesja/" + session.id);
  return session.id;
}

export async function answerQuickly(page, db, correct, offline = false) {
  const meta = await page.locator(offline ? ".question-meta" : ".question-meta span").first().textContent();
  const id = Number(meta.match(/#(\d+)/)[1]);
  const { answer, options } = db.prepare("SELECT answer,options FROM questions WHERE id=?").get(id);
  const choice = correct ? answer : Object.keys(JSON.parse(options)).find(key => key !== answer);
  const attribute = offline ? "data-k" : "data-choice";
  const button = page.locator(`[${attribute}="${choice}"]`);
  await expect(button).toBeEnabled();
  await expect(page.locator("#feedback-mode")).toHaveCount(0);
  if (choice === "T" || choice === "N") {
    await page.keyboard.press(choice === "T" ? "y" : "n");
  } else {
    await button.click();
    await page.locator(offline ? "#local-submit" : "#submit-choice").click();
  }
  const winner = page.locator(".answer.correct");
  await expect(winner).toHaveAttribute(attribute, answer);
  await expect(winner.locator("svg")).toBeVisible();
  if (correct) await expect(page.locator(".answer.incorrect")).toHaveCount(0);
  else await expect(page.locator(".answer.incorrect")).toHaveAttribute(attribute, choice);
  await expect(page.locator(".feedback")).toHaveCount(0);
  await expect(page.getByRole("heading", { name: "Dlaczego?" })).toHaveCount(0);
}

export async function checkQuickFeedback(page, { url, db }) {
  const mode = page.locator("#feedback-mode");
  await page.goto(url + "/#/ustawienia");
  await expect(mode).toHaveValue("detailed");
  await mode.selectOption("quick");
  await page.reload();
  await expect(mode).toHaveValue("quick");

  const ids = db.prepare("SELECT min(id) AS id FROM questions WHERE active AND media='' GROUP BY kind ORDER BY kind").all().map(row => row.id);
  assert.equal(ids.length, 2);
  const study = await openSession(page, url, ids);
  await answerQuickly(page, db, false);
  await expect(page.locator(".session-progress")).toContainText("Pytanie 2 z 2");
  await answerQuickly(page, db, true);
  await expect(page.getByRole("heading", { name: "Podsumowanie sesji" })).toBeVisible();
  const scores = db.prepare("SELECT correct FROM study_attempt WHERE sid=? ORDER BY round,pos");
  assert.deepEqual(scores.all(study).map(row => row.correct), [0, 1]);

  const paused = await openSession(page, url, ids.slice(0, 1));
  await answerQuickly(page, db, true);
  const mastery = await openSession(page, url, ids.slice(1), "mastery");
  await answerQuickly(page, db, false);
  await expect(page.locator(".session-progress")).toContainText("Runda 2");
  await answerQuickly(page, db, true);
  await expect(page.getByRole("heading", { name: "Podsumowanie sesji" })).toBeVisible();
  assert.deepEqual(scores.all(mastery).map(row => row.correct), [0, 1]);
  assert.equal(db.prepare("SELECT phase FROM study_session WHERE id=?").get(paused).phase, "feedback");

  await page.goto(url + "/#/sesja/" + paused);
  await expect(page.getByRole("heading", { name: "Podsumowanie sesji" })).toBeVisible();
  assert.deepEqual(scores.all(paused).map(row => row.correct), [1]);
}

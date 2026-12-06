import assert from "node:assert/strict";
import fs from "node:fs/promises";
import http from "node:http";
import path from "node:path";

function getScript(url, agent) {
  return new Promise((resolve, reject) => {
    http.get(url, { agent }, res => {
      assert.equal(res.statusCode, 200);
      assert.notEqual(res.headers.connection, "close");
      const chunks = [];
      res.on("data", chunk => chunks.push(chunk));
      res.on("end", () => resolve(Buffer.concat(chunks)));
      res.on("error", reject);
    }).on("error", reject);
  });
}

export async function checkHttp({ url, target, web, db }) {
  const agents = Array.from({ length: 6 }, () => new http.Agent({ keepAlive: true, maxSockets: 1 }));
  try {
    for (const name of ["app.js", "session.js"]) {
      const expected = await fs.readFile(path.join(web, name));
      for (const body of await Promise.all(agents.map(agent => getScript(url + "/" + name, agent)))) {
        assert.deepEqual(body, expected);
      }
    }
  } finally {
    agents.forEach(agent => agent.destroy());
  }
  for (const [route, opts, status] of [
    ["/api/admin/report", {}, 403],
    ["/api/pool", { method: "POST", headers: { Origin: "http://unlisted.invalid", "Content-Type": "application/json" }, body: "{}" }, 403],
    ["/api/pool", { method: "POST", body: "{}" }, 415],
    ["/api/unknown", {}, 404],
  ]) assert.equal((await fetch(url + route, opts)).status, status);
  const forbiddenHost = await new Promise((resolve, reject) =>
    http.get(url + "/api/health", { headers: { Host: "unlisted.invalid" } }, res => { res.resume(); resolve(res.statusCode); }).on("error", reject));
  assert.equal(forbiddenHost, 403);
  const post = async (route, body) => {
    const res = await fetch(url + "/api/" + route, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });
    assert.equal(res.status, 200);
    return res.json();
  };
  for (const ext of ["%.wmv", "%.jpg"]) {
    const row = db.prepare("SELECT q.id,q.rev,q.answer,q.media,a.path FROM questions q JOIN assets a ON a.name=q.media WHERE q.active AND a.status='ready' AND lower(q.media) LIKE ? LIMIT 1").get(ext);
    assert.ok(row);
    const session = await post("sessions", { ids: [row.id] });
    assert.equal(session.question.rev, row.rev);
    assert.equal(session.question.mediaReady, true);
    const media = url + session.question.mediaUrl;
    const size = (await fs.stat(path.join(target, row.path))).size;
    const head = await fetch(media, { method: "HEAD" });
    assert.equal(+head.headers.get("content-length"), size);
    assert.equal(head.headers.get("accept-ranges"), "bytes");
    assert.equal((await head.arrayBuffer()).byteLength, 0);
    const outside = await fetch(media, { headers: { Range: "bytes=" + size + "-" } });
    assert.equal(outside.status, 416);
    assert.equal(outside.headers.get("content-range"), "bytes */" + size);
    const res = await fetch(media, { headers: { Range: "bytes=0-63" } });
    assert.equal(res.status, 206);
    const bytes = Buffer.from(await res.arrayBuffer());
    assert.equal(bytes.length, 64);
    if (ext === "%.jpg") assert.equal(bytes.readUInt16BE(), 0xffd8);
    else assert.ok(bytes.includes("ftyp"));
    const sessionPath = "sessions/" + session.id;
    const event = data => post(sessionPath + "/event", { position: 1, round: 1, ...data });
    await event({ action: "ready" });
    const result = await event({ action: "submit", choice: row.answer });
    assert.equal(result.feedback.correct, true);
    assert.deepEqual((await (await fetch(url + "/api/" + sessionPath)).json()).feedback, result.feedback);
    assert.equal((await event({ action: "next" })).status, "finished");
  }
  const pool = await post("pool", {});
  assert.ok(pool.available > 1000);
  assert.equal(pool.available, (await (await fetch(url + "/api/dashboard")).json()).total);
  const exam = await post("sessions", { mode: "exam" });
  assert.equal(exam.total, 32);
  const { result } = await post("sessions/" + exam.id + "/event", { action: "finish", position: 1, round: 1 });
  assert.equal(result.maxScore, 74);
  assert.equal(result.passed, false);
  assert.equal(new Set(result.items.map(item => item.question.id)).size, 32);
}

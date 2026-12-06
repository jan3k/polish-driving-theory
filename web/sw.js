const shell = "prawko-shell-2026-12-06.22";
const files = [
  "/",
  "/index.html",
  "/style.css",
  "/motion.css",
  "/theme.js",
  "/app.js",
  "/common.js",
  "/session.js",
  "/study-hint.js",
  "/media-preference.js",
  "/feedback-mode.js",
  "/views.js",
  "/settings.js",
  "/editor.js",
  "/offline.js",
  "/manifest.webmanifest",
  "/icon-192.png",
  "/icon-512.png",
  "/hero.webp",
  "/fonts/dm-sans.ttf",
  "/fonts/instrument-serif.ttf",
];
self.addEventListener("install", (e) =>
  e.waitUntil(
    caches
      .open(shell)
      .then((c) => c.addAll(files))
      .then(() => self.skipWaiting()),
  ),
);
self.addEventListener("activate", (e) =>
  e.waitUntil(
    caches
      .keys()
      .then((keys) =>
        Promise.all(
          keys
            .filter((k) => k.startsWith("prawko-shell-") && k !== shell)
            .map((k) => caches.delete(k)),
        ),
      )
      .then(() => self.clients.claim()),
  ),
);
self.addEventListener("fetch", (e) => {
  const req = e.request,
    url = new URL(req.url);
  if (
    req.method !== "GET" ||
    url.origin !== self.location.origin ||
    !files.includes(url.pathname)
  )
    return;
  e.respondWith(
    (async () => {
      const cache = await caches.open(shell);
      return (await cache.match(url.pathname)) || fetch(req);
    })(),
  );
});

CREATE TABLE IF NOT EXISTS questions(id INTEGER PRIMARY KEY, rev TEXT NOT NULL, text TEXT NOT NULL,
 options TEXT NOT NULL, answer TEXT NOT NULL, scope TEXT NOT NULL, kind TEXT NOT NULL, points INTEGER NOT NULL,
 media TEXT NOT NULL, topic TEXT NOT NULL DEFAULT '', issue TEXT NOT NULL, active INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS question_pool ON questions(active,scope,points);
CREATE INDEX IF NOT EXISTS questions_media ON questions(media,active);
CREATE TABLE IF NOT EXISTS revisions(id INTEGER,rev TEXT,record TEXT NOT NULL,PRIMARY KEY(id,rev));
CREATE TABLE IF NOT EXISTS assets(name TEXT PRIMARY KEY,path TEXT NOT NULL DEFAULT '',status TEXT NOT NULL DEFAULT 'missing',
 sha256 TEXT, web_sha256 TEXT, bytes INTEGER, original_path TEXT, fingerprint TEXT NOT NULL DEFAULT '', details TEXT);
CREATE TABLE IF NOT EXISTS asset_versions(name TEXT, fingerprint TEXT,sha256 TEXT,web_sha256 TEXT,bytes INTEGER,
 original_path TEXT,path TEXT,details TEXT,PRIMARY KEY(name,fingerprint));
CREATE TABLE IF NOT EXISTS source_releases(stamp INTEGER PRIMARY KEY, signature TEXT NOT NULL, catalog_sha TEXT NOT NULL,
 meta TEXT NOT NULL, report TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS source_material_history(signature TEXT PRIMARY KEY, catalog_sha TEXT NOT NULL,
 first_seen INTEGER NOT NULL, latest_seen INTEGER NOT NULL, evidence TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS catalog_state(singleton INTEGER PRIMARY KEY CHECK(singleton=1), stamp INTEGER);
CREATE TABLE IF NOT EXISTS source_rows(catalog_sha TEXT,sheet TEXT,id INTEGER,record TEXT NOT NULL,
 PRIMARY KEY(catalog_sha,sheet,id));

PRAGMA foreign_keys = ON;
CREATE TABLE users (
 id INTEGER PRIMARY KEY, provider TEXT NOT NULL, subject TEXT NOT NULL,
 email TEXT NOT NULL, name TEXT NOT NULL, created_at INTEGER NOT NULL,
 reminders INTEGER NOT NULL DEFAULT 1 CHECK(reminders IN (0,1)),
 UNIQUE(provider,subject)
);
CREATE TABLE sessions (
 token_hash TEXT PRIMARY KEY, user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
 expires_at INTEGER NOT NULL
);
CREATE TABLE oauth_flows (
 state_hash TEXT PRIMARY KEY, verifier TEXT NOT NULL, expires_at INTEGER NOT NULL
);
CREATE TABLE groups (
 id INTEGER PRIMARY KEY, name TEXT NOT NULL, created_at INTEGER NOT NULL
);
CREATE TABLE memberships (
 group_id INTEGER NOT NULL REFERENCES groups(id) ON DELETE CASCADE,
 user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
 role TEXT NOT NULL CHECK(role IN ('admin','member')),
 PRIMARY KEY(group_id,user_id)
);
CREATE TABLE seasons (
 id INTEGER PRIMARY KEY, group_id INTEGER NOT NULL REFERENCES groups(id) ON DELETE CASCADE,
 year INTEGER NOT NULL CHECK(year BETWEEN 2027 AND 2100),
 UNIQUE(group_id,year)
);
CREATE TABLE invites (
 token_hash TEXT PRIMARY KEY, group_id INTEGER NOT NULL REFERENCES groups(id) ON DELETE CASCADE,
 expires_at INTEGER NOT NULL
);
CREATE TABLE questions (
 id INTEGER PRIMARY KEY, season_id INTEGER NOT NULL REFERENCES seasons(id) ON DELETE CASCADE,
 author_id INTEGER NOT NULL REFERENCES users(id),
 judge_id INTEGER NOT NULL REFERENCES users(id),
 body TEXT NOT NULL, criteria TEXT NOT NULL, kind TEXT NOT NULL CHECK(kind IN ('yesno','choice','number','text')),
 options TEXT NOT NULL DEFAULT '[]', tolerance REAL NOT NULL DEFAULT 0 CHECK(tolerance >= 0),
 status TEXT NOT NULL DEFAULT 'pending' CHECK(status IN ('pending','approved','rejected')),
 outcome TEXT, evidence TEXT, judged_at INTEGER,
 created_at INTEGER NOT NULL
);
CREATE TABLE answers (
 question_id INTEGER NOT NULL REFERENCES questions(id) ON DELETE CASCADE,
 user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
 value TEXT NOT NULL, updated_at INTEGER NOT NULL,
 PRIMARY KEY(question_id,user_id)
);
CREATE TABLE mail_log (
 user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
 year INTEGER NOT NULL, kind TEXT NOT NULL,
 sent_at INTEGER NOT NULL,
 PRIMARY KEY(user_id,year,kind)
);
CREATE INDEX questions_season ON questions(season_id,status);
CREATE INDEX answers_user ON answers(user_id);
CREATE INDEX memberships_user ON memberships(user_id);

import sqlite3
from pathlib import Path

db = sqlite3.connect(":memory:")
db.executescript(Path("migrations/0001_initial.sql").read_text())
db.execute("INSERT INTO users(provider,subject,email,name,created_at) VALUES ('demo','1','a@example.invalid','A',0)")
db.execute("INSERT INTO groups(name,created_at) VALUES ('Familie',0)")
db.execute("INSERT INTO memberships VALUES(1,1,'admin')")
db.execute("INSERT INTO seasons(group_id,year) VALUES(1,2027)")
db.execute("INSERT INTO questions(season_id,author_id,judge_id,body,criteria,kind,created_at) VALUES(1,1,1,'Spørsmål','Kriterie','yesno',0)")
query = "INSERT INTO answers(question_id,user_id,value,updated_at) SELECT ?,?,?,? WHERE ? >= ? AND ? < ? ON CONFLICT(question_id,user_id) DO UPDATE SET value=excluded.value,updated_at=excluded.updated_at"
assert db.execute(query, (1,1,'Ja',10,10,0,10,20)).rowcount == 1
assert db.execute(query, (1,1,'Nei',11,11,0,11,20)).rowcount == 1
assert db.execute(query, (1,1,'Ja',20,20,0,20,20)).rowcount == 0
assert db.execute("SELECT value FROM answers").fetchone() == ('Nei',)
print("SQLite schema, upsert and deadline guard passed")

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

# Migrations must preserve an existing year's questions and answers.
db.executescript(Path("migrations/0002_season_deadlines.sql").read_text())
assert db.execute("SELECT proposal_close,answer_open,answer_close FROM seasons WHERE id=1").fetchone()==(None,None,None)
assert db.execute("SELECT value FROM answers").fetchone()==('Nei',)
assert db.execute("UPDATE seasons SET proposal_close=?,answer_open=?,answer_close=? WHERE id=? AND proposal_close IS ? AND answer_open IS ? AND answer_close IS ?",(30,10,40,1,None,None,None)).rowcount==1
assert db.execute("SELECT proposal_close,answer_open,answer_close FROM seasons WHERE id=1").fetchone()==(30,10,40)
assert db.execute("SELECT value FROM answers").fetchone()==('Nei',)
insert="INSERT INTO questions(season_id,author_id,judge_id,body,criteria,kind,options,tolerance,created_at) SELECT ?,?,?,?,?,?,?,?,? WHERE ? < COALESCE((SELECT proposal_close FROM seasons WHERE id=?),?)"
assert db.execute(insert,(1,1,1,'Ny','Kriterie','yesno','[]',0,29,29,1,10)).rowcount==1
assert db.execute(insert,(1,1,1,'Sent','Kriterie','yesno','[]',0,30,30,1,10)).rowcount==0
review="UPDATE questions SET status=? WHERE id=? AND ? < COALESCE((SELECT proposal_close FROM seasons WHERE id=questions.season_id),?) AND (status!='approved' OR ?='approved' OR ? < COALESCE((SELECT answer_open FROM seasons WHERE id=questions.season_id),?))"
assert db.execute(review,('approved',2,29,10,'approved',29,10)).rowcount==1
assert db.execute(review,('rejected',2,29,10,'rejected',29,10)).rowcount==0
print("Season schedule migration and approval lock passed")

mod domain;
mod mail;

use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
    Json, Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chrono::{Datelike, Utc};
use chrono_tz::Europe::Oslo;
use domain::{bounds, now, phase, Phase};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions}, FromRow, SqlitePool};
use std::{env, str::FromStr, sync::Arc};
use url::Url;
use uuid::Uuid;

#[derive(Clone)]
struct App {
    db: SqlitePool, cfg: Arc<Config>, http: reqwest::Client,
    #[cfg(test)] test_time: Option<Arc<std::sync::atomic::AtomicI64>>,
}
impl App {
    fn now(&self)->i64 {
        #[cfg(test)]
        if let Some(t)=&self.test_time {return t.load(std::sync::atomic::Ordering::SeqCst)}
        now()
    }
}
struct Config { base: String, origin: String, google_id: String, google_secret: String, secure: bool, demo: bool }
impl Config {
    fn load() -> Result<Self,Box<dyn std::error::Error>> {
        let base=env::var("BASE_URL").unwrap_or_else(|_|"https://profet.langøy.com".into()).trim_end_matches('/').to_string();
        let url=Url::parse(&base)?;
        let local=matches!(url.host_str(),Some("localhost" | "127.0.0.1" | "[::1]"));
        if (!local && url.scheme()!="https") || url.path()!="/" || url.query().is_some() || url.fragment().is_some() || !url.username().is_empty() || url.password().is_some() {return Err("BASE_URL must be an HTTPS origin (HTTP only for localhost)".into())}
        let demo=env::var("DEMO_MODE").as_deref()==Ok("true");
        if demo && !local {return Err("DEMO_MODE is local only".into())}
        Ok(Self { base:url.origin().ascii_serialization(), origin:url.origin().ascii_serialization(), google_id:env::var("GOOGLE_CLIENT_ID").unwrap_or_default(), google_secret:env::var("GOOGLE_CLIENT_SECRET").unwrap_or_default(), secure:url.scheme()=="https", demo })
    }
    fn google(&self)->bool {!self.google_id.is_empty()&&!self.google_secret.is_empty()}
}
#[derive(Debug)]
struct Error(StatusCode,String);
type ResultApi<T> = Result<T,Error>;
impl IntoResponse for Error {fn into_response(self)->Response {(self.0,Json(json!({"error":self.1}))).into_response()}}
impl From<sqlx::Error> for Error {fn from(e:sqlx::Error)->Self {tracing::error!(error=%e,"database error"); Self(StatusCode::INTERNAL_SERVER_ERROR,"Noe gikk galt. Prøv igjen.".into())}}
fn bad(s:&str)->Error {Error(StatusCode::BAD_REQUEST,s.into())}
fn forbidden(s:&str)->Error {Error(StatusCode::FORBIDDEN,s.into())}
fn missing()->Error {Error(StatusCode::NOT_FOUND,"Fant ikke det du lette etter.".into())}
fn unauth()->Error {Error(StatusCode::UNAUTHORIZED,"Logg inn for å fortsette.".into())}
fn auth_error()->Error {Error(StatusCode::BAD_GATEWAY,"Innloggingen mislyktes. Prøv på nytt.".into())}
fn hash(s:&str)->String {URL_SAFE_NO_PAD.encode(Sha256::digest(s.as_bytes()))}
fn token()->String {format!("{}{}",Uuid::new_v4().simple(),Uuid::new_v4().simple())}
fn cookie(headers:&HeaderMap,name:&str)->Option<String> {
    headers.get_all(header::COOKIE).iter().filter_map(|v|v.to_str().ok()).flat_map(|s|s.split(';')).find_map(|kv|{let (k,v)=kv.trim().split_once('=')?; (k==name).then(||v.to_owned())})
}
fn set_cookie(cfg:&Config,name:&str,value:&str,age:i64)->HeaderValue {
    HeaderValue::from_str(&format!("{name}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={age}{}",if cfg.secure{"; Secure"}else{""})).expect("valid cookie")
}
fn check_origin(app:&App,h:&HeaderMap)->ResultApi<()> {
    if h.get(header::ORIGIN).and_then(|v|v.to_str().ok())!=Some(app.cfg.origin.as_str()) {return Err(forbidden("Ugyldig forespørsel."))}
    Ok(())
}
#[derive(Clone,Serialize,FromRow)]
struct User { id:i64, name:String, email:String, reminders:bool }
async fn user(app:&App,h:&HeaderMap)->ResultApi<User>{
    let raw=cookie(h,"profet_session").ok_or_else(unauth)?;
    sqlx::query_as::<_,User>("SELECT u.id,u.name,u.email,u.reminders FROM users u JOIN sessions s ON s.user_id=u.id WHERE s.token_hash=? AND s.expires_at>?").bind(hash(&raw)).bind(app.now()).fetch_optional(&app.db).await?.ok_or_else(unauth)
}
async fn write_user(app:&App,h:&HeaderMap)->ResultApi<User>{check_origin(app,h)?;user(app,h).await}
async fn role(app:&App,g:i64,u:i64)->ResultApi<String>{
    sqlx::query_scalar::<_,String>("SELECT role FROM memberships WHERE group_id=? AND user_id=?").bind(g).bind(u).fetch_optional(&app.db).await?.ok_or_else(||forbidden("Du er ikke medlem av gruppen."))
}
async fn admin(app:&App,g:i64,u:i64)->ResultApi<()> {
    if role(app,g,u).await?!="admin" {return Err(forbidden("Bare gruppeadministratorer kan gjøre dette."))} Ok(())
}
fn bounded(s:&str,max:usize,label:&str)->ResultApi<String>{
    let s=s.trim(); if s.is_empty()||s.chars().count()>max {return Err(bad(&format!("{label} må ha 1–{max} tegn.")))} Ok(s.to_owned())
}
fn year_valid(app:&App,y:i32)->ResultApi<()> {
    let current=chrono::DateTime::<Utc>::from_timestamp(app.now(),0).unwrap().with_timezone(&Oslo).year();
    if y<2027||y<current||y>current+2||phase(y,app.now())!=Phase::Proposals {return Err(bad("Velg et kommende år med åpen forslagsrunde."))} Ok(())
}

async fn login(State(app):State<App>)->ResultApi<Response>{
    if !app.cfg.google(){return Err(bad("Google-innlogging er ikke konfigurert."))}
    let state=token(); let verifier=token();
    sqlx::query("DELETE FROM oauth_flows WHERE expires_at<=?").bind(app.now()).execute(&app.db).await?;
    sqlx::query("INSERT INTO oauth_flows(state_hash,verifier,expires_at) VALUES(?,?,?)").bind(hash(&state)).bind(&verifier).bind(app.now()+600).execute(&app.db).await?;
    let mut url=Url::parse("https://accounts.google.com/o/oauth2/v2/auth").unwrap();
    url.query_pairs_mut().append_pair("client_id",&app.cfg.google_id).append_pair("redirect_uri",&format!("{}/auth/google/callback",app.cfg.base)).append_pair("response_type","code").append_pair("scope","openid email profile").append_pair("state",&state).append_pair("code_challenge",&hash(&verifier)).append_pair("code_challenge_method","S256");
    let mut res=Redirect::to(url.as_str()).into_response();
    res.headers_mut().append(header::SET_COOKIE,set_cookie(&app.cfg,"profet_oauth",&state,600));
    Ok(res)
}
#[derive(Deserialize)]
struct Callback {code:Option<String>,state:Option<String>,error:Option<String>}
#[derive(Deserialize)]
struct Access {access_token:String}
#[derive(Deserialize)]
struct Profile {sub:String,email:String,email_verified:bool,name:Option<String>}
async fn callback(State(app):State<App>,h:HeaderMap,Query(q):Query<Callback>)->ResultApi<Response>{
    if q.error.is_some(){return Ok(Redirect::to("/?login=cancelled").into_response())}
    let (state,code)=match(q.state,q.code){(Some(s),Some(c))=>(s,c),_=>return Err(bad("Innloggingen mangler kode."))};
    if cookie(&h,"profet_oauth").as_deref()!=Some(state.as_str()) {return Err(forbidden("Innloggingen er utløpt eller ugyldig."))}
    let verifier:Option<String>=sqlx::query_scalar("DELETE FROM oauth_flows WHERE state_hash=? AND expires_at>? RETURNING verifier").bind(hash(&state)).bind(app.now()).fetch_optional(&app.db).await?;
    let verifier=verifier.ok_or_else(||forbidden("Innloggingen er utløpt. Prøv på nytt."))?;
    let access:Access=app.http.post("https://oauth2.googleapis.com/token").form(&[("code",code),("client_id",app.cfg.google_id.clone()),("client_secret",app.cfg.google_secret.clone()),("redirect_uri",format!("{}/auth/google/callback",app.cfg.base)),("grant_type","authorization_code".into()),("code_verifier",verifier)]).send().await.map_err(|_|auth_error())?.error_for_status().map_err(|_|auth_error())?.json().await.map_err(|_|auth_error())?;
    let profile:Profile=app.http.get("https://openidconnect.googleapis.com/v1/userinfo").bearer_auth(access.access_token).send().await.map_err(|_|auth_error())?.error_for_status().map_err(|_|auth_error())?.json().await.map_err(|_|auth_error())?;
    if !profile.email_verified {return Err(forbidden("Google-kontoen må ha bekreftet e-post."))}
    let name=profile.name.unwrap_or_else(||profile.email.clone());
    let id=upsert_user(&app,"google",&profile.sub,&profile.email,&name).await?;
    session(&app,&h,id).await
}
async fn upsert_user(app:&App,provider:&str,sub:&str,email:&str,name:&str)->ResultApi<i64>{
    Ok(sqlx::query_scalar("INSERT INTO users(provider,subject,email,name,created_at) VALUES(?,?,?,?,?) ON CONFLICT(provider,subject) DO UPDATE SET email=excluded.email,name=excluded.name RETURNING id").bind(provider).bind(sub).bind(email).bind(name).bind(app.now()).fetch_one(&app.db).await?)
}
async fn session(app:&App,h:&HeaderMap,id:i64)->ResultApi<Response>{
    if let Some(old)=cookie(h,"profet_session"){sqlx::query("DELETE FROM sessions WHERE token_hash=?").bind(hash(&old)).execute(&app.db).await?;}
    let raw=token(); let age=90*86400;
    sqlx::query("INSERT INTO sessions(token_hash,user_id,expires_at) VALUES(?,?,?)").bind(hash(&raw)).bind(id).bind(app.now()+age).execute(&app.db).await?;
    let mut res=Redirect::to("/").into_response();
    res.headers_mut().append(header::SET_COOKIE,set_cookie(&app.cfg,"profet_session",&raw,age));
    res.headers_mut().append(header::SET_COOKIE,set_cookie(&app.cfg,"profet_oauth","",0)); Ok(res)
}
#[derive(Deserialize)]
struct Demo {person:String}
async fn demo(State(app):State<App>,h:HeaderMap,Json(d):Json<Demo>)->ResultApi<Response>{
    check_origin(&app,&h)?;
    if !app.cfg.demo{return Err(missing())}
    let (sub,name)=match d.person.as_str(){"2"=>("2","Testperson 2"),"3"=>("3","Testperson 3"),_=>("1","Testperson 1")};
    let id=upsert_user(&app,"demo",sub,&format!("demo{sub}@example.invalid"),name).await?;
    session(&app,&h,id).await
}
async fn logout(State(app):State<App>,h:HeaderMap)->ResultApi<Response>{
    check_origin(&app,&h)?;
    if let Some(raw)=cookie(&h,"profet_session"){sqlx::query("DELETE FROM sessions WHERE token_hash=?").bind(hash(&raw)).execute(&app.db).await?;}
    let mut res=Json(json!({"ok":true})).into_response();
    res.headers_mut().append(header::SET_COOKIE,set_cookie(&app.cfg,"profet_session","",0)); Ok(res)
}
async fn config(State(app):State<App>)->Json<Value>{
    Json(json!({"google":app.cfg.google(),"demo":app.cfg.demo,"year":(chrono::DateTime::<Utc>::from_timestamp(app.now(),0).unwrap().with_timezone(&Oslo).year()+1).max(2027)}))
}

#[derive(Serialize,FromRow)]
struct Group {id:i64,name:String,role:String}
#[derive(Serialize,FromRow)]
struct Member {id:i64,name:String,role:String}
#[derive(Serialize,FromRow)]
struct Season {id:i64,year:i32,group_id:i64}
#[derive(Serialize,FromRow)]
struct Question {
    id:i64, season_id:i64, body:String, criteria:String, kind:String, options:String, tolerance:f64,
    status:String, author_id:i64, author:String, judge_id:i64, judge:String,
    outcome:Option<String>, evidence:Option<String>, answer:Option<String>,
}
#[derive(Serialize,FromRow)]
struct ScoreAnswer {user_id:i64, question_id:i64, value:String}
async fn leaderboard(app:&App,members:&[Member],questions:&[Question],season:i64)->ResultApi<Value>{
    let answers=sqlx::query_as::<_,ScoreAnswer>("SELECT a.user_id,a.question_id,a.value FROM answers a JOIN questions q ON q.id=a.question_id WHERE q.season_id=? AND q.status='approved'").bind(season).fetch_all(&app.db).await?;
    let settled=questions.iter().filter(|q|q.status=="approved"&&q.outcome.is_some()).collect::<Vec<_>>();
    let mut rows=Vec::new();
    for m in members {
        let points=settled.iter().filter(|q| answers.iter().any(|a|a.user_id==m.id&&a.question_id==q.id&&domain::correct(&q.kind,&a.value,q.outcome.as_deref().unwrap(),q.tolerance))).count();
        let submitted=answers.iter().filter(|a|a.user_id==m.id).count();
        if submitted==0 {continue}
        rows.push((points,m.name.clone(),m.id,submitted));
    }
    rows.sort_by(|a,b|b.0.cmp(&a.0).then_with(||a.1.cmp(&b.1)));
    Ok(json!({"settled":settled.len(),"total":questions.iter().filter(|q|q.status=="approved").count(),"rows":rows.into_iter().map(|(points,name,id,submitted)|json!({"points":points,"name":name,"id":id,"submitted":submitted})).collect::<Vec<_>>() }))
}
async fn dashboard(State(app):State<App>,h:HeaderMap)->ResultApi<Json<Value>>{
    let u=user(&app,&h).await?;
    let groups=sqlx::query_as::<_,Group>("SELECT g.id,g.name,m.role FROM groups g JOIN memberships m ON m.group_id=g.id WHERE m.user_id=? ORDER BY g.name").bind(u.id).fetch_all(&app.db).await?;
    let mut output=vec![];
    for g in groups {
        let members=sqlx::query_as::<_,Member>("SELECT u.id,u.name,m.role FROM memberships m JOIN users u ON u.id=m.user_id WHERE m.group_id=? ORDER BY u.name").bind(g.id).fetch_all(&app.db).await?;
        let seasons=sqlx::query_as::<_,Season>("SELECT id,year,group_id FROM seasons WHERE group_id=? ORDER BY year DESC").bind(g.id).fetch_all(&app.db).await?;
        let mut sout=vec![];
        for s in seasons {
            let p=phase(s.year,app.now());
            let mut questions=sqlx::query_as::<_,Question>("SELECT q.id,q.season_id,q.body,q.criteria,q.kind,q.options,q.tolerance,q.status,q.author_id,au.name AS author,q.judge_id,ju.name AS judge,q.outcome,q.evidence,a.value AS answer FROM questions q JOIN users au ON au.id=q.author_id JOIN users ju ON ju.id=q.judge_id LEFT JOIN answers a ON a.question_id=q.id AND a.user_id=? WHERE q.season_id=? ORDER BY q.id").bind(u.id).bind(s.id).fetch_all(&app.db).await?;
            let results=if p==Phase::Results {leaderboard(&app,&members,&questions,s.id).await?}else{Value::Null};
            for q in &mut questions {
                if p!=Phase::Results && !(p==Phase::Judging&&q.judge_id==u.id){q.outcome=None;q.evidence=None;}
            }
            let (open,lock,judging,reveal)=bounds(s.year);
            sout.push(json!({"id":s.id,"year":s.year,"phase":p,"opens":open,"locks":lock,"judging":judging,"reveal":reveal,"questions":questions,"results":results}));
        }
        output.push(json!({"id":g.id,"name":g.name,"role":g.role,"members":members,"seasons":sout}));
    }
    Ok(Json(json!({"me":u,"groups":output,"now":app.now()})))
}
#[derive(Deserialize)]
struct CreateGroup {name:String,year:i32}
async fn create_group(State(app):State<App>,h:HeaderMap,Json(d):Json<CreateGroup>)->ResultApi<Json<Value>>{
    let u=write_user(&app,&h).await?; year_valid(&app,d.year)?;
    let name=bounded(&d.name,80,"Gruppenavn")?;
    let mut tx=app.db.begin().await?;
    let id:i64=sqlx::query_scalar("INSERT INTO groups(name,created_at) VALUES(?,?) RETURNING id").bind(name).bind(app.now()).fetch_one(&mut *tx).await?;
    sqlx::query("INSERT INTO memberships(group_id,user_id,role) VALUES(?,?,'admin')").bind(id).bind(u.id).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO seasons(group_id,year) VALUES(?,?)").bind(id).bind(d.year).execute(&mut *tx).await?;
    tx.commit().await?; Ok(Json(json!({"id":id})))
}
#[derive(Deserialize)]
struct Year {year:i32}
async fn create_season(State(app):State<App>,h:HeaderMap,Path(g):Path<i64>,Json(d):Json<Year>)->ResultApi<Json<Value>>{
    let u=write_user(&app,&h).await?; admin(&app,g,u.id).await?; year_valid(&app,d.year)?;
    let result=sqlx::query("INSERT INTO seasons(group_id,year) VALUES(?,?) ON CONFLICT(group_id,year) DO NOTHING").bind(g).bind(d.year).execute(&app.db).await?;
    if result.rows_affected()==0{return Err(bad("Gruppen har allerede denne årgangen."))}
    Ok(Json(json!({"ok":true})))
}
async fn invite(State(app):State<App>,h:HeaderMap,Path(g):Path<i64>)->ResultApi<Json<Value>>{
    let u=write_user(&app,&h).await?; admin(&app,g,u.id).await?;
    let raw=token();
    sqlx::query("INSERT INTO invites(token_hash,group_id,expires_at) VALUES(?,?,?)").bind(hash(&raw)).bind(g).bind(app.now()+30*86400).execute(&app.db).await?;
    Ok(Json(json!({"url":format!("{}/?invite={raw}",app.cfg.base)})))
}
#[derive(Deserialize)]
struct Join {token:String}
async fn join(State(app):State<App>,h:HeaderMap,Json(d):Json<Join>)->ResultApi<Json<Value>>{
    let u=write_user(&app,&h).await?;
    let g:Option<i64>=sqlx::query_scalar("SELECT group_id FROM invites WHERE token_hash=? AND expires_at>?").bind(hash(&d.token)).bind(app.now()).fetch_optional(&app.db).await?;
    let g=g.ok_or_else(||bad("Invitasjonen er ugyldig eller utløpt."))?;
    sqlx::query("INSERT INTO memberships(group_id,user_id,role) VALUES(?,?,'member') ON CONFLICT(group_id,user_id) DO NOTHING").bind(g).bind(u.id).execute(&app.db).await?;
    Ok(Json(json!({"id":g})))
}
async fn season(app:&App,id:i64)->ResultApi<Season>{
    sqlx::query_as::<_,Season>("SELECT id,group_id,year FROM seasons WHERE id=?").bind(id).fetch_optional(&app.db).await?.ok_or_else(missing)
}
#[derive(Deserialize)]
struct Proposal {body:String,criteria:String,kind:String,options:Vec<String>,tolerance:f64,judge_id:i64}
async fn propose(State(app):State<App>,h:HeaderMap,Path(s):Path<i64>,Json(d):Json<Proposal>)->ResultApi<Json<Value>>{
    let u=write_user(&app,&h).await?; let s=season(&app,s).await?; role(&app,s.group_id,u.id).await?;
    if phase(s.year,app.now())!=Phase::Proposals{return Err(bad("Forslagsrunden er avsluttet."))}
    role(&app,s.group_id,d.judge_id).await?;
    let body=bounded(&d.body,250,"Spørsmålet")?; let criteria=bounded(&d.criteria,500,"Fasitkriterier")?;
    let mut options=vec![];
    match d.kind.as_str(){
        "yesno" | "number" | "text" => {},
        "choice" => {if !(2..=12).contains(&d.options.len()){return Err(bad("Legg til 2–12 svaralternativer."))}
            for o in d.options {let o=bounded(&o,120,"Svaralternativ")?;if options.iter().any(|v:&String|domain::normalized(v)==domain::normalized(&o)){return Err(bad("Svaralternativer må være unike."))}options.push(o);}
        }, _=>return Err(bad("Ukjent spørsmålstype."))
    }
    if !d.tolerance.is_finite()||d.tolerance<0.||(!matches!(d.kind.as_str(),"number")&&d.tolerance!=0.){return Err(bad("Ugyldig toleranse."))}
    let inserted=sqlx::query("INSERT INTO questions(season_id,author_id,judge_id,body,criteria,kind,options,tolerance,created_at) SELECT ?,?,?,?,?,?,?,?,? WHERE ? < ?").bind(s.id).bind(u.id).bind(d.judge_id).bind(body).bind(criteria).bind(d.kind).bind(json!(options).to_string()).bind(d.tolerance).bind(app.now()).bind(app.now()).bind(bounds(s.year).0).execute(&app.db).await?;
    if inserted.rows_affected()==0{return Err(bad("Forslagsrunden er avsluttet."))}
    Ok(Json(json!({"ok":true})))
}
#[derive(FromRow)]
struct QuestionAccess {group_id:i64,year:i32,judge_id:i64,status:String,kind:String,options:String}
async fn question(app:&App,id:i64)->ResultApi<QuestionAccess>{
    sqlx::query_as::<_,QuestionAccess>("SELECT s.group_id,s.year,q.judge_id,q.status,q.kind,q.options FROM questions q JOIN seasons s ON s.id=q.season_id WHERE q.id=?").bind(id).fetch_optional(&app.db).await?.ok_or_else(missing)
}
#[derive(Deserialize)]
struct Review {status:String}
async fn review(State(app):State<App>,h:HeaderMap,Path(q):Path<i64>,Json(d):Json<Review>)->ResultApi<Json<Value>>{
    let u=write_user(&app,&h).await?;let a=question(&app,q).await?;admin(&app,a.group_id,u.id).await?;
    if phase(a.year,app.now())!=Phase::Proposals{return Err(bad("Forslagsrunden er avsluttet."))}
    if !matches!(d.status.as_str(),"approved"|"rejected"){return Err(bad("Ugyldig status."))}
    let n=sqlx::query("UPDATE questions SET status=? WHERE id=? AND ? < ?").bind(d.status).bind(q).bind(app.now()).bind(bounds(a.year).0).execute(&app.db).await?.rows_affected();
    if n==0{return Err(bad("Forslagsrunden er avsluttet."))}
    Ok(Json(json!({"ok":true})))
}
#[derive(Deserialize)]
struct Answer {question_id:i64,value:String}
#[derive(Deserialize)]
struct Submit {answers:Vec<Answer>}
async fn submit(State(app):State<App>,h:HeaderMap,Json(d):Json<Submit>)->ResultApi<Json<Value>>{
    let u=write_user(&app,&h).await?;
    if d.answers.is_empty()||d.answers.len()>500{return Err(bad("Velg 1–500 svar."))}
    let mut tx=app.db.begin().await?;
    for ans in d.answers {
        let a=sqlx::query_as::<_,QuestionAccess>("SELECT s.group_id,s.year,q.judge_id,q.status,q.kind,q.options FROM questions q JOIN seasons s ON s.id=q.season_id JOIN memberships m ON m.group_id=s.group_id WHERE q.id=? AND m.user_id=?").bind(ans.question_id).bind(u.id).fetch_optional(&mut *tx).await?.ok_or_else(missing)?;
        if phase(a.year,app.now())!=Phase::Answers||a.status!="approved"{return Err(bad("Dette spørsmålet er ikke åpent for svar."))}
        let opts:Vec<String>=serde_json::from_str(&a.options).unwrap_or_default();
        let value=ans.value.trim();
        if !domain::valid_answer(&a.kind,&opts,value){return Err(bad("Et av svarene er ugyldig eller tomt."))}
        let (open,lock,_,_)=bounds(a.year); let n=app.now();
        let result=sqlx::query("INSERT INTO answers(question_id,user_id,value,updated_at) SELECT ?,?,?,? WHERE ? >= ? AND ? < ? ON CONFLICT(question_id,user_id) DO UPDATE SET value=excluded.value,updated_at=excluded.updated_at").bind(ans.question_id).bind(u.id).bind(value).bind(n).bind(n).bind(open).bind(n).bind(lock).execute(&mut *tx).await?;
        if result.rows_affected()==0{return Err(bad("Svarfristen er utløpt."))}
    }
    tx.commit().await?; Ok(Json(json!({"ok":true})))
}
#[derive(Deserialize)]
struct Judge {outcome:String,evidence:String}
async fn judge(State(app):State<App>,h:HeaderMap,Path(q):Path<i64>,Json(d):Json<Judge>)->ResultApi<Json<Value>>{
    let u=write_user(&app,&h).await?;let a=question(&app,q).await?;role(&app,a.group_id,u.id).await?;
    if a.judge_id!=u.id{return Err(forbidden("Bare den utpekte dommeren kan registrere fasit."))}
    if !matches!(phase(a.year,app.now()),Phase::Judging|Phase::Results)||a.status!="approved"{return Err(bad("Spørsmålet er ikke åpent for bedømming."))}
    let outcome=bounded(&d.outcome,1000,"Fasit")?; let evidence=bounded(&d.evidence,1500,"Begrunnelse / kilde")?;
    let opts:Vec<String>=serde_json::from_str(&a.options).unwrap_or_default();
    if !domain::valid_outcome(&a.kind,&opts,&outcome){return Err(bad("Ugyldig fasit."))}
    let (_,_,start,end)=bounds(a.year);let n=app.now();
    let result=sqlx::query("UPDATE questions SET outcome=?,evidence=?,judged_at=? WHERE id=? AND ? >= ? AND (? < ? OR outcome IS NULL)").bind(outcome).bind(evidence).bind(n).bind(q).bind(n).bind(start).bind(n).bind(end).execute(&app.db).await?;
    if result.rows_affected()==0{return Err(bad("Publisert fasit kan ikke endres."))}
    Ok(Json(json!({"ok":true})))
}
#[derive(Deserialize)]
struct Pref {reminders:bool}
async fn preferences(State(app):State<App>,h:HeaderMap,Json(d):Json<Pref>)->ResultApi<Json<Value>>{
    let u=write_user(&app,&h).await?;sqlx::query("UPDATE users SET reminders=? WHERE id=?").bind(d.reminders).bind(u.id).execute(&app.db).await?; Ok(Json(json!({"ok":true})))
}
async fn index()->Html<&'static str>{Html(include_str!("../static/index.html"))}
async fn css()->impl IntoResponse{([(header::CONTENT_TYPE,"text/css; charset=utf-8")],include_str!("../static/style.css"))}
async fn js()->impl IntoResponse{([(header::CONTENT_TYPE,"text/javascript; charset=utf-8")],include_str!("../static/app.js"))}
async fn health(State(app):State<App>)->ResultApi<&'static str>{sqlx::query("SELECT 1").execute(&app.db).await?;Ok("ok")}
async fn response_headers(req:axum::extract::Request,next:axum::middleware::Next)->Response{
    let mut res=next.run(req).await;let h=res.headers_mut();
    h.insert(header::CACHE_CONTROL,HeaderValue::from_static("no-store"));
    h.insert(header::X_CONTENT_TYPE_OPTIONS,HeaderValue::from_static("nosniff"));
    h.insert(header::X_FRAME_OPTIONS,HeaderValue::from_static("DENY"));
    h.insert(header::REFERRER_POLICY,HeaderValue::from_static("no-referrer"));
    h.insert(header::CONTENT_SECURITY_POLICY,HeaderValue::from_static("default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'"));
    h.insert("permissions-policy",HeaderValue::from_static("camera=(), microphone=(), geolocation=()"));res
}
#[tokio::main]
async fn main()->Result<(),Box<dyn std::error::Error>>{
    tracing_subscriber::fmt().with_env_filter(tracing_subscriber::EnvFilter::from_default_env()).init();
    let cfg=Arc::new(Config::load()?);
    let db_url=env::var("DATABASE_URL").unwrap_or_else(|_|"sqlite://profet.sqlite".into());
    let options=SqliteConnectOptions::from_str(&db_url)?.create_if_missing(true).foreign_keys(true).journal_mode(SqliteJournalMode::Wal).busy_timeout(std::time::Duration::from_secs(10));
    let db=SqlitePoolOptions::new().max_connections(5).connect_with(options).await?;
    sqlx::migrate!().run(&db).await?;
    let app=App{db,cfg,http:reqwest::Client::builder().timeout(std::time::Duration::from_secs(15)).redirect(reqwest::redirect::Policy::none()).build()?,#[cfg(test)] test_time:None};
    mail::launch(app.clone());
    let router=Router::new().route("/",get(index)).route("/style.css",get(css)).route("/app.js",get(js)).route("/health",get(health))
        .route("/auth/google",get(login)).route("/auth/google/callback",get(callback))
        .route("/api/config",get(config)).route("/api/demo",post(demo)).route("/api/logout",post(logout))
        .route("/api/dashboard",get(dashboard)).route("/api/groups",post(create_group))
        .route("/api/groups/{id}/seasons",post(create_season)).route("/api/groups/{id}/invite",post(invite)).route("/api/join",post(join))
        .route("/api/seasons/{id}/questions",post(propose)).route("/api/questions/{id}/review",post(review))
        .route("/api/answers",post(submit)).route("/api/questions/{id}/judge",post(judge)).route("/api/preferences",post(preferences))
        .layer(axum::extract::DefaultBodyLimit::max(512*1024)).layer(axum::middleware::from_fn(response_headers)).with_state(app);
    let port=env::var("PORT").unwrap_or_else(|_|"8080".into());
    let listener=tokio::net::TcpListener::bind(format!("0.0.0.0:{port}")).await?;
    tracing::info!("Årets profet is running on port {port}");
    axum::serve(listener,router).await?;Ok(())
}

#[cfg(test)]
mod api_tests {
    use super::*;
    use std::sync::atomic::{AtomicI64,Ordering};

    async fn fixture()->(App,Arc<AtomicI64>,HeaderMap,HeaderMap){
        let t=Arc::new(AtomicI64::new(bounds(2027).0-86400));
        let db=SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!().run(&db).await.unwrap();
        let cfg=Arc::new(Config{base:"http://localhost:8080".into(),origin:"http://localhost:8080".into(),google_id:String::new(),google_secret:String::new(),secure:false,demo:true});
        let app=App{db,cfg,http:reqwest::Client::new(),test_time:Some(t.clone())};
        let mut headers=vec![];
        for (sub,name) in [("1","A"),("2","B")] {
            let id=upsert_user(&app,"demo",sub,&format!("{sub}@example.invalid"),name).await.unwrap();
            sqlx::query("INSERT INTO sessions(token_hash,user_id,expires_at) VALUES(?,?,?)").bind(hash(sub)).bind(id).bind(bounds(2027).3+86400).execute(&app.db).await.unwrap();
            let mut h=HeaderMap::new();
            h.insert(header::ORIGIN,HeaderValue::from_static("http://localhost:8080"));
            h.insert(header::COOKIE,HeaderValue::from_str(&format!("profet_session={sub}")).unwrap());
            headers.push(h);
        }
        (app,t,headers.remove(0),headers.remove(0))
    }

    #[tokio::test]
    async fn combined_answers_group_isolation_and_deadlines(){
        let (app,t,a,b)=fixture().await;
        for name in ["Familie","Venner"] {
            create_group(State(app.clone()),a.clone(),Json(CreateGroup{name:name.into(),year:2027})).await.unwrap();
        }
        assert!(dashboard(State(app.clone()),b.clone()).await.unwrap().0["groups"].as_array().unwrap().is_empty());
        assert!(invite(State(app.clone()),b.clone(),Path(1)).await.is_err());
        let url=invite(State(app.clone()),a.clone(),Path(1)).await.unwrap().0["url"].as_str().unwrap().to_owned();
        join(State(app.clone()),b.clone(),Json(Join{token:url.split('=').next_back().unwrap().into()})).await.unwrap();
        let proposal=|| Proposal{body:"Vil det skje?".into(),criteria:"Offisiell kilde.".into(),kind:"yesno".into(),options:vec![],tolerance:0.,judge_id:1};
        assert!(propose(State(app.clone()),b.clone(),Path(2),Json(proposal())).await.is_err());
        for s in [1,2] {
            propose(State(app.clone()),a.clone(),Path(s),Json(proposal())).await.unwrap();
            review(State(app.clone()),a.clone(),Path(s),Json(Review{status:"approved".into()})).await.unwrap();
        }
        let (open,lock,judging,reveal)=bounds(2027);
        let two=|| Submit{answers:vec![Answer{question_id:1,value:"Ja".into()},Answer{question_id:2,value:"Nei".into()}]};
        assert!(submit(State(app.clone()),a.clone(),Json(two())).await.is_err());
        t.store(open,Ordering::SeqCst);
        assert!(submit(State(app.clone()),b.clone(),Json(two())).await.is_err());
        let count:i64=sqlx::query_scalar("SELECT COUNT(*) FROM answers").fetch_one(&app.db).await.unwrap();
        assert_eq!(count,0,"failed multi-group package must roll back");
        submit(State(app.clone()),a.clone(),Json(two())).await.unwrap();
        let data=dashboard(State(app.clone()),a.clone()).await.unwrap().0;
        assert_eq!(data["groups"].as_array().unwrap().len(),2);
        assert_eq!(data["groups"][0]["seasons"][0]["questions"][0]["answer"],"Ja");
        let other=dashboard(State(app.clone()),b.clone()).await.unwrap().0;
        assert!(other["groups"][0]["seasons"][0]["questions"][0]["answer"].is_null());
        t.store(lock,Ordering::SeqCst);
        assert!(submit(State(app.clone()),a.clone(),Json(two())).await.is_err());
        t.store(judging,Ordering::SeqCst);
        let verdict=|| Judge{outcome:"Ja".into(),evidence:"Offisiell kilde.".into()};
        assert!(judge(State(app.clone()),b.clone(),Path(1),Json(verdict())).await.is_err());
        judge(State(app.clone()),a.clone(),Path(1),Json(verdict())).await.unwrap();
        let before=dashboard(State(app.clone()),b.clone()).await.unwrap().0;
        assert!(before["groups"][0]["seasons"][0]["questions"][0]["outcome"].is_null());
        t.store(reveal,Ordering::SeqCst);
        let results=dashboard(State(app.clone()),a.clone()).await.unwrap().0;
        assert_eq!(results["groups"][0]["seasons"][0]["results"]["rows"][0]["points"],1);
        assert!(judge(State(app.clone()),a.clone(),Path(1),Json(verdict())).await.is_err(),"published outcome must be immutable");
        judge(State(app.clone()),a.clone(),Path(2),Json(verdict())).await.unwrap();
    }
}

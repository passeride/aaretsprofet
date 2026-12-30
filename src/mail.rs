use crate::{App, domain::{bounds,now,Schedule}};
use lettre::{message::Mailbox, transport::smtp::authentication::Credentials, AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use sqlx::FromRow;
use std::{env,time::Duration};

#[derive(FromRow)]
struct Recipient {id:i64,email:String,name:String,year:i32}
#[derive(FromRow)]
struct ReminderSeason {id:i64,name:String,proposal_close:Option<i64>,answer_open:Option<i64>,answer_close:Option<i64>,missing:i64}
fn deadline_text(ts:i64)->String{
    chrono::DateTime::<chrono::Utc>::from_timestamp(ts,0).map(|t|t.with_timezone(&chrono_tz::Europe::Oslo).format("%d.%m.%Y kl. %H:%M").to_string()).unwrap_or_default()
}
async fn was_sent(app:&App,user:i64,year:i32,kind:&str)->Result<bool,sqlx::Error>{
    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM mail_log WHERE user_id=? AND year=? AND kind=?)").bind(user).bind(year).bind(kind).fetch_one(&app.db).await
}
pub fn launch(app:App) {
    let host=env::var("SMTP_HOST").unwrap_or_default();
    let from=env::var("MAIL_FROM").unwrap_or_default().parse::<Mailbox>();
    if host.is_empty(){tracing::info!("SMTP disabled");return}
    let Ok(from)=from else {tracing::error!("Invalid MAIL_FROM; mail disabled");return};
    let user=env::var("SMTP_USER").unwrap_or_default();
    let password=env::var("SMTP_PASSWORD").unwrap_or_default();
    let builder=match AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&host){Ok(b)=>b,Err(_)=>{tracing::error!("Invalid SMTP configuration");return}};
    let port=env::var("SMTP_PORT").ok().and_then(|v|v.parse().ok()).unwrap_or(587);
    let mut builder=builder.port(port).timeout(Some(Duration::from_secs(20)));
    if !user.is_empty(){builder=builder.credentials(Credentials::new(user,password))}
    let transport=builder.build();
    tokio::spawn(async move{
        loop{
            if let Err(e)=tick(&app,&transport,&from).await{tracing::error!(error=%e,"reminder job failed");}
            tokio::time::sleep(Duration::from_secs(900)).await;
        }
    });
}
async fn tick(app:&App,mailer:&AsyncSmtpTransport<Tokio1Executor>,from:&Mailbox)->Result<(),sqlx::Error>{
    let n=now();
    sqlx::query("DELETE FROM sessions WHERE expires_at<=?").bind(n).execute(&app.db).await?;
    sqlx::query("DELETE FROM invites WHERE expires_at<=?").bind(n).execute(&app.db).await?;
    // Coalesce reminders across all groups that are due at this check.
    // Deduplication follows each season's actual opening/closing timestamp.
    let recipients=sqlx::query_as::<_,Recipient>("SELECT DISTINCT u.id,u.email,u.name,s.year FROM users u JOIN memberships m ON m.user_id=u.id JOIN seasons s ON s.group_id=m.group_id WHERE u.reminders=1 AND u.provider!='demo'").fetch_all(&app.db).await?;
    for r in recipients{
        let (_,_,judging,reveal)=bounds(r.year);
        let mut kinds=vec![];
        let (subject,body)=if n<judging {
            let seasons=sqlx::query_as::<_,ReminderSeason>("SELECT s.id,g.name,s.proposal_close,s.answer_open,s.answer_close,(SELECT COUNT(*) FROM questions q LEFT JOIN answers a ON a.question_id=q.id AND a.user_id=? WHERE q.season_id=s.id AND q.status='approved' AND a.question_id IS NULL) AS missing FROM seasons s JOIN groups g ON g.id=s.group_id JOIN memberships m ON m.group_id=s.group_id WHERE m.user_id=? AND s.year=?").bind(r.id).bind(r.id).bind(r.year).fetch_all(&app.db).await?;
            let mut lines=vec![];
            let mut urgent=false;
            for s in seasons{
                let dates=Schedule::from_overrides(r.year,s.proposal_close,s.answer_open,s.answer_close);
                if s.missing==0||n<dates.answer_open||n>=dates.answer_close{continue}
                let (event,timestamp)=if n>=dates.answer_close-86400 {("deadline",dates.answer_close)}else{("opening",dates.answer_open)};
                let kind=format!("{event}:{}:{timestamp}",s.id);
                if was_sent(app,r.id,r.year,&kind).await?{continue}
                if event=="deadline"{urgent=true}
                kinds.push(kind);
                lines.push(format!("• {}: {} ubesvarte spørsmål – frist {}",s.name,s.missing,deadline_text(dates.answer_close)));
            }
            if kinds.is_empty(){continue}
            let subject=if urgent{format!("Svarfristen nærmer seg for {}",r.year)}else{format!("Spådommene for {} er åpne!",r.year)};
            (subject,format!("Du har ubesvarte spørsmål i følgende grupper:
{}",lines.join("
")))
        }else if n<reveal{
            let tasks:i64=sqlx::query_scalar("SELECT COUNT(*) FROM questions q JOIN seasons s ON s.id=q.season_id WHERE q.judge_id=? AND s.year=? AND q.status='approved' AND q.outcome IS NULL").bind(r.id).bind(r.year).fetch_one(&app.db).await?;
            if tasks==0||was_sent(app,r.id,r.year,"judging").await?{continue}
            kinds.push("judging".into());
            (format!("Tid for å dømme {}",r.year),format!("Du er dommer for {tasks} spørsmål som fortsatt mangler fasit."))
        }else if n<reveal+7*86400{
            if was_sent(app,r.id,r.year,"results").await?{continue}
            kinds.push("results".into());
            (format!("Hvem ble årets profet i {}?",r.year),"Resultatene er tilgjengelige. Se hvordan spådommene traff!".into())
        }else{continue};
        let Ok(to)=r.email.parse::<Mailbox>() else{continue};
        let email=Message::builder().from(from.clone()).to(to).subject(subject).body(format!("Hei {}!

{}

Åpne {}

Du kan slå av slike e-poster under Innstillinger.
— Årets profet",r.name,body,app.cfg.base));
        let Ok(email)=email else{continue};
        match mailer.send(email).await{
            Ok(_)=>{
                let mut tx=app.db.begin().await?;
                for kind in kinds{
                    sqlx::query("INSERT OR IGNORE INTO mail_log(user_id,year,kind,sent_at) VALUES(?,?,?,?)").bind(r.id).bind(r.year).bind(kind).bind(n).execute(&mut *tx).await?;
                }
                tx.commit().await?;
            }
            Err(e)=>tracing::warn!(error=%e,"SMTP delivery failed; will retry")
        }
    }
    Ok(())
}

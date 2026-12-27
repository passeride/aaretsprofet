use crate::{App, domain::{bounds,now}};
use lettre::{message::Mailbox, transport::smtp::authentication::Credentials, AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use sqlx::FromRow;
use std::{env,time::Duration};

#[derive(FromRow)]
struct Recipient {id:i64,email:String,name:String,year:i32}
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
    // One consolidated reminder per person, year and event across all their groups.
    let recipients=sqlx::query_as::<_,Recipient>("SELECT DISTINCT u.id,u.email,u.name,s.year FROM users u JOIN memberships m ON m.user_id=u.id JOIN seasons s ON s.group_id=m.group_id WHERE u.reminders=1 AND u.provider!='demo'").fetch_all(&app.db).await?;
    for r in recipients{
        let (open,lock,judging,reveal)=bounds(r.year);
        let (kind,subject,body)=if n>=open&&n<lock {
            let missing:i64=sqlx::query_scalar("SELECT COUNT(*) FROM questions q JOIN seasons s ON s.id=q.season_id JOIN memberships m ON m.group_id=s.group_id LEFT JOIN answers a ON a.question_id=q.id AND a.user_id=m.user_id WHERE m.user_id=? AND s.year=? AND q.status='approved' AND a.question_id IS NULL").bind(r.id).bind(r.year).fetch_one(&app.db).await?;
            if missing==0{continue}
            if n<lock-86400 {("opening",format!("Spådommene for {} er åpne!",r.year),format!("Du har {missing} ubesvarte spørsmål på tvers av gruppene dine."))}
            else{("deadline",format!("Siste sjanse til å spå {}",r.year),format!("Du har {missing} ubesvarte spørsmål. Svar før midnatt."))}
        }else if n>=judging&&n<reveal{
            let tasks:i64=sqlx::query_scalar("SELECT COUNT(*) FROM questions q JOIN seasons s ON s.id=q.season_id WHERE q.judge_id=? AND s.year=? AND q.status='approved' AND q.outcome IS NULL").bind(r.id).bind(r.year).fetch_one(&app.db).await?;
            if tasks==0{continue}
            ("judging",format!("Tid for å dømme {}",r.year),format!("Du er dommer for {tasks} spørsmål som fortsatt mangler fasit."))
        }else if n>=reveal&&n<reveal+7*86400{
            ("results",format!("Hvem ble årets profet i {}?",r.year),"Resultatene er tilgjengelige. Se hvordan spådommene traff!".into())
        }else{continue};
        let already:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM mail_log WHERE user_id=? AND year=? AND kind=?)").bind(r.id).bind(r.year).bind(kind).fetch_one(&app.db).await?;
        if already{continue}
        let Ok(to)=r.email.parse::<Mailbox>() else{continue};
        let email=Message::builder().from(from.clone()).to(to).subject(subject).body(format!("Hei {}!\n\n{}\n\nÅpne {}\n\nDu kan slå av slike e-poster under Innstillinger.\n— Årets profet",r.name,body,app.cfg.base));
        let Ok(email)=email else{continue};
        match mailer.send(email).await{
            Ok(_)=>{sqlx::query("INSERT OR IGNORE INTO mail_log(user_id,year,kind,sent_at) VALUES(?,?,?,?)").bind(r.id).bind(r.year).bind(kind).bind(n).execute(&app.db).await?;}
            Err(e)=>tracing::warn!(error=%e,"SMTP delivery failed; will retry")
        }
    }
    Ok(())
}

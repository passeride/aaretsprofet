use chrono::{DateTime, TimeZone, Utc};
use chrono_tz::Europe::Oslo;
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase { Proposals, Waiting, Answers, Sealed, Judging, Results }

pub fn oslo_midnight(y:i32,m:u32,d:u32) -> i64 {
    Oslo.with_ymd_and_hms(y,m,d,0,0,0).single().expect("valid Oslo midnight").timestamp()
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Schedule {
    pub proposal_close:i64,
    pub answer_open:i64,
    pub answer_close:i64,
}
impl Schedule {
    pub fn from_overrides(year:i32, proposal_close:Option<i64>, answer_open:Option<i64>, answer_close:Option<i64>) -> Self {
        let d=default_schedule(year);
        Self {proposal_close:proposal_close.unwrap_or(d.proposal_close),answer_open:answer_open.unwrap_or(d.answer_open),answer_close:answer_close.unwrap_or(d.answer_close)}
    }
    pub fn valid(self,year:i32)->bool{
        let earliest=oslo_midnight(year-1,1,1);
        let judging=oslo_midnight(year,12,29);
        self.proposal_close>=earliest && self.answer_open>=earliest &&
        self.answer_open<self.answer_close && self.proposal_close<=self.answer_close &&
        self.answer_close<=judging
    }
    pub fn proposals_open(self, now:i64)->bool { now<self.proposal_close && now<self.answer_close }
    pub fn phase(self,year:i32,now:i64)->Phase {
        if now<self.answer_open {
            if self.proposals_open(now){Phase::Proposals}else{Phase::Waiting}
        } else if now<self.answer_close {Phase::Answers}
        else if now<oslo_midnight(year,12,29){Phase::Sealed}
        else if now<oslo_midnight(year+1,1,1){Phase::Judging}
        else{Phase::Results}
    }
}
pub fn default_schedule(year:i32)->Schedule {
    let answer_open=oslo_midnight(year-1,12,30);
    if year==2027 {
        // Launch exception: participants have all January to make predictions.
        Schedule{proposal_close:oslo_midnight(2027,1,25),answer_open,answer_close:oslo_midnight(2027,2,1)}
    } else {
        Schedule{proposal_close:answer_open,answer_open,answer_close:oslo_midnight(year,1,1)}
    }
}
pub fn bounds(year:i32) -> (i64,i64,i64,i64) {
    let s=default_schedule(year);
    (s.answer_open,s.answer_close,oslo_midnight(year,12,29),oslo_midnight(year+1,1,1))
}
pub fn phase(year:i32,now:i64)->Phase {default_schedule(year).phase(year,now)}
pub fn now() -> i64 { Utc::now().timestamp() }
pub fn date(ts:i64) -> String { DateTime::from_timestamp(ts,0).unwrap().with_timezone(&Oslo).format("%d.%m.%Y").to_string() }
pub fn normalized(s:&str) -> String { s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase() }
pub fn number(s:&str) -> Option<f64> { s.trim().replace(',',".").parse::<f64>().ok().filter(|n| n.is_finite()) }
pub fn valid_answer(kind:&str, options:&[String], value:&str) -> bool {
    let value=value.trim();
    if value.is_empty() || value.chars().count()>500 {return false}
    match kind {
        "yesno" => matches!(value,"Ja"|"Nei"),
        "choice" => options.iter().any(|o|o==value),
        "number" => number(value).is_some(),
        "text" => true,
        _ => false
    }
}
pub fn valid_outcome(kind:&str, options:&[String], outcome:&str) -> bool {
    if kind=="text" {
        let variants=outcome.split('|').collect::<Vec<_>>();
        !variants.is_empty() && variants.len()<=20 && variants.iter().all(|v|valid_answer(kind,options,v))
    } else {valid_answer(kind,options,outcome)}
}
pub fn correct(kind:&str, answer:&str, outcome:&str, tolerance:f64) -> bool {
    if kind=="number" {
        return matches!((number(answer),number(outcome)),(Some(a),Some(b)) if (a-b).abs()<=tolerance);
    }
    if kind=="text" {return outcome.split('|').any(|v|normalized(v)==normalized(answer))}
    answer==outcome
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn deadlines() {
        let (a,b,c,d)=bounds(2027);
        assert_eq!(phase(2027,a-1),Phase::Proposals);
        assert_eq!(phase(2027,a),Phase::Answers);
        assert_eq!(phase(2027,b),Phase::Sealed);
        assert_eq!(phase(2027,c),Phase::Judging);
        assert_eq!(phase(2027,d),Phase::Results);
        assert_eq!(date(a),"30.12.2026");
        assert_eq!(date(b),"01.02.2027");
        assert!(default_schedule(2027).proposals_open(a));
        assert!(!default_schedule(2027).proposals_open(oslo_midnight(2027,1,25)));
        assert_eq!(phase(2027,oslo_midnight(2027,1,31)),Phase::Answers);
        let later=default_schedule(2028);
        assert!(!later.proposals_open(later.answer_open));
        assert_eq!(later.answer_close-later.answer_open,2*86400);
        let custom=Schedule{proposal_close:oslo_midnight(2027,1,15),answer_open:oslo_midnight(2027,1,20),answer_close:oslo_midnight(2027,3,1)};
        assert!(custom.valid(2027));
        assert_eq!(custom.phase(2027,oslo_midnight(2027,1,17)),Phase::Waiting);
        assert_eq!(custom.phase(2027,oslo_midnight(2027,2,1)),Phase::Answers);
        assert_eq!(custom.phase(2027,custom.answer_close),Phase::Sealed);
    }
    #[test] fn scoring() {
        assert!(correct("number","3,7","4",0.31));
        assert!(!correct("number","NaN","4",2.));
        assert!(correct("text","  Molde  FK ","Molde FK|MFK",0.));
        assert!(!correct("yesno","Nei","Ja",0.));
        assert!(!valid_answer("choice",&["A".into()],"B"));
        assert!(!valid_outcome("text",&[],"a| "));
    }
}

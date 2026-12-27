use chrono::{DateTime, TimeZone, Utc};
use chrono_tz::Europe::Oslo;
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase { Proposals, Answers, Sealed, Judging, Results }

pub fn bounds(year: i32) -> (i64,i64,i64,i64) {
    let at = |y,m,d| Oslo.with_ymd_and_hms(y,m,d,0,0,0).single().expect("valid Oslo midnight").timestamp();
    (at(year-1,12,30), at(year,1,1), at(year,12,29), at(year+1,1,1))
}
pub fn phase(year:i32, now:i64) -> Phase {
    let (open,lock,judge,results)=bounds(year);
    if now < open {Phase::Proposals}
    else if now < lock {Phase::Answers}
    else if now < judge {Phase::Sealed}
    else if now < results {Phase::Judging}
    else {Phase::Results}
}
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
        assert_eq!(b-a,2*86400);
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

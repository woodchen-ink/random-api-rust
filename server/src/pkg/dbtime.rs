//! 数据库时间列的读写格式。
//!
//! Go 版 (GORM + glebarez/sqlite) 把时间写成 `2006-01-02 15:04:05.999999999-07:00`;
//! 这里写入同一格式 (业务时区), 保证新旧版本可以互相读取同一个 data.db。

use chrono::{DateTime, FixedOffset, NaiveDateTime, SecondsFormat, TimeZone, Utc};
use rust_web_utils::timex;

/// 当前时间的数据库写入格式
pub fn now() -> String {
    format(&Utc::now())
}

/// 任意时间转数据库写入格式 (业务时区)
pub fn format<T: TimeZone>(t: &DateTime<T>) -> String {
    timex::in_loc(t)
        .format("%Y-%m-%d %H:%M:%S%.f%:z")
        .to_string()
}

/// 解析数据库中的时间文本; 兼容 RFC3339、Go 写入格式与无时区格式 (按 UTC)
pub fn parse(raw: &str) -> Option<DateTime<Utc>> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    if let Ok(t) = DateTime::parse_from_rfc3339(raw) {
        return Some(t.with_timezone(&Utc));
    }
    for fmt in [
        "%Y-%m-%d %H:%M:%S%.f%:z",
        "%Y-%m-%d %H:%M:%S%.f%z",
        "%Y-%m-%dT%H:%M:%S%.f%:z",
    ] {
        if let Ok(t) = DateTime::<FixedOffset>::parse_from_str(raw, fmt) {
            return Some(t.with_timezone(&Utc));
        }
    }
    for fmt in ["%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%dT%H:%M:%S%.f"] {
        if let Ok(t) = NaiveDateTime::parse_from_str(raw, fmt) {
            return Some(t.and_utc());
        }
    }
    None
}

/// 数据库时间文本转对外 RFC3339 (业务时区); 无法解析时返回 `None`
pub fn to_rfc3339(raw: Option<&str>) -> Option<String> {
    raw.and_then(parse).map(|t| rfc3339(&t))
}

/// 时间转对外 RFC3339 (业务时区, 精确到秒)
pub fn rfc3339(t: &DateTime<Utc>) -> String {
    timex::in_loc(t).to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// 业务时区的今天, `YYYY-MM-DD`
pub fn today() -> String {
    timex::now().format("%Y-%m-%d").to_string()
}

/// 业务时区今天往前 `days_back` 天的日期, `YYYY-MM-DD`
pub fn day_offset(days_back: i64) -> String {
    (timex::now() - chrono::Duration::days(days_back))
        .format("%Y-%m-%d")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_go_format() {
        let t = parse("2025-06-14 18:33:05.991348354+08:00").unwrap();
        assert_eq!(
            t.to_rfc3339_opts(SecondsFormat::Secs, true),
            "2025-06-14T10:33:05Z"
        );
        assert!(parse("2025-06-15 23:34:00.5696264+08:00").is_some());
        assert!(parse("2025-06-15 23:34:00+08:00").is_some());
        assert!(parse("2025-06-15T23:34:00Z").is_some());
        assert!(parse("2025-06-15 23:34:00").is_some());
        assert!(parse("").is_none());
        assert!(parse("garbage").is_none());
    }

    #[test]
    fn round_trip() {
        timex::init("Asia/Shanghai").unwrap();
        let s = now();
        assert!(parse(&s).is_some(), "{s}");
        assert!(s.ends_with("+08:00"));
    }
}

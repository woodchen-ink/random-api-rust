//! 来源域名统计与 Referer 黑名单。
//!
//! 请求按 (domain, path) 在内存累加, 每分钟批量 upsert 到 `domain_stats` (累计) 与 `daily_domain_stats` (按日);
//! 查询时把尚未落库的内存部分合并进结果。黑名单整表加载到内存, 修改后重载。

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, RwLock};

use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::SqlitePool;

use super::error::{ServiceError, ServiceResult};
use crate::model::BlockedDomainRow;
use crate::pkg::dbtime;

pub const DIRECT: &str = "direct";
pub const UNKNOWN: &str = "unknown";
const TOP_N: usize = 30;
pub const RETENTION_DAYS: i64 = 90;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Range {
    Day,
    Week,
    Month,
    Total,
}

impl Range {
    pub fn parse(raw: &str) -> Option<Self> {
        Some(match raw {
            "24h" => Self::Day,
            "7d" => Self::Week,
            "30d" => Self::Month,
            "total" => Self::Total,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Day => "24h",
            Self::Week => "7d",
            Self::Month => "30d",
            Self::Total => "total",
        }
    }

    fn days(self) -> Option<i64> {
        match self {
            Self::Day => Some(1),
            Self::Week => Some(7),
            Self::Month => Some(30),
            Self::Total => None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DomainCount {
    pub domain: String,
    pub count: u64,
    pub is_blocked: bool,
    /// direct / unknown 是占位来源, 不能禁用
    pub blockable: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PathCount {
    pub path: String,
    pub count: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyPoint {
    pub date: String,
    pub count: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub today: u64,
    pub week: u64,
    pub month: u64,
    pub total: u64,
}

#[derive(Default)]
struct Batch {
    count: u64,
    last_seen: Option<DateTime<Utc>>,
}

pub struct DomainStats {
    db: SqlitePool,
    pending: Mutex<HashMap<(String, String), Batch>>,
    blocked: RwLock<HashSet<String>>,
}

/// 从 Referer 取主机名 (小写); 无 Referer 为 `direct`, 解析不出主机为 `unknown`
pub fn extract_domain(referer: Option<&str>) -> String {
    let Some(r) = referer.map(str::trim).filter(|r| !r.is_empty()) else {
        return DIRECT.into();
    };
    match url::Url::parse(r)
        .ok()
        .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
    {
        Some(h) if !h.is_empty() => h.trim_start_matches('[').trim_end_matches(']').to_owned(),
        _ => UNKNOWN.into(),
    }
}

impl DomainStats {
    pub fn new(db: SqlitePool) -> Self {
        Self {
            db,
            pending: Mutex::new(HashMap::new()),
            blocked: RwLock::new(HashSet::new()),
        }
    }

    pub fn is_blocked(&self, domain: &str) -> bool {
        self.blocked
            .read()
            .map(|s| s.contains(domain))
            .unwrap_or(false)
    }

    pub fn record(&self, domain: String, path: &str) {
        let now = Utc::now();
        if let Ok(mut p) = self.pending.lock() {
            let b = p.entry((domain, path.to_owned())).or_default();
            b.count += 1;
            b.last_seen = Some(now);
        }
    }

    pub async fn reload_blocked(&self) -> Result<(), sqlx::Error> {
        let rows: Vec<String> =
            sqlx::query_scalar("SELECT domain FROM blocked_domains WHERE deleted_at IS NULL")
                .fetch_all(&self.db)
                .await?;
        let set = rows.into_iter().map(|d| d.to_ascii_lowercase()).collect();
        if let Ok(mut b) = self.blocked.write() {
            *b = set;
        }
        Ok(())
    }

    pub async fn set_blocked(
        &self,
        domain: &str,
        blocked: bool,
        reason: &str,
    ) -> ServiceResult<String> {
        let domain = domain.trim().to_ascii_lowercase();
        if domain.is_empty() {
            return Err(ServiceError::Invalid("domain is required"));
        }
        if domain == DIRECT || domain == UNKNOWN {
            return Err(ServiceError::Invalid(
                "placeholder domain cannot be blocked",
            ));
        }
        if blocked {
            let now = dbtime::now();
            sqlx::query(
                "INSERT INTO blocked_domains (domain, reason, created_at, updated_at) VALUES (?, ?, ?, ?)
                 ON CONFLICT (domain) DO UPDATE SET reason = excluded.reason, updated_at = excluded.updated_at, deleted_at = NULL",
            )
            .bind(&domain)
            .bind(reason.trim())
            .bind(&now)
            .bind(&now)
            .execute(&self.db)
            .await?;
        } else {
            sqlx::query("DELETE FROM blocked_domains WHERE domain = ?")
                .bind(&domain)
                .execute(&self.db)
                .await?;
        }
        self.reload_blocked().await?;
        Ok(domain)
    }

    pub async fn list_blocked(&self) -> Result<Vec<BlockedDomainRow>, sqlx::Error> {
        sqlx::query_as(
            "SELECT id, domain, reason, created_at FROM blocked_domains WHERE deleted_at IS NULL ORDER BY created_at DESC",
        )
        .fetch_all(&self.db)
        .await
    }

    /// 内存批次落库; 失败时把批次放回, 下一轮重试
    pub async fn flush(&self) {
        let batch = match self.pending.lock() {
            Ok(mut p) if !p.is_empty() => std::mem::take(&mut *p),
            _ => return,
        };
        if let Err(e) = self.write_batch(&batch).await {
            tracing::error!(error = %e, entries = batch.len(), "flush domain stats failed, will retry");
            if let Ok(mut p) = self.pending.lock() {
                for (k, b) in batch {
                    let cur = p.entry(k).or_default();
                    cur.count += b.count;
                    cur.last_seen = cur.last_seen.max(b.last_seen);
                }
            }
        }
    }

    async fn write_batch(
        &self,
        batch: &HashMap<(String, String), Batch>,
    ) -> Result<(), sqlx::Error> {
        let today = dbtime::today();
        let now = dbtime::now();
        let mut tx = self.db.begin().await?;
        for ((domain, path), b) in batch {
            let count = i64::try_from(b.count).unwrap_or(i64::MAX);
            let last_seen = b
                .last_seen
                .as_ref()
                .map(dbtime::format)
                .unwrap_or_else(|| now.clone());
            sqlx::query(
                "INSERT INTO domain_stats (domain, path, count, last_seen, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?)
                 ON CONFLICT (domain, path) DO UPDATE SET count = count + excluded.count,
                   last_seen = excluded.last_seen, updated_at = excluded.updated_at",
            )
            .bind(domain)
            .bind(path)
            .bind(count)
            .bind(&last_seen)
            .bind(&now)
            .bind(&now)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "INSERT INTO daily_domain_stats (domain, path, date, count, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?)
                 ON CONFLICT (domain, path, date) DO UPDATE SET count = count + excluded.count, updated_at = excluded.updated_at",
            )
            .bind(domain)
            .bind(path)
            .bind(&today)
            .bind(count)
            .bind(&now)
            .bind(&now)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await
    }

    pub async fn cleanup(&self) -> Result<u64, sqlx::Error> {
        let cutoff = dbtime::day_offset(RETENTION_DAYS);
        Ok(sqlx::query("DELETE FROM daily_domain_stats WHERE date < ?")
            .bind(cutoff)
            .execute(&self.db)
            .await?
            .rows_affected())
    }

    fn pending_by_domain(&self, only_domain: Option<&str>) -> HashMap<String, u64> {
        let mut out = HashMap::new();
        if let Ok(p) = self.pending.lock() {
            for ((d, path), b) in p.iter() {
                match only_domain {
                    Some(od) if od == d => *out.entry(path.clone()).or_default() += b.count,
                    Some(_) => {}
                    None => *out.entry(d.clone()).or_default() += b.count,
                }
            }
        }
        out
    }

    async fn domain_counts(&self, range: Range) -> Result<HashMap<String, u64>, sqlx::Error> {
        let rows: Vec<(String, i64)> = match range.days() {
            Some(days) => sqlx::query_as(
                "SELECT domain, SUM(count) FROM daily_domain_stats
                 WHERE date >= ? AND date <= ? AND deleted_at IS NULL GROUP BY domain",
            )
            .bind(dbtime::day_offset(days - 1))
            .bind(dbtime::today())
            .fetch_all(&self.db)
            .await?,
            None => sqlx::query_as("SELECT domain, SUM(count) FROM domain_stats WHERE deleted_at IS NULL GROUP BY domain")
                .fetch_all(&self.db)
                .await?,
        };
        let mut counts: HashMap<String, u64> = HashMap::new();
        for (d, c) in rows {
            *counts.entry(d).or_default() += u64::try_from(c).unwrap_or(0);
        }
        for (d, c) in self.pending_by_domain(None) {
            *counts.entry(d).or_default() += c;
        }
        Ok(counts)
    }

    /// 某时间范围内按域名聚合的 Top 30
    pub async fn top_domains(&self, range: Range) -> Result<Vec<DomainCount>, sqlx::Error> {
        let counts = self.domain_counts(range).await?;
        let blocked = self.blocked.read().map(|b| b.clone()).unwrap_or_default();
        let mut list: Vec<DomainCount> = counts
            .into_iter()
            .map(|(domain, count)| DomainCount {
                is_blocked: blocked.contains(&domain),
                blockable: domain != DIRECT && domain != UNKNOWN,
                domain,
                count,
            })
            .collect();
        list.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.domain.cmp(&b.domain)));
        list.truncate(TOP_N);
        Ok(list)
    }

    /// 各时间范围的全量访问合计 (不受 Top 30 截断影响)
    pub async fn summary(&self) -> Result<Summary, sqlx::Error> {
        let sum = |m: HashMap<String, u64>| m.values().sum::<u64>();
        Ok(Summary {
            today: sum(self.domain_counts(Range::Day).await?),
            week: sum(self.domain_counts(Range::Week).await?),
            month: sum(self.domain_counts(Range::Month).await?),
            total: sum(self.domain_counts(Range::Total).await?),
        })
    }

    pub async fn domain_paths(
        &self,
        domain: &str,
        range: Range,
    ) -> Result<Vec<PathCount>, sqlx::Error> {
        let domain = domain.trim().to_ascii_lowercase();
        let rows: Vec<(String, i64)> = match range.days() {
            Some(days) => sqlx::query_as(
                "SELECT path, SUM(count) FROM daily_domain_stats
                 WHERE domain = ? AND date >= ? AND date <= ? AND deleted_at IS NULL GROUP BY path",
            )
            .bind(&domain)
            .bind(dbtime::day_offset(days - 1))
            .bind(dbtime::today())
            .fetch_all(&self.db)
            .await?,
            None => sqlx::query_as(
                "SELECT path, SUM(count) FROM domain_stats WHERE domain = ? AND deleted_at IS NULL GROUP BY path",
            )
            .bind(&domain)
            .fetch_all(&self.db)
            .await?,
        };
        let mut counts: HashMap<String, u64> = HashMap::new();
        for (p, c) in rows {
            *counts.entry(p).or_default() += u64::try_from(c).unwrap_or(0);
        }
        for (p, c) in self.pending_by_domain(Some(&domain)) {
            *counts.entry(p).or_default() += c;
        }
        let mut list: Vec<PathCount> = counts
            .into_iter()
            .map(|(path, count)| PathCount { path, count })
            .collect();
        list.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.path.cmp(&b.path)));
        Ok(list)
    }

    /// 最近 `days` 天每日总量, 日期升序, 缺失日补 0
    pub async fn daily_series(&self, days: i64) -> Result<Vec<DailyPoint>, sqlx::Error> {
        let days = days.clamp(1, RETENTION_DAYS);
        let rows: Vec<(String, i64)> = sqlx::query_as(
            "SELECT date, SUM(count) FROM daily_domain_stats
             WHERE date >= ? AND date <= ? AND deleted_at IS NULL GROUP BY date",
        )
        .bind(dbtime::day_offset(days - 1))
        .bind(dbtime::today())
        .fetch_all(&self.db)
        .await?;
        let mut by_date: HashMap<String, u64> = rows
            .into_iter()
            .map(|(d, c)| (d, u64::try_from(c).unwrap_or(0)))
            .collect();
        let pending: u64 = self.pending_by_domain(None).values().sum();
        *by_date.entry(dbtime::today()).or_default() += pending;

        Ok((0..days)
            .rev()
            .map(|back| {
                let date = dbtime::day_offset(back);
                let count = by_date.get(&date).copied().unwrap_or(0);
                DailyPoint { date, count }
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domains() {
        assert_eq!(extract_domain(None), "direct");
        assert_eq!(extract_domain(Some("")), "direct");
        assert_eq!(
            extract_domain(Some("https://Blog.Example.com/a?b")),
            "blog.example.com"
        );
        assert_eq!(extract_domain(Some("not a url")), "unknown");
    }
}

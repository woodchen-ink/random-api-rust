//! SQLite 连接池、迁移与旧数据兼容处理。

use std::path::Path;
use std::str::FromStr;
use std::time::Duration;

use anyhow::Context;
use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};

/// 打开 `<data_dir>/data.db` (与 Go 版同一文件), 执行迁移与兼容处理
pub async fn connect(data_dir: &Path) -> anyhow::Result<SqlitePool> {
    tokio::fs::create_dir_all(data_dir)
        .await
        .with_context(|| format!("create data dir {}", data_dir.display()))?;
    let db_path = data_dir.join("data.db");

    let opts = SqliteConnectOptions::from_str(&format!("sqlite://{}", db_path.display()))
        .context("build sqlite options")?
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .busy_timeout(Duration::from_secs(5))
        // 旧库存在指向软删除行的外键, 开启约束会让历史数据写入失败, 保持 Go 版默认的关闭状态
        .foreign_keys(false);

    let pool = SqlitePoolOptions::new()
        .max_connections(4)
        .acquire_timeout(Duration::from_secs(10))
        .connect_with(opts)
        .await
        .with_context(|| format!("open database {}", db_path.display()))?;

    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .context("run migrations")?;
    normalize_daily_dates(&pool)
        .await
        .context("normalize daily_domain_stats dates")?;
    purge_soft_deleted(&pool)
        .await
        .context("purge soft-deleted rows")?;

    tracing::info!(path = %db_path.display(), "database ready");
    Ok(pool)
}

/// Go 版把每日统计的 `date` 写成 "YYYY-MM-DD HH:MM:SS+08:00" (UTC 零点), Rust 版统一为 "YYYY-MM-DD"。
/// 每次启动执行, 幂等: 旧格式行按 UTC 日期合并进新格式行后删除; 期间回滚到 Go 版写入的行下次启动同样会被合并
pub async fn normalize_daily_dates(pool: &SqlitePool) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    let merged = sqlx::query(
        "INSERT INTO daily_domain_stats (domain, path, date, count, created_at, updated_at)
         SELECT domain, path, date(date), SUM(count), MIN(created_at), MAX(updated_at)
         FROM daily_domain_stats
         WHERE length(date) > 10 AND deleted_at IS NULL AND date(date) IS NOT NULL
         GROUP BY domain, path, date(date)
         ON CONFLICT (domain, path, date) DO UPDATE SET count = count + excluded.count",
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    sqlx::query("DELETE FROM daily_domain_stats WHERE length(date) > 10")
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    if merged > 0 {
        tracing::info!(rows = merged, "normalized legacy daily_domain_stats dates");
    }
    Ok(())
}

/// GORM 软删除留下的行在业务上已不存在, 却仍占着 name / url 唯一索引, 导致同名端点无法重建; 启动时物理清除
async fn purge_soft_deleted(pool: &SqlitePool) -> Result<(), sqlx::Error> {
    for table in [
        "api_endpoints",
        "data_sources",
        "url_replace_rules",
        "domain_stats",
        "daily_domain_stats",
        "blocked_domains",
    ] {
        // table 来自固定列表, 不存在注入
        let n = sqlx::query(sqlx::AssertSqlSafe(format!(
            "DELETE FROM {table} WHERE deleted_at IS NOT NULL"
        )))
        .execute(pool)
        .await?
        .rows_affected();
        if n > 0 {
            tracing::info!(table, rows = n, "purged soft-deleted rows");
        }
    }
    Ok(())
}

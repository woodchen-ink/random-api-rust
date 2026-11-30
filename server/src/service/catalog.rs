//! 端点 / 数据源 / 替换规则的内存快照。
//!
//! 随机请求是热路径, 只读快照, 不查库; 管理端任何写操作后调用 [`Catalog::reload`] 整体重建。
//! 数据量是几十个端点的量级, 整体重建比增量维护简单且足够快。

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use sqlx::SqlitePool;

use crate::model::{DataSourceRow, EndpointRow, SourceType, UrlRuleRow};

#[derive(Debug)]
pub struct SourceEntry {
    pub id: i64,
    pub kind: SourceType,
    pub config: String,
}

#[derive(Debug)]
pub struct EndpointEntry {
    pub id: i64,
    pub name: String,
    pub url: String,
    pub description: String,
    pub is_active: bool,
    pub show_on_homepage: bool,
    /// 只含启用且类型合法的数据源
    pub sources: Vec<Arc<SourceEntry>>,
    /// 只含启用的、绑定本端点的规则 (from, to)
    pub rules: Vec<(String, String)>,
}

#[derive(Debug, Default)]
pub struct Snapshot {
    /// 按 sort_order 升序、创建时间倒序
    pub ordered: Vec<Arc<EndpointEntry>>,
    by_url: HashMap<String, Arc<EndpointEntry>>,
    by_id: HashMap<i64, Arc<EndpointEntry>>,
    /// 未绑定端点的全局规则, 对所有端点生效
    pub global_rules: Vec<(String, String)>,
}

impl Snapshot {
    /// 按路径查启用的端点
    pub fn active_by_url(&self, url: &str) -> Option<&Arc<EndpointEntry>> {
        self.by_url.get(url).filter(|e| e.is_active)
    }

    pub fn by_id(&self, id: i64) -> Option<&Arc<EndpointEntry>> {
        self.by_id.get(&id)
    }
}

pub struct Catalog {
    db: SqlitePool,
    snapshot: RwLock<Arc<Snapshot>>,
}

impl Catalog {
    pub fn new(db: SqlitePool) -> Self {
        Self {
            db,
            snapshot: RwLock::new(Arc::new(Snapshot::default())),
        }
    }

    pub fn snapshot(&self) -> Arc<Snapshot> {
        // 读锁中毒只可能来自 reload 里 panic, reload 不含可能 panic 的代码; 中毒时仍取旧快照
        match self.snapshot.read() {
            Ok(g) => g.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    pub async fn reload(&self) -> Result<(), sqlx::Error> {
        let endpoints: Vec<EndpointRow> = sqlx::query_as(
            "SELECT id, name, url, description, is_active, show_on_homepage, sort_order, created_at, updated_at
             FROM api_endpoints WHERE deleted_at IS NULL
             ORDER BY sort_order ASC, created_at DESC",
        )
        .fetch_all(&self.db)
        .await?;
        let sources: Vec<DataSourceRow> = sqlx::query_as(
            "SELECT id, endpoint_id, name, type, config, is_active, last_sync, created_at, updated_at
             FROM data_sources WHERE deleted_at IS NULL AND is_active = 1 ORDER BY id",
        )
        .fetch_all(&self.db)
        .await?;
        let rules: Vec<UrlRuleRow> = sqlx::query_as(
            "SELECT id, endpoint_id, name, from_url, to_url, is_active, created_at, updated_at
             FROM url_replace_rules WHERE deleted_at IS NULL AND is_active = 1 ORDER BY id",
        )
        .fetch_all(&self.db)
        .await?;

        let snap = build_snapshot(endpoints, sources, rules);
        match self.snapshot.write() {
            Ok(mut g) => *g = Arc::new(snap),
            Err(poisoned) => *poisoned.into_inner() = Arc::new(snap),
        }
        Ok(())
    }
}

fn build_snapshot(
    endpoints: Vec<EndpointRow>,
    sources: Vec<DataSourceRow>,
    rules: Vec<UrlRuleRow>,
) -> Snapshot {
    let mut sources_by_ep: HashMap<i64, Vec<Arc<SourceEntry>>> = HashMap::new();
    for s in sources {
        let Some(kind) = s.source_type() else {
            tracing::warn!(source_id = s.id, kind = %s.kind, "skip data source with unknown type");
            continue;
        };
        sources_by_ep
            .entry(s.endpoint_id)
            .or_default()
            .push(Arc::new(SourceEntry {
                id: s.id,
                kind,
                config: s.config,
            }));
    }

    let mut rules_by_ep: HashMap<i64, Vec<(String, String)>> = HashMap::new();
    let mut global_rules = Vec::new();
    for r in rules {
        if r.from_url.is_empty() {
            continue;
        }
        match r.endpoint_id {
            Some(id) if id > 0 => rules_by_ep
                .entry(id)
                .or_default()
                .push((r.from_url, r.to_url)),
            _ => global_rules.push((r.from_url, r.to_url)),
        }
    }

    let mut snap = Snapshot {
        global_rules,
        ..Snapshot::default()
    };
    for e in endpoints {
        let entry = Arc::new(EndpointEntry {
            id: e.id,
            sources: sources_by_ep.remove(&e.id).unwrap_or_default(),
            rules: rules_by_ep.remove(&e.id).unwrap_or_default(),
            name: e.name,
            url: e.url,
            description: e.description.unwrap_or_default(),
            is_active: e.is_active,
            show_on_homepage: e.show_on_homepage,
        });
        snap.by_url.insert(entry.url.clone(), entry.clone());
        snap.by_id.insert(entry.id, entry.clone());
        snap.ordered.push(entry);
    }
    snap
}

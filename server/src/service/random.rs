//! 随机地址解析: 端点路径 → 随机选一个启用的数据源 → 随机选一个 URL → 应用替换规则

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use rand::RngExt;
use rand::seq::{IndexedRandom, SliceRandom};

use super::catalog::{Catalog, EndpointEntry, Snapshot, SourceEntry};
use super::fetch;
use super::url_cache::UrlCache;
use crate::model::{EndpointRefConfig, SourceType};

/// 端点引用端点的最大嵌套深度, 防止 A→B→A 形成死循环
const MAX_DEPTH: u8 = 5;

#[derive(Debug, thiserror::Error)]
pub enum ResolveError {
    #[error("endpoint not found")]
    EndpointNotFound,
    /// 端点存在但当前拿不到任何 URL (无启用数据源、数据源为空、上游失败等), 原因进日志
    #[error("no url available: {0}")]
    Unavailable(String),
}

pub struct Resolver {
    catalog: Arc<Catalog>,
    cache: UrlCache,
    http: reqwest::Client,
}

type BoxFut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

impl Resolver {
    pub fn new(catalog: Arc<Catalog>, cache: UrlCache, http: reqwest::Client) -> Self {
        Self {
            catalog,
            cache,
            http,
        }
    }

    /// `path` 为去掉开头 `/` 的请求路径, 与端点的 `url` 字段直接比较
    pub async fn resolve(&self, path: &str) -> Result<String, ResolveError> {
        let snap = self.catalog.snapshot();
        let entry = snap
            .active_by_url(path)
            .ok_or(ResolveError::EndpointNotFound)?
            .clone();
        self.resolve_entry(snap, entry, 0).await
    }

    /// 按随机顺序尝试端点的各个数据源, 第一个成功的即返回; 全部失败才报错, 单个上游故障不影响整个端点
    fn resolve_entry(
        &self,
        snap: Arc<Snapshot>,
        entry: Arc<EndpointEntry>,
        depth: u8,
    ) -> BoxFut<'_, Result<String, ResolveError>> {
        Box::pin(async move {
            if entry.sources.is_empty() {
                return Err(ResolveError::Unavailable(format!(
                    "endpoint {} has no active source",
                    entry.id
                )));
            }
            let mut order: Vec<&Arc<SourceEntry>> = entry.sources.iter().collect();
            order.shuffle(&mut rand::rng());
            // 列表型数据源还没加载好 (冷启动 / 刚改配置) 时不让请求干等: 有其它可用数据源就先用它们,
            // 未就绪的在后台加载; 只有别无选择时才等待加载 (受 10 秒总预算约束)
            let (ready, cold): (Vec<_>, Vec<_>) = order
                .into_iter()
                .partition(|s| s.kind.is_realtime() || self.cache.get(s.id).is_some());
            if !ready.is_empty() {
                for s in &cold {
                    self.cache.warm(s.id, s.kind, &s.config);
                }
            }

            let mut last_err = String::new();
            for source in ready.into_iter().chain(cold) {
                match self.resolve_source(&snap, source, depth).await {
                    Ok(url) => return Ok(apply_rules(url, &entry.rules, &snap.global_rules)),
                    Err(e) => {
                        tracing::warn!(endpoint_id = entry.id, source_id = source.id, error = %e, "data source failed, trying next");
                        last_err = e;
                    }
                }
            }
            Err(ResolveError::Unavailable(format!(
                "endpoint {} all sources failed, last: {last_err}",
                entry.id
            )))
        })
    }

    async fn resolve_source(
        &self,
        snap: &Arc<Snapshot>,
        source: &SourceEntry,
        depth: u8,
    ) -> Result<String, String> {
        match source.kind {
            SourceType::Endpoint => {
                if depth >= MAX_DEPTH {
                    return Err("endpoint nesting too deep".into());
                }
                let cfg: EndpointRefConfig = serde_json::from_str(&source.config)
                    .map_err(|e| format!("invalid config: {e}"))?;
                let target_id = *cfg
                    .endpoint_ids
                    .choose(&mut rand::rng())
                    .ok_or("no endpoint ids")?;
                let target = snap
                    .by_id(target_id)
                    .filter(|t| t.is_active)
                    .cloned()
                    .ok_or_else(|| {
                        format!("referenced endpoint {target_id} missing or inactive")
                    })?;
                self.resolve_entry(snap.clone(), target, depth + 1)
                    .await
                    .map_err(|e| e.to_string())
            }
            SourceType::ApiGet | SourceType::ApiPost => {
                let urls = fetch::api::fetch(&self.http, &source.config).await?;
                pick(&urls).ok_or_else(|| "api returned no url".into())
            }
            SourceType::Manual | SourceType::Lankong | SourceType::S3 => {
                let urls = self
                    .cache
                    .load(source.id, source.kind, &source.config, false)
                    .await?;
                pick(&urls).ok_or_else(|| "source is empty".into())
            }
        }
    }
}

fn pick(urls: &[String]) -> Option<String> {
    if urls.is_empty() {
        return None;
    }
    let i = rand::rng().random_range(0..urls.len());
    urls.get(i).cloned()
}

/// 先应用端点自身的规则, 再应用全局规则; 均为纯文本替换
pub fn apply_rules(
    mut url: String,
    own: &[(String, String)],
    global: &[(String, String)],
) -> String {
    for (from, to) in own.iter().chain(global) {
        if url.contains(from.as_str()) {
            url = url.replace(from.as_str(), to);
        }
    }
    url
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_order() {
        let own = vec![("a.com".to_owned(), "b.com".to_owned())];
        let global = vec![("b.com".to_owned(), "c.com".to_owned())];
        assert_eq!(
            apply_rules("https://a.com/x".into(), &own, &global),
            "https://c.com/x"
        );
        assert_eq!(
            apply_rules("https://z.com/x".into(), &own, &[]),
            "https://z.com/x"
        );
    }
}

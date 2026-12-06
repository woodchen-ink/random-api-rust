//! 列表型数据源拉取进度: 每个数据源只保留最近一次, 仅存内存, 供后台轮询展示。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Utc};

/// 拉取成功但一个地址都没有时记录的错误
pub const ERR_NO_URL: &str = "data source returned no url";

#[derive(Debug, Clone)]
pub struct SyncProgress {
    pub source_id: i64,
    pub running: bool,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    /// 兰空按相册分组 (S3 选了多个目录时按目录): 当前分组名与序号 (从 1 开始)
    pub group: String,
    pub group_index: usize,
    pub group_count: usize,
    /// 当前分组已完成页数与总页数; 总页数未知 (S3) 为 0
    pub page: u32,
    pub page_count: u32,
    pub collected: usize,
    /// 失败等待重试时的下次重试时间
    pub retry_at: Option<DateTime<Utc>>,
    /// 结束后的结果: 成功为 URL 数, 失败为英文错误
    pub url_count: Option<usize>,
    pub error: String,
}

type Slot = Arc<Mutex<SyncProgress>>;

#[derive(Default)]
pub struct SyncTracker {
    items: Mutex<HashMap<i64, Slot>>,
}

impl SyncTracker {
    /// 开始一次拉取, 覆盖该数据源之前的记录
    pub fn start(&self, source_id: i64) -> Reporter {
        let slot = Arc::new(Mutex::new(SyncProgress {
            source_id,
            running: true,
            started_at: Utc::now(),
            finished_at: None,
            group: String::new(),
            group_index: 0,
            group_count: 0,
            page: 0,
            page_count: 0,
            collected: 0,
            retry_at: None,
            url_count: None,
            error: String::new(),
        }));
        if let Ok(mut m) = self.items.lock() {
            m.insert(source_id, slot.clone());
        }
        Reporter(Some(slot))
    }

    pub fn running(&self, source_id: i64) -> bool {
        let slot = self
            .items
            .lock()
            .ok()
            .and_then(|m| m.get(&source_id).cloned());
        slot.and_then(|s| s.lock().ok().map(|p| p.running))
            .unwrap_or(false)
    }

    pub fn forget(&self, source_id: i64) {
        if let Ok(mut m) = self.items.lock() {
            m.remove(&source_id);
        }
    }

    pub fn snapshot(&self) -> Vec<SyncProgress> {
        let slots: Vec<Slot> = match self.items.lock() {
            Ok(m) => m.values().cloned().collect(),
            Err(_) => return Vec::new(),
        };
        slots
            .iter()
            .filter_map(|s| s.lock().ok().map(|p| p.clone()))
            .collect()
    }
}

/// 拉取过程中上报进度; [`Reporter::none`] 的所有方法为空操作
#[derive(Clone, Default)]
pub struct Reporter(Option<Slot>);

impl Reporter {
    pub fn none() -> Self {
        Self(None)
    }

    fn update(&self, f: impl FnOnce(&mut SyncProgress)) {
        if let Some(slot) = &self.0
            && let Ok(mut p) = slot.lock()
        {
            f(&mut p);
        }
    }

    /// 开始拉取第 `index` 个分组 (从 1 开始)
    pub fn group(&self, name: &str, index: usize, count: usize) {
        self.update(|p| {
            p.group = name.to_owned();
            p.group_index = index;
            p.group_count = count;
            p.page = 0;
            p.page_count = 0;
        });
    }

    /// 当前分组完成第 `page` 页, 本页新增 `added` 个 URL
    pub fn page(&self, page: u32, page_count: u32, added: usize) {
        self.update(|p| {
            p.page = page;
            p.page_count = page_count;
            p.collected += added;
            p.retry_at = None;
        });
    }

    pub fn retry(&self, at: DateTime<Utc>) {
        self.update(|p| p.retry_at = Some(at));
    }

    pub fn finish(&self, result: Result<usize, &str>) {
        self.update(|p| {
            p.running = false;
            p.finished_at = Some(Utc::now());
            p.retry_at = None;
            match result {
                Err(e) => p.error = e.to_owned(),
                Ok(0) => p.error = ERR_NO_URL.to_owned(),
                Ok(n) => p.url_count = Some(n),
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_latest_run() {
        let t = SyncTracker::default();
        let r = t.start(1);
        r.group("12", 1, 2);
        r.page(1, 3, 10);
        r.page(2, 3, 5);
        assert!(t.running(1));
        let p = &t.snapshot()[0];
        assert_eq!((p.page, p.page_count, p.collected), (2, 3, 15));

        r.finish(Ok(15));
        assert!(!t.running(1));
        assert_eq!(t.snapshot()[0].url_count, Some(15));

        let r2 = t.start(1);
        r2.finish(Ok(0));
        assert_eq!(t.snapshot()[0].error, ERR_NO_URL);

        t.forget(1);
        r2.page(1, 1, 1); // 已遗忘的记录上报不影响快照
        assert!(t.snapshot().is_empty());
    }
}

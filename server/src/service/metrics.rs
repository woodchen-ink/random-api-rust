//! 首页展示用的运行指标

use std::sync::Mutex;
use std::time::Instant;

use chrono::{DateTime, Utc};

pub struct Metrics {
    started: Instant,
    started_at: DateTime<Utc>,
    /// 随机请求解析耗时的指数移动平均 (毫秒)
    latency_ema_ms: Mutex<Option<f64>>,
}

pub struct Snapshot {
    pub started_at: DateTime<Utc>,
    pub uptime_secs: u64,
    pub num_cpu: usize,
    pub active_tasks: usize,
    pub average_latency_ms: f64,
    /// 常驻内存; 只在 Linux 上可读, 其它平台为 `None`
    pub memory_bytes: Option<u64>,
}

impl Metrics {
    pub fn new() -> Self {
        Self {
            started: Instant::now(),
            started_at: Utc::now(),
            latency_ema_ms: Mutex::new(None),
        }
    }

    pub fn observe_latency(&self, ms: f64) {
        if let Ok(mut ema) = self.latency_ema_ms.lock() {
            *ema = Some(match *ema {
                Some(prev) => prev * 0.9 + ms * 0.1,
                None => ms,
            });
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            started_at: self.started_at,
            uptime_secs: self.started.elapsed().as_secs(),
            num_cpu: std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(1),
            active_tasks: tokio::runtime::Handle::try_current()
                .map(|h| h.metrics().num_alive_tasks())
                .unwrap_or(0),
            average_latency_ms: self
                .latency_ema_ms
                .lock()
                .ok()
                .and_then(|g| *g)
                .unwrap_or(0.0),
            memory_bytes: resident_memory(),
        }
    }
}

impl Default for Metrics {
    fn default() -> Self {
        Self::new()
    }
}

/// 读取 /proc/self/statm 第二列 (常驻页数) × 4KB 页大小
fn resident_memory() -> Option<u64> {
    let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
    let pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
    Some(pages * 4096)
}

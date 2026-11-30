//! 端点调用次数统计, 持久化到 `<data_dir>/stats.json` (与 Go 版同一文件、同一格式)。
//!
//! 今日次数按业务时区日期惰性归零: 读写时发现 `last_reset_date` 不是今天即视为 0, 不需要零点定时任务。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::pkg::dbtime;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct EndpointCalls {
    #[serde(default)]
    total_calls: i64,
    #[serde(default)]
    today_calls: i64,
    #[serde(default)]
    last_reset_date: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct FileFormat {
    #[serde(default)]
    stats: HashMap<String, EndpointCalls>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Calls {
    pub today: i64,
    pub total: i64,
}

pub struct CallStats {
    path: PathBuf,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    stats: HashMap<String, EndpointCalls>,
    dirty: bool,
}

impl CallStats {
    /// 读取已有统计文件; 文件不存在视为空, 格式损坏时记日志并从空开始 (旧文件改名保留)
    pub fn load(path: PathBuf) -> Self {
        let stats = match std::fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<FileFormat>(&bytes) {
                Ok(f) => f.stats,
                Err(e) => {
                    let backup = path.with_extension("json.corrupt");
                    tracing::error!(error = %e, backup = %backup.display(), "stats.json is corrupt, starting fresh");
                    let _ = std::fs::rename(&path, &backup);
                    HashMap::new()
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => HashMap::new(),
            Err(e) => {
                tracing::error!(error = %e, "read stats.json failed, starting fresh");
                HashMap::new()
            }
        };
        Self {
            path,
            state: Mutex::new(State {
                stats,
                dirty: false,
            }),
        }
    }

    pub fn increment(&self, endpoint: &str) {
        let today = dbtime::today();
        let Ok(mut st) = self.state.lock() else {
            return;
        };
        let e = st.stats.entry(endpoint.to_owned()).or_default();
        if e.last_reset_date != today {
            e.today_calls = 0;
            e.last_reset_date = today;
        }
        e.total_calls += 1;
        e.today_calls += 1;
        st.dirty = true;
    }

    pub fn get(&self, endpoint: &str) -> Calls {
        let today = dbtime::today();
        let Ok(st) = self.state.lock() else {
            return Calls::default();
        };
        st.stats
            .get(endpoint)
            .map(|e| Calls {
                total: e.total_calls,
                today: if e.last_reset_date == today {
                    e.today_calls
                } else {
                    0
                },
            })
            .unwrap_or_default()
    }

    /// 有变更时写盘 (先写临时文件再改名, 避免写一半断电损坏)
    pub async fn save_if_dirty(&self) {
        let bytes = {
            let Ok(mut st) = self.state.lock() else {
                return;
            };
            if !st.dirty {
                return;
            }
            let file = FileFormat {
                stats: st.stats.clone(),
            };
            match serde_json::to_vec_pretty(&file) {
                Ok(b) => {
                    st.dirty = false;
                    b
                }
                Err(e) => {
                    tracing::error!(error = %e, "encode stats failed");
                    return;
                }
            }
        };
        let tmp = self.path.with_extension("json.tmp");
        let result = async {
            tokio::fs::write(&tmp, &bytes).await?;
            tokio::fs::rename(&tmp, &self.path).await
        }
        .await;
        if let Err(e) = result {
            tracing::error!(error = %e, "write stats.json failed");
            if let Ok(mut st) = self.state.lock() {
                st.dirty = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn persist_and_reload() {
        rust_web_utils::timex::init("Asia/Shanghai").ok();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stats.json");
        std::fs::write(
            &path,
            r#"{"stats":{"pic/all":{"total_calls":5,"today_calls":3,"last_reset_date":"2000-01-01"}}}"#,
        )
        .unwrap();
        let s = CallStats::load(path.clone());
        let c = s.get("pic/all");
        assert_eq!((c.total, c.today), (5, 0));
        s.increment("pic/all");
        s.save_if_dirty().await;
        let s2 = CallStats::load(path);
        let c = s2.get("pic/all");
        assert_eq!((c.total, c.today), (6, 1));
    }
}

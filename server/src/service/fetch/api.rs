//! 通用 API 数据源 (GET / POST): 每次随机请求实时调用一次, 按字段路径从 JSON 中取 URL

use std::time::Duration;

use reqwest::header::{CONTENT_TYPE, HeaderName, HeaderValue};
use serde_json::Value;

use super::FetchResult;
use crate::model::ApiConfig;

/// 单次上游请求超时; 留出余量让同端点的其它数据源在 10 秒总预算内兜底
const TIMEOUT: Duration = Duration::from_secs(4);

pub async fn fetch(http: &reqwest::Client, raw_config: &str) -> FetchResult<Vec<String>> {
    let cfg: ApiConfig =
        serde_json::from_str(raw_config).map_err(|e| format!("invalid api config: {e}"))?;
    if cfg.url.is_empty() {
        return Err("api config missing url".into());
    }

    let mut req = if cfg.method.eq_ignore_ascii_case("POST") {
        let mut r = http.post(&cfg.url);
        if !cfg.body.is_empty() {
            r = r
                .header(CONTENT_TYPE, "application/json")
                .body(cfg.body.clone());
        }
        r
    } else {
        http.get(&cfg.url)
    };
    for (k, v) in &cfg.headers {
        match (
            HeaderName::try_from(k.as_str()),
            HeaderValue::try_from(v.as_str()),
        ) {
            (Ok(name), Ok(value)) => req = req.header(name, value),
            _ => tracing::warn!(header = %k, "skip invalid api header"),
        }
    }

    let resp = req
        .timeout(TIMEOUT)
        .send()
        .await
        .map_err(|e| format!("request: {e}"))?;
    let status = resp.status();
    if status != reqwest::StatusCode::OK {
        return Err(format!("status {status}"));
    }
    let body: Value = resp.json().await.map_err(|e| format!("decode json: {e}"))?;
    Ok(extract(&body, &cfg.url_field))
}

/// 按 `a.b.c` 路径取字符串; 路径上遇到数组时展开每个元素 (与 Go 版一致)
pub fn extract(data: &Value, field_path: &str) -> Vec<String> {
    let fields: Vec<&str> = if field_path.is_empty() {
        Vec::new()
    } else {
        field_path.split('.').collect()
    };
    let mut out = Vec::new();
    walk(data, &fields, &mut out);
    out
}

fn walk(data: &Value, fields: &[&str], out: &mut Vec<String>) {
    match (fields.split_first(), data) {
        (None, Value::String(s)) if !s.is_empty() => out.push(s.clone()),
        // 路径末端是字符串数组时同样展开 (如 `{"urls": ["a", "b"]}` 配 `urls`)
        (_, Value::Array(items)) => items.iter().for_each(|item| walk(item, fields, out)),
        (None, _) => {}
        (Some((head, rest)), Value::Object(map)) => {
            if let Some(v) = map.get(*head) {
                walk(v, rest, out);
            }
        }
        (Some(_), _) => {}
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn extract_paths() {
        let v = json!({"data": {"url": "x"}});
        assert_eq!(extract(&v, "data.url"), vec!["x"]);
        let v = json!({"data": [{"url": "a"}, {"url": "b"}, {"url": ""}]});
        assert_eq!(extract(&v, "data.url"), vec!["a", "b"]);
        let v = json!(["a", "b"]);
        assert_eq!(extract(&v, ""), vec!["a", "b"]);
        assert!(extract(&json!({"a": 1}), "a").is_empty());
    }
}

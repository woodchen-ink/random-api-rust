//! 启动必需的环境变量配置; 变量名与 Go 版一致, 部署时直接沿用原有环境。

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::OnceLock;

use anyhow::{Context, bail};

/// 启动配置, 进程生命周期内只读
#[derive(Debug, Clone)]
pub struct Config {
    pub listen: SocketAddr,
    pub data_dir: PathBuf,
    pub web_dir: PathBuf,
    pub base_url: String,
    pub oauth_client_id: String,
    pub oauth_client_secret: String,
    pub timezone: String,
    /// 原样透传给首页的服务起始时间 (ISO 8601), 未配置时首页不显示总服务时长
    pub service_start_time: Option<String>,
    /// 限流取客户端 IP 用的可信代理; 未配置时与 Go 版一致按常见转发头取 IP
    pub trusted_proxy: Option<TrustedProxyConfig>,
}

#[derive(Debug, Clone)]
pub struct TrustedProxyConfig {
    pub header: String,
    pub cidrs: Vec<String>,
}

impl Config {
    /// 读取 `.env` (可选) 与环境变量, 校验失败直接返回错误让进程退出
    pub fn from_env() -> anyhow::Result<Self> {
        load_dotenv();

        let listen = parse_listen(&env_or("PORT", ":5003"))?;
        let base_url = env_or("BASE_URL", "http://localhost:5003")
            .trim_end_matches('/')
            .to_owned();
        if !base_url.starts_with("http://") && !base_url.starts_with("https://") {
            bail!("BASE_URL must start with http:// or https://");
        }
        // BASE_URL 会原样注入 HTML 属性与 JSON-LD, 不允许出现需要转义的字符
        if base_url.contains(['"', '\'', '<', '>', '&', ' ']) {
            bail!("BASE_URL contains invalid characters");
        }

        let trusted_proxy = match env_opt("TRUSTED_PROXY_HEADER") {
            None => None,
            Some(header) => {
                let cidrs: Vec<String> = env_opt("TRUSTED_PROXY_CIDRS")
                    .unwrap_or_else(|| {
                        "10.0.0.0/8,172.16.0.0/12,192.168.0.0/16,127.0.0.1/32".into()
                    })
                    .split(',')
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty())
                    .collect();
                Some(TrustedProxyConfig { header, cidrs })
            }
        };

        Ok(Self {
            listen,
            data_dir: PathBuf::from(env_or("DATA_DIR", "./data")),
            web_dir: PathBuf::from(env_or("WEB_DIR", "./web/build/client")),
            base_url,
            oauth_client_id: env_or("OAUTH_CLIENT_ID", ""),
            oauth_client_secret: env_or("OAUTH_CLIENT_SECRET", ""),
            timezone: env_or("TZ", "Asia/Shanghai"),
            service_start_time: env_opt("SERVICE_START_TIME"),
            trusted_proxy,
        })
    }

    pub fn secure_cookie(&self) -> bool {
        self.base_url.starts_with("https://")
    }

    pub fn oauth_configured(&self) -> bool {
        !self.oauth_client_id.is_empty() && !self.oauth_client_secret.is_empty()
    }
}

/// `.env` 中的键值, 只在真实环境变量缺失时生效 (与 Go 版行为一致); 不写回进程环境
static DOTENV: OnceLock<HashMap<String, String>> = OnceLock::new();

fn env_opt(key: &str) -> Option<String> {
    let clean = |v: String| Some(v.trim().to_owned()).filter(|v| !v.is_empty());
    if let Some(v) = std::env::var(key).ok().and_then(clean) {
        return Some(v);
    }
    DOTENV
        .get()
        .and_then(|m| m.get(key).cloned())
        .and_then(clean)
}

fn env_or(key: &str, default: &str) -> String {
    env_opt(key).unwrap_or_else(|| default.to_owned())
}

/// 兼容 Go 版 `PORT=:5003` 写法, 也接受 `5003` 与 `0.0.0.0:5003`
fn parse_listen(raw: &str) -> anyhow::Result<SocketAddr> {
    let addr = if let Some(port) = raw.strip_prefix(':') {
        format!("0.0.0.0:{port}")
    } else if raw.chars().all(|c| c.is_ascii_digit()) {
        format!("0.0.0.0:{raw}")
    } else {
        raw.to_owned()
    };
    addr.parse()
        .with_context(|| format!("invalid PORT {raw:?}"))
}

/// 读取工作目录下的 `.env` 到内存
fn load_dotenv() {
    let text = std::fs::read_to_string(".env").unwrap_or_default();
    let _ = DOTENV.set(parse_dotenv(&text));
}

fn parse_dotenv(text: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let mut value = value.trim();
        if value.len() >= 2
            && ((value.starts_with('"') && value.ends_with('"'))
                || (value.starts_with('\'') && value.ends_with('\'')))
        {
            value = &value[1..value.len() - 1];
        }
        out.insert(key.trim().to_owned(), value.to_owned());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listen_formats() {
        assert_eq!(parse_listen(":5003").unwrap().port(), 5003);
        assert_eq!(parse_listen("8080").unwrap().port(), 8080);
        assert_eq!(
            parse_listen("127.0.0.1:9000").unwrap().to_string(),
            "127.0.0.1:9000"
        );
        assert!(parse_listen("abc").is_err());
    }

    #[test]
    fn dotenv_parsing() {
        let m = parse_dotenv(
            "# c
A=1
B = \"x y\"
bad
C='z'
",
        );
        assert_eq!(m["A"], "1");
        assert_eq!(m["B"], "x y");
        assert_eq!(m["C"], "z");
        assert_eq!(m.len(), 3);
    }
}

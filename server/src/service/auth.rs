//! CZL Connect OAuth2 登录与会话。
//!
//! 会话是服务端签名的无状态令牌 (HMAC-SHA256), 放在 HttpOnly Cookie 里; 签名密钥由 OAuth client secret 派生,
//! 不需要额外的环境变量, 重启后会话仍然有效。更换 client secret 即让所有会话失效。

use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::Utc;
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::config::Config;

pub const AUTHORIZE_URL: &str = "https://connect.czl.net/oauth2/authorize";
const TOKEN_URL: &str = "https://connect.czl.net/api/oauth2/token";
const USERINFO_URL: &str = "https://connect.czl.net/api/oauth2/userinfo";
const HTTP_TIMEOUT: Duration = Duration::from_secs(10);
pub const SESSION_TTL: Duration = Duration::from_secs(7 * 24 * 3600);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionUser {
    pub id: i64,
    pub username: String,
    #[serde(default)]
    pub nickname: String,
    #[serde(default)]
    pub avatar: String,
}

#[derive(Serialize, Deserialize)]
struct Claims {
    #[serde(flatten)]
    user: SessionUser,
    exp: i64,
}

#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error("oauth not configured")]
    NotConfigured,
    #[error("token exchange failed: {0}")]
    Exchange(String),
    #[error("userinfo failed: {0}")]
    UserInfo(String),
}

#[derive(Deserialize)]
struct TokenResp {
    access_token: String,
}

#[derive(Deserialize)]
struct UserInfoResp {
    id: i64,
    #[serde(default)]
    username: String,
    #[serde(default)]
    nickname: String,
    #[serde(default)]
    avatar: String,
}

pub struct Auth {
    cfg: Arc<Config>,
    http: reqwest::Client,
    key: [u8; 32],
}

impl Auth {
    pub fn new(cfg: Arc<Config>, http: reqwest::Client) -> Self {
        let key: [u8; 32] = Sha256::new()
            .chain_update(b"random-api-session-v1:")
            .chain_update(cfg.oauth_client_secret.as_bytes())
            .finalize()
            .into();
        Self { cfg, http, key }
    }

    pub fn redirect_uri(&self) -> String {
        // 与 Go 版一致, CZL Connect 上登记的回调地址无需修改
        format!("{}/api/admin/oauth/callback", self.cfg.base_url)
    }

    pub fn authorize_url(&self, state: &str) -> Result<String, AuthError> {
        if !self.cfg.oauth_configured() {
            return Err(AuthError::NotConfigured);
        }
        let mut url =
            url::Url::parse(AUTHORIZE_URL).map_err(|e| AuthError::Exchange(e.to_string()))?;
        url.query_pairs_mut()
            .append_pair("client_id", &self.cfg.oauth_client_id)
            .append_pair("redirect_uri", &self.redirect_uri())
            .append_pair("response_type", "code")
            .append_pair("scope", "read write")
            .append_pair("state", state);
        Ok(url.into())
    }

    /// 授权码换取用户信息
    pub async fn login(&self, code: &str) -> Result<SessionUser, AuthError> {
        if !self.cfg.oauth_configured() {
            return Err(AuthError::NotConfigured);
        }
        let token = self.exchange(code).await?;
        let resp = self
            .http
            .get(USERINFO_URL)
            .bearer_auth(&token)
            .timeout(HTTP_TIMEOUT)
            .send()
            .await
            .map_err(|e| AuthError::UserInfo(e.to_string()))?;
        if !resp.status().is_success() {
            return Err(AuthError::UserInfo(format!("status {}", resp.status())));
        }
        let info: UserInfoResp = resp
            .json()
            .await
            .map_err(|e| AuthError::UserInfo(e.to_string()))?;
        Ok(SessionUser {
            id: info.id,
            username: info.username,
            nickname: info.nickname,
            avatar: info.avatar,
        })
    }

    /// 先用 Basic Auth 认证客户端, 失败再把凭据放进表单 (与 Go 版相同的兼容顺序)
    async fn exchange(&self, code: &str) -> Result<String, AuthError> {
        let redirect = self.redirect_uri();
        let base = [
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect.as_str()),
        ];
        let basic = self
            .http
            .post(TOKEN_URL)
            .basic_auth(
                &self.cfg.oauth_client_id,
                Some(&self.cfg.oauth_client_secret),
            )
            .form(&base);
        let first = parse_token(basic.timeout(HTTP_TIMEOUT).send().await).await;
        let Err(first_err) = first else { return first };
        tracing::warn!(error = %first_err, "oauth basic auth exchange failed, retrying with body credentials");

        let mut with_body = base.to_vec();
        with_body.push(("client_id", &self.cfg.oauth_client_id));
        with_body.push(("client_secret", &self.cfg.oauth_client_secret));
        parse_token(
            self.http
                .post(TOKEN_URL)
                .form(&with_body)
                .timeout(HTTP_TIMEOUT)
                .send()
                .await,
        )
        .await
    }

    pub fn issue(&self, user: &SessionUser) -> String {
        let claims = Claims {
            user: user.clone(),
            exp: Utc::now().timestamp() + SESSION_TTL.as_secs() as i64,
        };
        // Claims 只含基本类型, 序列化不会失败
        let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims).unwrap_or_default());
        let sig = URL_SAFE_NO_PAD.encode(self.sign(payload.as_bytes()));
        format!("{payload}.{sig}")
    }

    pub fn verify(&self, token: &str) -> Option<SessionUser> {
        let (payload, sig) = token.split_once('.')?;
        let sig = URL_SAFE_NO_PAD.decode(sig).ok()?;
        let mut mac = self.mac();
        mac.update(payload.as_bytes());
        mac.verify_slice(&sig).ok()?;
        let claims: Claims = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).ok()?).ok()?;
        (claims.exp > Utc::now().timestamp()).then_some(claims.user)
    }

    fn mac(&self) -> Hmac<Sha256> {
        // 32 字节密钥对 HMAC-SHA256 恒合法
        <Hmac<Sha256> as KeyInit>::new_from_slice(&self.key)
            .unwrap_or_else(|_| unreachable!("hmac accepts any key length"))
    }

    fn sign(&self, data: &[u8]) -> Vec<u8> {
        let mut mac = self.mac();
        mac.update(data);
        mac.finalize().into_bytes().to_vec()
    }
}

async fn parse_token(resp: Result<reqwest::Response, reqwest::Error>) -> Result<String, AuthError> {
    let resp = resp.map_err(|e| AuthError::Exchange(e.to_string()))?;
    let status = resp.status();
    if !status.is_success() {
        let body: String = resp
            .text()
            .await
            .unwrap_or_default()
            .chars()
            .take(200)
            .collect();
        return Err(AuthError::Exchange(format!("status {status}: {body}")));
    }
    let t: TokenResp = resp
        .json()
        .await
        .map_err(|e| AuthError::Exchange(e.to_string()))?;
    if t.access_token.is_empty() {
        return Err(AuthError::Exchange("empty access_token".into()));
    }
    Ok(t.access_token)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn auth() -> Auth {
        let cfg = Config {
            listen: "0.0.0.0:1".parse().unwrap(),
            data_dir: ".".into(),
            web_dir: ".".into(),
            base_url: "https://x.test".into(),
            oauth_client_id: "id".into(),
            oauth_client_secret: "secret".into(),
            timezone: "Asia/Shanghai".into(),
            service_start_time: None,
            trusted_proxy: None,
        };
        Auth::new(Arc::new(cfg), reqwest::Client::new())
    }

    #[test]
    fn session_round_trip() {
        let a = auth();
        let user = SessionUser {
            id: 7,
            username: "wood".into(),
            nickname: String::new(),
            avatar: String::new(),
        };
        let tok = a.issue(&user);
        assert_eq!(a.verify(&tok).unwrap().id, 7);
        let mut tampered = tok.clone();
        tampered.insert(3, 'x');
        assert!(a.verify(&tampered).is_none());
        assert!(a.verify("garbage").is_none());
    }

    #[test]
    fn authorize_url_has_redirect() {
        let u = auth().authorize_url("st").unwrap();
        assert!(u.contains("redirect_uri=https%3A%2F%2Fx.test%2Fapi%2Fadmin%2Foauth%2Fcallback"));
        assert!(u.contains("state=st"));
    }
}

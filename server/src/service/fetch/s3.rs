//! S3 兼容存储: SigV4 签名 ListObjects (v1 / v2) 列出对象, 再拼成公开访问地址。
//!
//! 只需要列对象这一个只读调用, 手写签名比引入完整 AWS SDK 轻得多。

use std::time::Duration;

use chrono::Utc;
use hmac::{Hmac, Mac};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use url::Url;

use super::FetchResult;
use crate::model::S3Config;

const TIMEOUT: Duration = Duration::from_secs(30);
const MAX_PAGES: usize = 1000;
const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

/// SigV4 规范编码: 只保留 unreserved 字符
const AWS_ENCODE: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');
/// 与 Go `url.PathEscape` 一致的路径段编码, 用于生成对外访问地址
const PATH_SEGMENT: &AsciiSet = &AWS_ENCODE
    .remove(b'$')
    .remove(b'&')
    .remove(b'+')
    .remove(b'=')
    .remove(b':')
    .remove(b'@');

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct ListResult {
    is_truncated: bool,
    contents: Vec<Object>,
    next_continuation_token: Option<String>,
    next_marker: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Object {
    key: String,
}

pub async fn fetch(http: &reqwest::Client, raw_config: &str) -> FetchResult<Vec<String>> {
    let cfg: S3Config =
        serde_json::from_str(raw_config).map_err(|e| format!("invalid s3 config: {e}"))?;
    for (v, name) in [
        (&cfg.endpoint, "endpoint"),
        (&cfg.bucket_name, "bucket_name"),
        (&cfg.access_key_id, "access_key_id"),
        (&cfg.secret_access_key, "secret_access_key"),
    ] {
        if v.trim().is_empty() {
            return Err(format!("s3 config missing {name}"));
        }
    }
    let keys = list_keys(http, &cfg).await?;
    let exts = normalized_extensions(&cfg.file_extensions);
    Ok(keys
        .into_iter()
        .filter(|k| !k.ends_with('/'))
        .filter(|k| {
            exts.is_empty()
                || exts
                    .iter()
                    .any(|e| k.to_ascii_lowercase().ends_with(e.as_str()))
        })
        .map(|k| public_url(&k, &cfg))
        .collect())
}

fn normalized_extensions(raw: &[String]) -> Vec<String> {
    raw.iter()
        .map(|e| e.trim().to_ascii_lowercase())
        .filter(|e| !e.is_empty())
        .map(|e| {
            if e.starts_with('.') {
                e
            } else {
                format!(".{e}")
            }
        })
        .collect()
}

fn endpoint_url(raw: &str) -> FetchResult<Url> {
    let raw = raw.trim().trim_end_matches('/');
    let with_scheme = if raw.contains("://") {
        raw.to_owned()
    } else {
        format!("https://{raw}")
    };
    Url::parse(&with_scheme).map_err(|e| format!("invalid s3 endpoint: {e}"))
}

async fn list_keys(http: &reqwest::Client, cfg: &S3Config) -> FetchResult<Vec<String>> {
    let endpoint = endpoint_url(&cfg.endpoint)?;
    let host = endpoint.host_str().ok_or("s3 endpoint has no host")?;
    let host = match endpoint.port() {
        Some(p) => format!("{host}:{p}"),
        None => host.to_owned(),
    };
    let (host, canonical_uri) = if cfg.use_path_style {
        (
            host,
            format!("/{}/", utf8_percent_encode(&cfg.bucket_name, AWS_ENCODE)),
        )
    } else {
        (format!("{}.{host}", cfg.bucket_name), "/".to_owned())
    };
    let region = if cfg.region.trim().is_empty() {
        "us-east-1"
    } else {
        cfg.region.trim()
    };

    let mut prefix = cfg.folder_path.trim().trim_start_matches('/').to_owned();
    if !prefix.is_empty() && !prefix.ends_with('/') {
        prefix.push('/');
    }
    let v1 = cfg.list_objects_version.eq_ignore_ascii_case("v1");

    let mut keys = Vec::new();
    let mut token: Option<String> = None;
    for _ in 0..MAX_PAGES {
        let mut query: Vec<(&str, String)> =
            vec![("max-keys", "1000".into()), ("prefix", prefix.clone())];
        if !cfg.include_subfolders {
            query.push(("delimiter", "/".into()));
        }
        if v1 {
            if let Some(t) = &token {
                query.push(("marker", t.clone()));
            }
        } else {
            query.push(("list-type", "2".into()));
            if let Some(t) = &token {
                query.push(("continuation-token", t.clone()));
            }
        }

        let page = list_page(http, &endpoint, &host, &canonical_uri, region, &query, cfg).await?;
        let last_key = page.contents.last().map(|o| o.key.clone());
        keys.extend(page.contents.into_iter().map(|o| o.key));
        if !page.is_truncated {
            return Ok(keys);
        }
        token = if v1 {
            page.next_marker.or(last_key)
        } else {
            page.next_continuation_token
        };
        if token.is_none() {
            return Ok(keys);
        }
    }
    Err(format!("s3 listing exceeded {MAX_PAGES} pages"))
}

async fn list_page(
    http: &reqwest::Client,
    endpoint: &Url,
    host: &str,
    canonical_uri: &str,
    region: &str,
    query: &[(&str, String)],
    cfg: &S3Config,
) -> FetchResult<ListResult> {
    let now = Utc::now();
    let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
    let date_stamp = now.format("%Y%m%d").to_string();

    let mut pairs: Vec<(String, String)> = query.iter().map(|(k, v)| (enc(k), enc(v))).collect();
    pairs.sort();
    let canonical_query = pairs
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&");

    let signed_headers = "host;x-amz-content-sha256;x-amz-date";
    let canonical_request = format!(
        "GET\n{canonical_uri}\n{canonical_query}\nhost:{host}\nx-amz-content-sha256:{EMPTY_SHA256}\nx-amz-date:{amz_date}\n\n{signed_headers}\n{EMPTY_SHA256}"
    );
    let scope = format!("{date_stamp}/{region}/s3/aws4_request");
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
        hex::encode(Sha256::digest(canonical_request.as_bytes()))
    );
    let k_date = hmac(
        format!("AWS4{}", cfg.secret_access_key).as_bytes(),
        date_stamp.as_bytes(),
    );
    let k_region = hmac(&k_date, region.as_bytes());
    let k_service = hmac(&k_region, b"s3");
    let k_signing = hmac(&k_service, b"aws4_request");
    let signature = hex::encode(hmac(&k_signing, string_to_sign.as_bytes()));
    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed_headers}, Signature={signature}",
        cfg.access_key_id
    );

    let url = format!(
        "{}://{host}{canonical_uri}?{canonical_query}",
        endpoint.scheme()
    );
    let resp = http
        .get(&url)
        .header("x-amz-date", &amz_date)
        .header("x-amz-content-sha256", EMPTY_SHA256)
        .header(reqwest::header::AUTHORIZATION, authorization)
        .timeout(TIMEOUT)
        .send()
        .await
        .map_err(|e| format!("s3 request: {e}"))?;
    let status = resp.status();
    let body = resp
        .text()
        .await
        .map_err(|e| format!("s3 read body: {e}"))?;
    if !status.is_success() {
        let snippet: String = body.chars().take(300).collect();
        return Err(format!("s3 status {status}: {snippet}"));
    }
    quick_xml::de::from_str(&body).map_err(|e| format!("s3 decode xml: {e}"))
}

fn enc(s: &str) -> String {
    utf8_percent_encode(s, AWS_ENCODE).to_string()
}

fn hmac(key: &[u8], data: &[u8]) -> Vec<u8> {
    // HMAC-SHA256 接受任意长度密钥, new_from_slice 不会失败
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(key)
        .unwrap_or_else(|_| unreachable!("hmac accepts any key length"));
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

fn encode_path(path: &str) -> String {
    path.split('/')
        .map(|seg| utf8_percent_encode(seg, PATH_SEGMENT).to_string())
        .collect::<Vec<_>>()
        .join("/")
}

/// 生成对外访问地址, 规则同 Go 版: 优先自定义域名, 否则按 path-style / virtual-hosted 拼接
fn public_url(key: &str, cfg: &S3Config) -> String {
    if !cfg.custom_domain.trim().is_empty() {
        let base = cfg.custom_domain.trim().trim_end_matches('/');
        let mut path = key;
        if cfg.remove_bucket {
            let prefix = format!("{}/", cfg.bucket_name);
            path = path.strip_prefix(prefix.as_str()).unwrap_or(path);
        }
        let encoded = encode_path(path);
        return if encoded.starts_with('/') {
            format!("{base}{encoded}")
        } else {
            format!("{base}/{encoded}")
        };
    }

    let endpoint = cfg.endpoint.trim().trim_end_matches('/');
    let encoded = encode_path(key);
    if cfg.use_path_style {
        return format!("{endpoint}/{}/{encoded}", cfg.bucket_name);
    }
    match endpoint_url(endpoint) {
        Ok(u) => {
            let host = match (u.host_str(), u.port()) {
                (Some(h), Some(p)) => format!("{h}:{p}"),
                (Some(h), None) => h.to_owned(),
                (None, _) => return format!("{endpoint}/{}/{encoded}", cfg.bucket_name),
            };
            format!("{}://{}.{host}/{encoded}", u.scheme(), cfg.bucket_name)
        }
        Err(_) => format!("{endpoint}/{}/{encoded}", cfg.bucket_name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> S3Config {
        S3Config {
            endpoint: "https://s3.example.com".into(),
            bucket_name: "pics".into(),
            ..S3Config::default()
        }
    }

    #[test]
    fn urls() {
        let mut c = cfg();
        assert_eq!(
            public_url("a b/c.jpg", &c),
            "https://pics.s3.example.com/a%20b/c.jpg"
        );
        c.use_path_style = true;
        assert_eq!(public_url("x.png", &c), "https://s3.example.com/pics/x.png");
        c.custom_domain = "https://cdn.example.com/img/".into();
        c.remove_bucket = true;
        assert_eq!(
            public_url("pics/x.png", &c),
            "https://cdn.example.com/img/x.png"
        );
    }

    #[test]
    fn extensions() {
        assert_eq!(
            normalized_extensions(&["JPG".into(), ".png".into(), " ".into()]),
            vec![".jpg", ".png"]
        );
    }

    #[test]
    fn parse_list_xml() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/"><Name>b</Name><IsTruncated>true</IsTruncated>
<Contents><Key>a.jpg</Key><Size>1</Size></Contents><Contents><Key>b.jpg</Key></Contents>
<NextContinuationToken>tok</NextContinuationToken></ListBucketResult>"#;
        let r: ListResult = quick_xml::de::from_str(xml).unwrap();
        assert!(r.is_truncated);
        assert_eq!(r.contents.len(), 2);
        assert_eq!(r.next_continuation_token.as_deref(), Some("tok"));
    }

    #[test]
    fn sigv4_reference_signing_key() {
        // AWS 文档示例: 签名密钥派生链
        let k_date = hmac(b"AWS4wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY", b"20120215");
        let k_region = hmac(&k_date, b"us-east-1");
        let k_service = hmac(&k_region, b"iam");
        let k_signing = hmac(&k_service, b"aws4_request");
        assert_eq!(
            hex::encode(k_signing),
            "f4780e2d9f65fa895f9c67b32ce1baf0b0d8a43505a000a1a9e090d414db404d"
        );
    }
}

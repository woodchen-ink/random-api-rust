//! S3 兼容存储: SigV4 签名 ListObjects (v1 / v2) 列出对象, 再拼成公开访问地址。
//!
//! 只需要列对象这一个只读调用, 手写签名比引入完整 AWS SDK 轻得多。

use std::collections::HashSet;
use std::time::Duration;

use chrono::Utc;
use hmac::{Hmac, KeyInit, Mac};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use url::Url;

use super::FetchResult;
use crate::model::S3Config;
use crate::service::sync_progress::Reporter;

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
    common_prefixes: Vec<CommonPrefix>,
    next_continuation_token: Option<String>,
    next_marker: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Object {
    key: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct CommonPrefix {
    prefix: String,
}

/// 一次列举的结果: 对象 key 与 (带分隔符时的) 下一级目录前缀
#[derive(Default)]
struct Listing {
    keys: Vec<String>,
    prefixes: Vec<String>,
}

pub async fn fetch(
    http: &reqwest::Client,
    raw_config: &str,
    rep: &Reporter,
) -> FetchResult<Vec<String>> {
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
    let exts = normalized_extensions(&cfg.file_extensions);
    // 逐个目录列举; 选了多个目录时按目录上报进度, 目录有重叠时去重
    let folders = cfg.folders();
    let mut seen = HashSet::new();
    let mut urls = Vec::new();
    for (i, folder) in folders.iter().enumerate() {
        if folders.len() > 1 {
            rep.group(folder, i + 1, folders.len());
        }
        let listing = list(
            http,
            &cfg,
            &folder_prefix(folder),
            !cfg.include_subfolders,
            MAX_PAGES,
            rep,
        )
        .await
        .map_err(|e| format!("list {folder:?}: {e}"))?;
        for key in listing.keys {
            if key.ends_with('/') {
                continue;
            }
            let lower = key.to_ascii_lowercase();
            if !exts.is_empty() && !exts.iter().any(|e| lower.ends_with(e.as_str())) {
                continue;
            }
            let url = public_url(&key, &cfg);
            if seen.insert(url.clone()) {
                urls.push(url);
            }
        }
    }
    Ok(urls)
}

/// 列出 `prefix` 下一级目录 (完整路径, 不带首尾斜杠), 供后台勾选
pub async fn list_folders(
    http: &reqwest::Client,
    cfg: &S3Config,
    prefix: &str,
    max_pages: usize,
) -> FetchResult<Vec<String>> {
    let listing = list(
        http,
        cfg,
        &folder_prefix(prefix),
        true,
        max_pages,
        &Reporter::none(),
    )
    .await?;
    Ok(listing
        .prefixes
        .iter()
        .map(|p| p.trim_matches('/').to_owned())
        .filter(|p| !p.is_empty())
        .collect())
}

/// 目录路径转为列举前缀: 去掉首尾斜杠, 非空时以 `/` 结尾
pub fn folder_prefix(folder: &str) -> String {
    let p = folder.trim().trim_matches('/');
    if p.is_empty() {
        String::new()
    } else {
        format!("{p}/")
    }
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

/// 按前缀分页列举; 每列完一页上报一次进度 (S3 不给总页数, 只报已列页数与对象数)
async fn list(
    http: &reqwest::Client,
    cfg: &S3Config,
    prefix: &str,
    delimited: bool,
    max_pages: usize,
    rep: &Reporter,
) -> FetchResult<Listing> {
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
    let v1 = cfg.list_objects_version.eq_ignore_ascii_case("v1");

    let mut out = Listing::default();
    let mut token: Option<String> = None;
    for page_no in 1..=max_pages {
        let mut query: Vec<(&str, String)> =
            vec![("max-keys", "1000".into()), ("prefix", prefix.to_owned())];
        if delimited {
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
        let last_key = page
            .contents
            .last()
            .map(|o| o.key.clone())
            .or_else(|| page.common_prefixes.last().map(|p| p.prefix.clone()));
        rep.page(page_no as u32, 0, page.contents.len());
        out.keys.extend(page.contents.into_iter().map(|o| o.key));
        out.prefixes
            .extend(page.common_prefixes.into_iter().map(|p| p.prefix));
        if !page.is_truncated {
            return Ok(out);
        }
        token = if v1 {
            page.next_marker.or(last_key)
        } else {
            page.next_continuation_token
        };
        if token.is_none() {
            return Ok(out);
        }
    }
    Err(format!("s3 listing exceeded {max_pages} pages"))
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
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(key)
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
    fn folders_and_prefix() {
        let mut c = cfg();
        assert_eq!(c.folders(), vec![""]);
        c.folder_path = "/img/".into();
        assert_eq!(c.folders(), vec!["img"]);
        c.folder_paths = vec!["a/".into(), " /b/c ".into(), "/".into()];
        assert_eq!(c.folders(), vec!["a", "b/c"]);
        assert_eq!(folder_prefix(""), "");
        assert_eq!(folder_prefix("/img/"), "img/");
    }

    #[test]
    fn parse_common_prefixes() {
        let xml = r#"<ListBucketResult><IsTruncated>false</IsTruncated>
<CommonPrefixes><Prefix>img/cat/</Prefix></CommonPrefixes><CommonPrefixes><Prefix>img/dog/</Prefix></CommonPrefixes></ListBucketResult>"#;
        let r: ListResult = quick_xml::de::from_str(xml).unwrap();
        assert_eq!(r.common_prefixes.len(), 2);
        assert_eq!(r.common_prefixes[1].prefix, "img/dog/");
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

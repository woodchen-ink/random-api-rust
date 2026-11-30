//! SEO: HTML 占位符注入、robots.txt 与 sitemap.xml

use std::sync::Arc;

use axum::extract::State;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use rust_web_utils::rrstatic::SeoInject;

use super::AppState;

/// 前端构建期写入的站点地址占位符
const ORIGIN_PLACEHOLDER: &[u8] = b"__SEO_ORIGIN__";

/// 把 HTML 里的站点地址占位符替换为 BASE_URL; BASE_URL 在启动时已校验不含需要转义的字符
pub fn inject(base_url: &str) -> SeoInject {
    let origin = Bytes::copy_from_slice(base_url.as_bytes());
    Arc::new(move |_parts, html: Bytes| {
        if !contains(&html, ORIGIN_PLACEHOLDER) {
            return html;
        }
        Bytes::from(replace_all(&html, ORIGIN_PLACEHOLDER, &origin))
    })
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

fn replace_all(hay: &[u8], needle: &[u8], with: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(hay.len());
    let mut i = 0;
    while i < hay.len() {
        if hay[i..].starts_with(needle) {
            out.extend_from_slice(with);
            i += needle.len();
        } else {
            out.push(hay[i]);
            i += 1;
        }
    }
    out
}

fn text(content_type: &'static str, body: String) -> Response {
    (
        [
            (CONTENT_TYPE, content_type),
            (CACHE_CONTROL, "public, max-age=3600"),
        ],
        body,
    )
        .into_response()
}

/// GET /robots.txt
pub async fn robots(State(app): State<AppState>) -> Response {
    let base = &app.services.cfg.base_url;
    text(
        "text/plain; charset=utf-8",
        format!(
            "User-agent: *\nAllow: /\nDisallow: /admin\nDisallow: /api/\n\nSitemap: {base}/sitemap.xml\n"
        ),
    )
}

/// GET /sitemap.xml — 只有首页是可收录的公开页面
pub async fn sitemap(State(app): State<AppState>) -> Response {
    let base = &app.services.cfg.base_url;
    text(
        "application/xml; charset=utf-8",
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n  <url><loc>{base}/</loc><changefreq>daily</changefreq><priority>1.0</priority></url>\n</urlset>\n"
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_placeholder() {
        let out = replace_all(
            b"a __SEO_ORIGIN__/ b __SEO_ORIGIN__",
            ORIGIN_PLACEHOLDER,
            b"https://x.test",
        );
        assert_eq!(out, b"a https://x.test/ b https://x.test");
        assert!(!contains(b"plain", ORIGIN_PLACEHOLDER));
    }
}

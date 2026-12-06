# CLAUDE.md

Random API 的 Rust 重写版: 多数据源随机地址服务 (随机图片 / 视频), 带管理后台。用来原地替换 `random-api-go`, **直接复用其 `data/` 目录** (`data.db` + `stats.json`)。

## 结构

- `server/` — Rust 后端 (Axum + sqlx/SQLite + Tokio), 同时托管前端产物与 `/api`
- `web/` — React Router 8 框架模式 (`ssr: false` + `prerender`) + Tailwind + shadcn, 产物 `web/build/client`
- 根目录 `Dockerfile` / `docker-compose.yml`; 镜像 `ghcr.io/woodchen-ink/random-api-rust:latest`

## 命令

```bash
# 后端 (在 server/)
cargo run                      # 默认 :5003, 读 ./data 与 ./web/build/client (可用 DATA_DIR / WEB_DIR 覆盖)
cargo test
cargo fmt --check && cargo clippy --all-targets --all-features -- -D warnings

# 前端 (在 web/)
npm run dev                    # Vite 开发服务器, /api 代理到 BACKEND_URL (默认 http://localhost:5003)
npm run lint                   # typegen + tsc
npm run build                  # 输出 build/client

# 部署
docker compose up -d
```

## 环境变量 (与 Go 版同名)

`PORT` (`:5003`) · `DATA_DIR` (`./data`) · `WEB_DIR` (`./web/build/client`) · `BASE_URL` · `OAUTH_CLIENT_ID` / `OAUTH_CLIENT_SECRET` · `TZ` (业务时区, 默认 `Asia/Shanghai`) · `SERVICE_START_TIME` (首页"已稳定运行"起点) · 可选 `TRUSTED_PROXY_HEADER` + `TRUSTED_PROXY_CIDRS` (限流按可信代理取 IP; 未设时按常见转发头取, 与 Go 版一致)。其余配置在 `configs` 表 (如 `homepage_content`, `lankong_max_retries`)。

## 与 Go 版的数据兼容 (硬约束)

- `server/migrations/0001_init.sql` 的表结构与 GORM 生成的完全一致, 全部 `IF NOT EXISTS`; **不得改已有列的类型或语义**, 新增需求只加表或加可空列, 保证可随时回滚到 Go 版
- 时间列写 Go 同款格式 `YYYY-MM-DD HH:MM:SS.fff+08:00` (`pkg::dbtime`), 读取兼容 RFC3339 / 无时区格式
- `daily_domain_stats.date` 统一为业务时区 `YYYY-MM-DD`; 启动时 `database::normalize_daily_dates` 把 Go 写的旧格式合并转换 (幂等)
- 启动时物理清除 GORM 软删除行 (`deleted_at IS NOT NULL`), 读取一律带 `deleted_at IS NULL`, 新删除直接物理删除
- 数据源 `config` 列是 Go 版的 JSON (snake_case 键: `api_token` / `album_ids` / `url_field` / `endpoint_ids` / S3 各字段), 前端按同一格式读写
- `stats.json` 格式 `{"stats": {"<端点路径>": {total_calls, today_calls, last_reset_date}}}`, 今日次数按日期惰性归零
- S3 数据源目录用 `folder_paths` (数组, 可多选), 旧 `folder_path` 仍兼容读取 (与 Go 版一致)
- 新增表 `connections` (对接配置, Go 版忽略); 引用它的数据源 config 带 `connection_id`, **同时保留合并后的完整连接字段**, Go 版照常读取
- OAuth 回调地址仍是 `${BASE_URL}/api/admin/oauth/callback`, CZL Connect 上无需改登记

## 架构要点

- **SEO**: 前端构建期在首页 meta (canonical / og:url / JSON-LD) 写 `__SEO_ORIGIN__` 占位符, `handler/seo.rs` 通过 rrstatic `seo_inject` 替换为 `BASE_URL` (启动时校验不含需转义字符); 后台页 `noindex`
- **请求分流** (`handler/random.rs::dispatch`): `/api/*` 走路由; 其余路径若正好是启用端点的 `url` → 随机跳转, 否则交给 `rrstatic` 托管前端 (`/admin/*` 登记为动态路由, 其它未知路径 404)
- **随机端点链路**: 仅浏览器 (`uautil::is_browser`) → Referer 黑名单 403 → 按 IP 限流 (20/s, 突发 40) → 记来源统计 → 解析 → 302 + `Cache-Control: no-store`; 总预算 10 秒
- **解析** (`service/random.rs`): 内存快照 (`service/catalog.rs`, 管理端写操作后整体 reload) 找端点 → 数据源随机排序逐个尝试, 第一个成功即返回 (单个上游故障自动兜底) → 先端点规则后全局规则做文本替换; `endpoint` 类型引用其它端点, 最多嵌套 5 层
- **数据源**: `manual` / `lankong` / `s3` 是列表型, 拉取结果进 `service/url_cache.rs` 内存缓存 (同一数据源的拉取串行; 普通读取复用排队期间的结果, 强制刷新一定按最新配置重拉; 拉取在独立任务中执行); 每次拉取的进度 (兰空按相册 / 页, S3 按目录 / 页, 含重试时间与失败原因) 记在内存 (`service/sync_progress.rs`), 后台轮询 `GET /data-sources/sync-progress`; 手动同步只在后台排队、立即返回, 已在拉取时不重复排队; 每次成功拉取后整份落盘 `data/url-cache.json`, 启动时按数据源配置摘要恢复, 重启不重拉。解析时未就绪的列表型数据源转后台预热, 先用同端点已就绪的数据源, 别无选择才等待; `api_get` / `api_post` / `endpoint` 每次实时取。S3 用手写 SigV4 ListObjects (v1/v2), 不引 AWS SDK
- **对接配置** (`service/connections.rs`): 兰空 (Token、接口地址) 与 S3 (端点、桶、密钥、域名等) 的连接信息集中存 `connections` 表 (camelCase JSON); 数据源只填相册 ID / 目录 / 后缀并引用它, 保存时由 `resolve_source_config` 合并连接字段入库; 对接配置修改后改写所有引用的数据源并后台重拉; 有引用不能删除; 接口回显时密钥置空只给末 4 位, 编辑留空沿用原值, 数据源视图去掉连接字段 (`strip_for_view`); `POST /connections/import` 从现有数据源提取并归并; `POST /connections/browse` (`service/browse.rs`) 列出兰空相册 / S3 某层目录, 供表单勾选
- **预加载** (`service/preloader.rs`): 启动后与每 30 分钟检查, 未缓存的拉取, 兰空 / S3 超过 24 小时强制刷新, 并发 5
- **来源统计** (`service/domain_stats.rs`): 内存按 (domain, path) 累加, 每分钟 upsert 到 `domain_stats` 与 `daily_domain_stats`, 每日表保留 90 天; 查询合并未落库部分
- **鉴权**: CZL Connect OAuth → 服务端 HMAC 签名会话 (密钥由 `OAUTH_CLIENT_SECRET` 派生, 7 天) 放 HttpOnly Cookie `ra_session`; 写操作 CSRF double-submit (`csrf_token` Cookie + `X-CSRF-Token` 头)。**任何 CZL Connect 账号登录即为管理员** (沿袭 Go 版)
- **对外接口**: `{ code, data, msg }` (`rust-web-utils::resputil`), JSON 字段 camelCase; 错误码集中在 `handler/error.rs` (40001 参数 / 40101 未登录 / 40301 CSRF / 40401 不存在 / 40901 冲突 / 42901 限流 / 50001 内部 / 50201 上游)

## 接口

公开: `GET /api/home` (首页聚合: 正文 / 运行指标 / 可见端点及调用数) · `GET /api/health` · `GET /robots.txt` · `GET /sitemap.xml`
登录: `GET /api/admin/oauth/login` · `GET /api/admin/oauth/callback` · `GET /api/admin/session` · `POST /api/admin/logout`
管理 (需会话): `connections` (CRUD + `POST import` `POST browse`) · `endpoints` (CRUD + `PUT sort-order`) · `endpoints/{id}/data-sources` · `data-sources/{id}` (+ `POST /sync`) · `data-sources/sync-progress` · `url-replace-rules` · `home-config` · `configs/{key}` · `domain-stats` (+ `/paths` `/trend` `PUT /block`) · `blocked-domains`

## 前端约定

见 `web/CLAUDE.md`。

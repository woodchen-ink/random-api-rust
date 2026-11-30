-- 与 Go 版 (GORM AutoMigrate) 生成的表结构一致, 已有 data.db 直接复用; 全部 IF NOT EXISTS, 对旧库是空操作。
-- 软删除列 deleted_at 保留以兼容旧数据: 读取时过滤 deleted_at IS NULL, 新的删除操作直接物理删除。

CREATE TABLE IF NOT EXISTS `api_endpoints` (
    `id` integer PRIMARY KEY AUTOINCREMENT,
    `name` text NOT NULL,
    `url` text NOT NULL,
    `description` text,
    `is_active` numeric DEFAULT true,
    `show_on_homepage` numeric DEFAULT true,
    `sort_order` integer DEFAULT 0,
    `created_at` datetime,
    `updated_at` datetime,
    `deleted_at` datetime
);
CREATE INDEX IF NOT EXISTS `idx_api_endpoints_deleted_at` ON `api_endpoints`(`deleted_at`);
CREATE INDEX IF NOT EXISTS `idx_api_endpoints_sort_order` ON `api_endpoints`(`sort_order`);
CREATE UNIQUE INDEX IF NOT EXISTS `idx_api_endpoints_url` ON `api_endpoints`(`url`);
CREATE UNIQUE INDEX IF NOT EXISTS `idx_api_endpoints_name` ON `api_endpoints`(`name`);

CREATE TABLE IF NOT EXISTS `data_sources` (
    `id` integer PRIMARY KEY AUTOINCREMENT,
    `endpoint_id` integer NOT NULL,
    `name` text NOT NULL,
    `type` text NOT NULL,
    `config` text NOT NULL,
    `is_active` numeric DEFAULT true,
    `last_sync` datetime,
    `created_at` datetime,
    `updated_at` datetime,
    `deleted_at` datetime,
    CONSTRAINT `fk_api_endpoints_data_sources` FOREIGN KEY (`endpoint_id`) REFERENCES `api_endpoints`(`id`)
);
CREATE INDEX IF NOT EXISTS `idx_data_sources_endpoint_id` ON `data_sources`(`endpoint_id`);
CREATE INDEX IF NOT EXISTS `idx_data_sources_deleted_at` ON `data_sources`(`deleted_at`);

CREATE TABLE IF NOT EXISTS `url_replace_rules` (
    `id` integer PRIMARY KEY AUTOINCREMENT,
    `endpoint_id` integer,
    `name` text NOT NULL,
    `from_url` text NOT NULL,
    `to_url` text NOT NULL,
    `is_active` numeric DEFAULT true,
    `created_at` datetime,
    `updated_at` datetime,
    `deleted_at` datetime,
    CONSTRAINT `fk_api_endpoints_url_replace_rules` FOREIGN KEY (`endpoint_id`) REFERENCES `api_endpoints`(`id`)
);
CREATE INDEX IF NOT EXISTS `idx_url_replace_rules_deleted_at` ON `url_replace_rules`(`deleted_at`);
CREATE INDEX IF NOT EXISTS `idx_url_replace_rules_endpoint_id` ON `url_replace_rules`(`endpoint_id`);

CREATE TABLE IF NOT EXISTS `configs` (
    `id` integer PRIMARY KEY AUTOINCREMENT,
    `key` text NOT NULL,
    `value` text,
    `type` text DEFAULT "string",
    `created_at` datetime,
    `updated_at` datetime
);
CREATE UNIQUE INDEX IF NOT EXISTS `idx_configs_key` ON `configs`(`key`);

CREATE TABLE IF NOT EXISTS `domain_stats` (
    `id` integer PRIMARY KEY AUTOINCREMENT,
    `domain` text NOT NULL,
    `count` integer DEFAULT 0,
    `last_seen` datetime,
    `created_at` datetime,
    `updated_at` datetime,
    `deleted_at` datetime,
    `path` text NOT NULL DEFAULT ""
);
CREATE INDEX IF NOT EXISTS `idx_domain_stats_deleted_at` ON `domain_stats`(`deleted_at`);
CREATE INDEX IF NOT EXISTS `idx_domain_stats_domain` ON `domain_stats`(`domain`);
CREATE UNIQUE INDEX IF NOT EXISTS `idx_domain_path` ON `domain_stats`(`domain`, `path`);

-- date 列: Go 版存 "YYYY-MM-DD HH:MM:SS+08:00" (UTC 零点), Rust 版统一为业务时区日期 "YYYY-MM-DD",
-- 启动时由 database::normalize_daily_dates 把旧格式合并转换
CREATE TABLE IF NOT EXISTS `daily_domain_stats` (
    `id` integer PRIMARY KEY AUTOINCREMENT,
    `domain` text NOT NULL,
    `date` datetime NOT NULL,
    `count` integer DEFAULT 0,
    `created_at` datetime,
    `updated_at` datetime,
    `deleted_at` datetime,
    `path` text NOT NULL DEFAULT ""
);
CREATE INDEX IF NOT EXISTS `idx_daily_domain_stats_deleted_at` ON `daily_domain_stats`(`deleted_at`);
CREATE INDEX IF NOT EXISTS `idx_daily_domain_stats_date` ON `daily_domain_stats`(`date`);
CREATE INDEX IF NOT EXISTS `idx_daily_domain_stats_domain` ON `daily_domain_stats`(`domain`);
CREATE UNIQUE INDEX IF NOT EXISTS `idx_date_domain_path` ON `daily_domain_stats`(`domain`, `path`, `date`);

CREATE TABLE IF NOT EXISTS `blocked_domains` (
    `id` integer PRIMARY KEY AUTOINCREMENT,
    `domain` text NOT NULL,
    `reason` text,
    `created_at` datetime,
    `updated_at` datetime,
    `deleted_at` datetime
);
CREATE INDEX IF NOT EXISTS `idx_blocked_domains_deleted_at` ON `blocked_domains`(`deleted_at`);
CREATE UNIQUE INDEX IF NOT EXISTS `idx_blocked_domains_domain` ON `blocked_domains`(`domain`);

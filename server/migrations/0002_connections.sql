-- 可复用的对接配置 (兰空图床 / S3 连接信息), Rust 版新增, Go 版忽略此表。
-- 引用它的数据源 config 里同时保留合并后的完整连接字段, 旧版本仍可直接读取数据源。
CREATE TABLE IF NOT EXISTS `connections` (
    `id` integer PRIMARY KEY AUTOINCREMENT,
    `name` text NOT NULL,
    `kind` text NOT NULL,
    `config` text NOT NULL,
    `created_at` datetime,
    `updated_at` datetime
);
CREATE UNIQUE INDEX IF NOT EXISTS `idx_connections_name` ON `connections`(`name`);

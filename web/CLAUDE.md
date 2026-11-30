# web/CLAUDE.md

React Router 8 框架模式, `ssr: false` + 构建期预渲染 (`/` 与 `/admin/*` 四个页面), 产物 `build/client` 由 Rust 服务托管; 没有运行时服务端, 不写 `action` / `headers`, 不用 `loader` (页面数据全部在浏览器经 TanStack Query 请求 `/api`)。

- 路由全部在 `app/routes.ts` 登记; 后台外壳 `routes/admin/layout.tsx` (桌面侧栏 / 手机顶栏 + 抽屉, 未登录渲染登录页)
- API 统一走 `app/lib/api.ts`: 解包 `{ code, data, msg }`, 写操作自动带 `X-CSRF-Token`, 错误文案按码映射且带数字码; 查询键集中在 `app/lib/query.ts`, 任一请求 40101 会清空会话回到登录页
- 后端 JSON 为 camelCase; 唯一例外是数据源 `config` 字段, 它是存库的 JSON 字符串, 内部键沿用 Go 版 snake_case, 由 `routes/admin/endpoints/components/source-config-fields.tsx` 负责双向转换
- 首页 (`routes/home`) 首屏固定暗色 (`.dark` 作用域), 接口列表为实时缩略图墙: 缩略图本身就是对接口的真实调用, 会计入调用统计
- 主题: `next-themes` (跟随系统 / 浅 / 深), 设计令牌全部在 `app/app.css`; 字体用本地字体栈, 不引网络字体
- `app/components/ui/` 由 shadcn CLI 管理, 不手改

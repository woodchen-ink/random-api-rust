const SITE_NAME = "Random API 随机API"
const SITE_DESCRIPTION = "随机图片、随机视频等接口，丰富快速稳定"

/** 站点级标题 / 描述; 各路由的 meta 统一经这里拼接后缀 */
export function siteMeta(title?: string, description = SITE_DESCRIPTION) {
  return [
    { title: title ? `${title} · ${SITE_NAME}` : SITE_NAME },
    { name: "description", content: description },
    { property: "og:title", content: title ?? SITE_NAME },
    { property: "og:description", content: description },
  ]
}

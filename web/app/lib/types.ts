export type SourceType = "lankong" | "manual" | "api_get" | "api_post" | "endpoint" | "s3"

export interface DataSource {
  id: number
  endpointId: number
  name: string
  type: SourceType
  /** JSON 字符串, 键名沿用旧版 (snake_case), 原样存库 */
  config: string
  isActive: boolean
  lastSync: string | null
  createdAt: string | null
  updatedAt: string | null
  /** 已缓存的 URL 数; 实时类型或尚未拉取为 null */
  urlCount: number | null
}

export interface Endpoint {
  id: number
  name: string
  url: string
  description: string
  isActive: boolean
  showOnHomepage: boolean
  sortOrder: number
  createdAt: string | null
  updatedAt: string | null
  dataSources: DataSource[]
}

export interface UrlRule {
  id: number
  endpointId: number | null
  endpointName: string | null
  name: string
  fromUrl: string
  toUrl: string
  isActive: boolean
  createdAt: string | null
  updatedAt: string | null
}

export interface SessionUser {
  id: number
  username: string
  nickname: string
  avatar: string
}

export interface HomeData {
  content: string
  serviceStartTime: string | null
  todayCallsTotal: number
  system: {
    startedAt: string
    uptimeSeconds: number
    numCpu: number
    activeTasks: number
    averageLatencyMs: number
    memoryBytes: number | null
  }
  endpoints: {
    name: string
    url: string
    description: string
    todayCalls: number
    totalCalls: number
    totalUrls: number
  }[]
}

export interface DomainCount {
  domain: string
  count: number
  isBlocked: boolean
  blockable: boolean
}

export interface DomainStats {
  summary: { today: number; week: number; month: number; total: number }
  top24Hours: DomainCount[]
  top7Days: DomainCount[]
  top30Days: DomainCount[]
  topTotal: DomainCount[]
}

export type StatsRange = "24h" | "7d" | "30d" | "total"

export interface PathCount {
  path: string
  count: number
}

export interface DailyPoint {
  date: string
  count: number
}

export interface BlockedDomain {
  id: number
  domain: string
  reason: string
  createdAt: string | null
}

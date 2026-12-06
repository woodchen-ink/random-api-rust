import { useEffect, useMemo, useState } from "react"
import { useQuery } from "@tanstack/react-query"
import { ChevronRight, Loader2, RefreshCw, X } from "lucide-react"

import { Button } from "~/components/ui/button"
import { Checkbox } from "~/components/ui/checkbox"
import { Input } from "~/components/ui/input"
import { api, errorText } from "~/lib/api"
import { formatNumber } from "~/lib/format"
import { queryKeys } from "~/lib/query"
import type { BrowseItem, ConnectionConfig, ConnectionKind } from "~/lib/types"
import { cn } from "~/lib/utils"
import type { ConfigDraft } from "./source-config-fields"

interface BrowseTarget {
  kind: ConnectionKind
  connectionId?: number
  config?: Partial<ConnectionConfig>
}

/** 当前草稿对应的连接; 手动填写且必填项不全时为 null */
function targetOf(kind: ConnectionKind, d: ConfigDraft): BrowseTarget | null {
  if (d.connectionId !== null) return { kind, connectionId: d.connectionId }
  if (kind === "lankong") {
    if (!d.apiToken.trim()) return null
    return {
      kind,
      config: { apiToken: d.apiToken.trim(), baseUrl: d.baseUrl.trim() },
    }
  }
  const config = {
    endpoint: d.s3Endpoint.trim(),
    bucketName: d.bucketName.trim(),
    region: d.region.trim(),
    accessKeyId: d.accessKeyId.trim(),
    secretAccessKey: d.secretAccessKey.trim(),
    listObjectsVersion: d.listObjectsVersion,
    usePathStyle: d.usePathStyle,
  }
  if (
    !config.endpoint ||
    !config.bucketName ||
    !config.accessKeyId ||
    !config.secretAccessKey
  )
    return null
  return { kind, config }
}

/**
 * 兰空相册 / S3 目录选择器: 已选项显示为标签, 展开后从图床 / 存储桶读取候选并勾选 (单选多选均可)。
 * 引用对接配置时展开即读取; 手动填写连接信息时点「读取」才请求, 避免边输入边请求
 */
export function RemotePicker({
  kind,
  draft,
  value,
  onChange,
  defaultOpen = false,
}: {
  kind: ConnectionKind
  draft: ConfigDraft
  value: string[]
  onChange: (v: string[]) => void
  defaultOpen?: boolean
}) {
  const live = targetOf(kind, draft)
  const liveKey = JSON.stringify(live)
  const [open, setOpen] = useState(defaultOpen)
  const [target, setTarget] = useState<BrowseTarget | null>(
    draft.connectionId !== null ? live : null
  )
  const [prefix, setPrefix] = useState("")
  const [filter, setFilter] = useState("")

  // 切换对接配置后自动换源; 手动填写的连接改动后需重新点读取
  useEffect(() => {
    setPrefix("")
    setTarget(draft.connectionId !== null ? live : null)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [liveKey])

  const query = useQuery({
    queryKey: queryKeys.browse(JSON.stringify(target), prefix),
    queryFn: () =>
      api.post<BrowseItem[]>("/api/admin/connections/browse", {
        ...target,
        prefix,
      }),
    enabled: open && target !== null,
    staleTime: 5 * 60_000,
    retry: false,
  })

  const names = useMemo(() => {
    const m = new Map<string, BrowseItem>()
    for (const it of query.data ?? []) m.set(it.id, it)
    return m
  }, [query.data])

  const items = useMemo(() => {
    const q = filter.trim().toLowerCase()
    const all = query.data ?? []
    if (!q) return all
    return all.filter(
      (it) => it.name.toLowerCase().includes(q) || it.id.includes(q)
    )
  }, [query.data, filter])

  const toggle = (id: string, on: boolean) =>
    onChange(on ? [...value, id] : value.filter((v) => v !== id))

  const load = () => {
    if (live === null) return
    setOpen(true)
    if (JSON.stringify(target) === liveKey) query.refetch()
    else setTarget(live)
  }

  const noun = kind === "lankong" ? "相册" : "目录"
  const crumbs = prefix ? prefix.split("/") : []

  return (
    <div className="space-y-2">
      <div className="flex flex-wrap items-center gap-1.5">
        {value.length === 0 && (
          <span className="text-xs text-foreground-subtle">
            {kind === "lankong" ? "未选择相册" : "未选择目录，拉取整个存储桶"}
          </span>
        )}
        {value.map((id) => (
          <span
            key={id}
            className="inline-flex h-6 items-center gap-1 rounded-md border bg-muted/50 pr-1 pl-2 text-xs"
          >
            <span className="max-w-48 truncate">
              {kind === "lankong" ? (names.get(id)?.name ?? `#${id}`) : id}
            </span>
            {kind === "lankong" && names.has(id) && (
              <span className="font-mono text-foreground-subtle">#{id}</span>
            )}
            <button
              type="button"
              aria-label={`移除 ${id}`}
              className="rounded p-0.5 text-foreground-subtle hover:bg-accent hover:text-foreground"
              onClick={() => toggle(id, false)}
            >
              <X className="size-3" />
            </button>
          </span>
        ))}
        <Button
          type="button"
          variant="outline"
          size="sm"
          className="h-6 px-2 text-xs"
          disabled={live === null}
          title={live === null ? "请先填写连接信息" : undefined}
          onClick={() => (open && target !== null ? setOpen(false) : load())}
        >
          {open && target !== null ? "收起" : `选择${noun}`}
        </Button>
      </div>

      {open && target !== null && (
        <div className="rounded-md border">
          <div className="flex items-center gap-2 border-b px-2 py-1.5">
            {kind === "s3" ? (
              <nav className="flex min-w-0 flex-1 flex-wrap items-center gap-0.5 text-xs">
                <Crumb active={!prefix} onClick={() => setPrefix("")}>
                  {draft.connectionId === null
                    ? draft.bucketName || "存储桶"
                    : "存储桶根目录"}
                </Crumb>
                {crumbs.map((seg, i) => (
                  <span key={i} className="flex items-center gap-0.5">
                    <ChevronRight className="size-3 text-foreground-subtle" />
                    <Crumb
                      active={i === crumbs.length - 1}
                      onClick={() =>
                        setPrefix(crumbs.slice(0, i + 1).join("/"))
                      }
                    >
                      {seg}
                    </Crumb>
                  </span>
                ))}
              </nav>
            ) : (
              <Input
                className="h-7 flex-1 text-xs"
                placeholder="搜索相册名称或 ID"
                value={filter}
                onChange={(e) => setFilter(e.target.value)}
              />
            )}
            <Button
              type="button"
              variant="ghost"
              size="icon"
              className="size-7 shrink-0"
              aria-label="重新读取"
              disabled={query.isFetching}
              onClick={load}
            >
              <RefreshCw
                className={cn("size-3.5", query.isFetching && "animate-spin")}
              />
            </Button>
          </div>
          <div className="max-h-60 overflow-y-auto p-1">
            {query.isPending ? (
              <p className="flex items-center gap-2 p-2 text-xs text-foreground-muted">
                <Loader2 className="size-3.5 animate-spin" />
                正在读取{noun}…
              </p>
            ) : query.isError ? (
              <p className="p-2 text-xs text-destructive">
                读取失败：{errorText(query.error)}
              </p>
            ) : items.length === 0 ? (
              <p className="p-2 text-xs text-foreground-muted">
                {filter
                  ? "没有匹配的相册"
                  : kind === "lankong"
                    ? "图床里还没有相册"
                    : "这一层没有子目录"}
              </p>
            ) : (
              items.map((it) => (
                <div
                  key={it.id}
                  className="flex items-center gap-2 rounded px-2 py-1 text-sm hover:bg-accent"
                >
                  <label className="flex min-w-0 flex-1 cursor-pointer items-center gap-2">
                    <Checkbox
                      checked={value.includes(it.id)}
                      onCheckedChange={(v) => toggle(it.id, v === true)}
                    />
                    <span className="truncate">{it.name}</span>
                    {kind === "lankong" && (
                      <span className="font-mono text-xs text-foreground-subtle">
                        #{it.id}
                      </span>
                    )}
                  </label>
                  {it.count != null && (
                    <span className="shrink-0 font-mono text-xs text-foreground-subtle tabular-nums">
                      {formatNumber(it.count)} 张
                    </span>
                  )}
                  {kind === "s3" && (
                    <button
                      type="button"
                      aria-label={`打开 ${it.name}`}
                      className="shrink-0 rounded p-1 text-foreground-subtle hover:bg-background hover:text-foreground"
                      onClick={() => setPrefix(it.id)}
                    >
                      <ChevronRight className="size-3.5" />
                    </button>
                  )}
                </div>
              ))
            )}
          </div>
        </div>
      )}
    </div>
  )
}

function Crumb({
  active,
  onClick,
  children,
}: {
  active: boolean
  onClick: () => void
  children: React.ReactNode
}) {
  return (
    <button
      type="button"
      className={cn(
        "max-w-40 truncate rounded px-1 py-0.5",
        active
          ? "font-medium text-foreground"
          : "text-foreground-muted hover:bg-accent hover:text-foreground"
      )}
      onClick={onClick}
    >
      {children}
    </button>
  )
}

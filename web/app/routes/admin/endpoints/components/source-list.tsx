import { useState } from "react"
import { useMutation, useQueryClient } from "@tanstack/react-query"
import { Pencil, Plus, RefreshCw, Trash2 } from "lucide-react"
import { toast } from "sonner"

import { ConfirmDialog } from "~/components/confirm-dialog"
import { Badge } from "~/components/ui/badge"
import { Button } from "~/components/ui/button"
import { Input } from "~/components/ui/input"
import { Switch } from "~/components/ui/switch"
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "~/components/ui/tooltip"
import { api, errorText } from "~/lib/api"
import { SOURCE_TYPE_LABEL, formatDateTime, formatNumber } from "~/lib/format"
import { queryKeys } from "~/lib/query"
import type { Connection, DataSource, Endpoint } from "~/lib/types"
import {
  type ConfigDraft,
  draftFromConfig,
  draftToConfig,
} from "./source-config-fields"

const REALTIME = new Set(["api_get", "api_post", "endpoint"])

/** 端点行展开后的数据源列表: 启停、同步、删除与关键参数 (相册 ID / 目录) 都在行内完成 */
export function SourceList({
  endpoint,
  endpoints,
  connections,
  onAdd,
  onEdit,
}: {
  endpoint: Endpoint
  endpoints: Endpoint[]
  connections: Connection[]
  onAdd: () => void
  onEdit: (s: DataSource) => void
}) {
  const queryClient = useQueryClient()
  const [deleting, setDeleting] = useState<DataSource | null>(null)
  const invalidate = () =>
    queryClient.invalidateQueries({ queryKey: queryKeys.endpoints })

  const save = useMutation({
    mutationFn: ({
      s,
      config,
      isActive,
    }: {
      s: DataSource
      config?: string
      isActive?: boolean
    }) =>
      api.put(`/api/admin/data-sources/${s.id}`, {
        name: s.name,
        type: s.type,
        config: config ?? s.config,
        isActive: isActive ?? s.isActive,
      }),
    onSuccess: (_, v) => {
      if (v.config !== undefined) toast.success("已保存，正在重新拉取")
      invalidate()
    },
    onError: (e) => toast.error(errorText(e)),
  })
  const sync = useMutation({
    mutationFn: (s: DataSource) =>
      api.post<DataSource>(`/api/admin/data-sources/${s.id}/sync`),
    onSuccess: (s) => {
      toast.success(`同步完成，共 ${formatNumber(s.urlCount ?? 0)} 条`)
      invalidate()
    },
    onError: (e) => toast.error(errorText(e)),
  })
  const remove = useMutation({
    mutationFn: (s: DataSource) => api.del(`/api/admin/data-sources/${s.id}`),
    onSuccess: () => {
      toast.success("数据源已删除")
      setDeleting(null)
      invalidate()
    },
    onError: (e) => toast.error(errorText(e)),
  })

  const connName = (id: number | null) =>
    connections.find((c) => c.id === id)?.name

  return (
    <div className="space-y-1 rounded-lg border bg-background p-1.5">
      {endpoint.dataSources.length === 0 && (
        <p className="px-2 py-3 text-sm text-foreground-muted">
          还没有数据源，没有数据源的端点无法返回地址
        </p>
      )}
      {endpoint.dataSources.map((s) => {
        const realtime = REALTIME.has(s.type)
        const draft = draftFromConfig(s.type, s.config)
        return (
          <div
            key={s.id}
            className="grid grid-cols-[minmax(0,10rem)_minmax(0,1fr)_auto] items-center gap-x-3 gap-y-1 rounded-md bg-card px-2.5 py-1.5 sm:grid-cols-[minmax(0,11rem)_minmax(0,1fr)_5rem_9rem_auto]"
          >
            <div className="min-w-0">
              <div className="truncate text-sm font-medium">{s.name}</div>
              <div className="flex items-center gap-1">
                <Badge variant="secondary" className="h-4 px-1.5 text-[10px]">
                  {SOURCE_TYPE_LABEL[s.type] ?? s.type}
                </Badge>
                {s.connectionId !== null && (
                  <span className="truncate text-[11px] text-foreground-subtle">
                    {connName(s.connectionId) ?? "对接配置已删除"}
                  </span>
                )}
              </div>
            </div>

            <ParamCell
              source={s}
              draft={draft}
              endpoints={endpoints}
              pending={save.isPending && save.variables?.s.id === s.id}
              onSave={(config) => save.mutate({ s, config })}
            />

            <div className="hidden text-right font-mono text-sm tabular-nums sm:block">
              {realtime ? (
                <span className="text-xs text-foreground-subtle">实时</span>
              ) : s.isActive && s.urlCount === null ? (
                <span className="text-xs text-warning">未加载</span>
              ) : (
                formatNumber(s.urlCount ?? 0)
              )}
            </div>
            <div className="hidden text-xs text-foreground-subtle sm:block">
              {realtime ? "" : formatDateTime(s.lastSync)}
            </div>

            <div className="flex items-center justify-end gap-0.5">
              <Switch
                checked={s.isActive}
                disabled={save.isPending}
                onCheckedChange={(v) => save.mutate({ s, isActive: v })}
                aria-label="启用数据源"
                className="mr-1"
              />
              {!realtime && (
                <IconAction
                  label="立即同步"
                  disabled={sync.isPending}
                  onClick={() => sync.mutate(s)}
                  icon={
                    <RefreshCw
                      className={
                        sync.isPending && sync.variables?.id === s.id
                          ? "animate-spin"
                          : undefined
                      }
                    />
                  }
                />
              )}
              <IconAction
                label="编辑全部配置"
                onClick={() => onEdit(s)}
                icon={<Pencil />}
              />
              <IconAction
                label="删除"
                onClick={() => setDeleting(s)}
                icon={<Trash2 />}
              />
            </div>
          </div>
        )
      })}
      <Button
        variant="ghost"
        size="sm"
        className="w-full justify-start text-foreground-muted"
        onClick={onAdd}
      >
        <Plus />
        添加数据源
      </Button>

      <ConfirmDialog
        open={deleting !== null}
        title="删除数据源"
        description={
          <>确定删除数据源「{deleting?.name}」吗？此操作无法恢复。</>
        }
        pending={remove.isPending}
        onConfirm={() => deleting && remove.mutate(deleting)}
        onOpenChange={(o) => !o && setDeleting(null)}
      />
    </div>
  )
}

/** 关键参数: 兰空相册 ID 与 S3 目录可直接改, 其它类型只展示摘要 */
function ParamCell({
  source: s,
  draft,
  endpoints,
  pending,
  onSave,
}: {
  source: DataSource
  draft: ConfigDraft
  endpoints: Endpoint[]
  pending: boolean
  onSave: (config: string) => void
}) {
  if (s.type === "lankong") {
    return (
      <InlineEdit
        label="相册"
        value={draft.albumIds}
        placeholder="相册 ID，逗号分隔"
        pending={pending}
        onSave={(v) =>
          onSave(draftToConfig("lankong", { ...draft, albumIds: v }))
        }
      />
    )
  }
  if (s.type === "s3") {
    return (
      <InlineEdit
        label="目录"
        value={draft.folderPath}
        placeholder="/ (整个存储桶)"
        pending={pending}
        onSave={(v) => onSave(draftToConfig("s3", { ...draft, folderPath: v }))}
      />
    )
  }
  let summary = ""
  if (s.type === "manual") {
    const n = draft.manualText
      .split("\n")
      .filter((l) => l.trim() && !l.trim().startsWith("#")).length
    summary = `${n} 条地址`
  } else if (s.type === "endpoint") {
    summary = draft.endpointIds
      .map((id) => endpoints.find((e) => e.id === id)?.name ?? `#${id}`)
      .join("、")
  } else {
    summary = draft.url
  }
  return (
    <div className="truncate font-mono text-xs text-foreground-muted">
      {summary || "—"}
    </div>
  )
}

function InlineEdit({
  label,
  value,
  placeholder,
  pending,
  onSave,
}: {
  label: string
  value: string
  placeholder: string
  pending: boolean
  onSave: (v: string) => void
}) {
  const [editing, setEditing] = useState(false)
  const [text, setText] = useState(value)

  const commit = () => {
    setEditing(false)
    if (text.trim() !== value.trim()) onSave(text)
  }

  if (editing) {
    return (
      <Input
        autoFocus
        className="h-7 font-mono text-xs"
        value={text}
        placeholder={placeholder}
        onChange={(e) => setText(e.target.value)}
        onBlur={commit}
        onKeyDown={(e) => {
          if (e.key === "Enter") commit()
          if (e.key === "Escape") {
            setText(value)
            setEditing(false)
          }
        }}
      />
    )
  }
  return (
    <button
      type="button"
      disabled={pending}
      onClick={() => {
        setText(value)
        setEditing(true)
      }}
      className="group flex min-w-0 items-center gap-1.5 rounded px-1 py-0.5 text-left hover:bg-accent"
      title="点击修改"
    >
      <span className="shrink-0 text-xs text-foreground-subtle">{label}</span>
      <span className="truncate font-mono text-xs">{value || placeholder}</span>
      <Pencil className="size-3 shrink-0 text-foreground-subtle opacity-0 group-hover:opacity-100" />
    </button>
  )
}

function IconAction({
  label,
  icon,
  onClick,
  disabled,
}: {
  label: string
  icon: React.ReactNode
  onClick: () => void
  disabled?: boolean
}) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button
          variant="ghost"
          size="icon-sm"
          aria-label={label}
          onClick={onClick}
          disabled={disabled}
        >
          {icon}
        </Button>
      </TooltipTrigger>
      <TooltipContent>{label}</TooltipContent>
    </Tooltip>
  )
}

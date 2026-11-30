import { useEffect, useState } from "react"
import { useMutation, useQueryClient } from "@tanstack/react-query"
import { Pencil, Plus, RefreshCw, Trash2 } from "lucide-react"
import { toast } from "sonner"

import { ConfirmDialog } from "~/components/confirm-dialog"
import { Badge } from "~/components/ui/badge"
import { Button } from "~/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "~/components/ui/dialog"
import { Switch } from "~/components/ui/switch"
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "~/components/ui/table"
import { Tooltip, TooltipContent, TooltipTrigger } from "~/components/ui/tooltip"
import { api, errorText } from "~/lib/api"
import { SOURCE_TYPE_LABEL, formatDateTime, formatNumber } from "~/lib/format"
import { queryKeys } from "~/lib/query"
import type { DataSource, Endpoint } from "~/lib/types"
import { SourceForm } from "./source-form"

const REALTIME = new Set(["api_get", "api_post", "endpoint"])

/** 某个端点的数据源: 列表视图与表单视图在同一弹窗内切换 */
export function SourcesDialog({
  endpoint,
  endpoints,
  open,
  onOpenChange,
}: {
  endpoint: Endpoint | null
  endpoints: Endpoint[]
  open: boolean
  onOpenChange: (open: boolean) => void
}) {
  const queryClient = useQueryClient()
  const [editing, setEditing] = useState<DataSource | "new" | null>(null)
  const [deleting, setDeleting] = useState<DataSource | null>(null)
  useEffect(() => {
    if (!open) setEditing(null)
  }, [open])

  const invalidate = () => queryClient.invalidateQueries({ queryKey: queryKeys.endpoints })

  const toggle = useMutation({
    mutationFn: (s: DataSource) =>
      api.put(`/api/admin/data-sources/${s.id}`, { name: s.name, type: s.type, config: s.config, isActive: !s.isActive }),
    onSuccess: invalidate,
    onError: (e) => toast.error(errorText(e)),
  })
  const sync = useMutation({
    mutationFn: (s: DataSource) => api.post<DataSource>(`/api/admin/data-sources/${s.id}/sync`),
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

  if (!endpoint) return null
  const sources = endpoint.dataSources

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="flex max-h-[85dvh] flex-col sm:max-w-4xl">
        <DialogHeader>
          <DialogTitle>
            {editing === null ? "数据源" : editing === "new" ? "添加数据源" : "编辑数据源"} · {endpoint.name}
          </DialogTitle>
          <DialogDescription>每次请求随机选一个启用的数据源，再从中随机取一条地址</DialogDescription>
        </DialogHeader>

        {editing !== null ? (
          <SourceForm
            endpointId={endpoint.id}
            source={editing === "new" ? null : editing}
            endpoints={endpoints.filter((e) => e.id !== endpoint.id)}
            onDone={() => {
              setEditing(null)
              invalidate()
            }}
            onCancel={() => setEditing(null)}
          />
        ) : (
          <div className="flex min-h-0 flex-1 flex-col gap-3">
            <div className="flex justify-end">
              <Button size="sm" onClick={() => setEditing("new")}>
                <Plus />
                添加数据源
              </Button>
            </div>
            <div className="min-h-0 flex-1 overflow-auto rounded-lg border">
              <Table>
                <TableHeader className="sticky top-0 bg-muted">
                  <TableRow>
                    <TableHead>名称</TableHead>
                    <TableHead>类型</TableHead>
                    <TableHead className="text-right">条目</TableHead>
                    <TableHead>最后同步</TableHead>
                    <TableHead>启用</TableHead>
                    <TableHead className="w-28 text-right">操作</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {sources.length === 0 ? (
                    <TableRow>
                      <TableCell colSpan={6} className="py-10 text-center text-sm text-foreground-muted">
                        暂无数据源
                      </TableCell>
                    </TableRow>
                  ) : (
                    sources.map((s) => {
                      const realtime = REALTIME.has(s.type)
                      const notLoaded = !realtime && s.isActive && s.urlCount === null
                      return (
                        <TableRow key={s.id}>
                          <TableCell className="font-medium">{s.name}</TableCell>
                          <TableCell>
                            <Badge variant="secondary">{SOURCE_TYPE_LABEL[s.type] ?? s.type}</Badge>
                          </TableCell>
                          <TableCell className="text-right font-mono text-sm tabular-nums">
                            {realtime ? (
                              <span className="text-foreground-subtle">实时</span>
                            ) : notLoaded ? (
                              <span className="text-warning">未加载</span>
                            ) : (
                              formatNumber(s.urlCount ?? 0)
                            )}
                          </TableCell>
                          <TableCell className="text-sm text-foreground-muted">
                            {realtime ? "—" : formatDateTime(s.lastSync)}
                          </TableCell>
                          <TableCell>
                            <Switch
                              checked={s.isActive}
                              disabled={toggle.isPending}
                              onCheckedChange={() => toggle.mutate(s)}
                              aria-label="启用数据源"
                            />
                          </TableCell>
                          <TableCell>
                            <div className="flex justify-end gap-0.5">
                              {!realtime && (
                                <IconAction
                                  label="立即同步"
                                  disabled={sync.isPending}
                                  onClick={() => sync.mutate(s)}
                                  icon={<RefreshCw className={sync.isPending && sync.variables?.id === s.id ? "animate-spin" : undefined} />}
                                />
                              )}
                              <IconAction label="编辑" onClick={() => setEditing(s)} icon={<Pencil />} />
                              <IconAction label="删除" onClick={() => setDeleting(s)} icon={<Trash2 />} />
                            </div>
                          </TableCell>
                        </TableRow>
                      )
                    })
                  )}
                </TableBody>
              </Table>
            </div>
          </div>
        )}

        <ConfirmDialog
          open={deleting !== null}
          title="删除数据源"
          description={<>确定删除数据源「{deleting?.name}」吗？此操作无法恢复。</>}
          pending={remove.isPending}
          onConfirm={() => deleting && remove.mutate(deleting)}
          onOpenChange={(o) => !o && setDeleting(null)}
        />
      </DialogContent>
    </Dialog>
  )
}

function IconAction({ label, icon, onClick, disabled }: { label: string; icon: React.ReactNode; onClick: () => void; disabled?: boolean }) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button variant="ghost" size="icon-sm" aria-label={label} onClick={onClick} disabled={disabled}>
          {icon}
        </Button>
      </TooltipTrigger>
      <TooltipContent>{label}</TooltipContent>
    </Tooltip>
  )
}

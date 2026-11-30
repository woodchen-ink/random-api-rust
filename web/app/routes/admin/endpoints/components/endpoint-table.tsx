import { useEffect, useState } from "react"
import {
  DndContext,
  type DragEndEvent,
  KeyboardSensor,
  PointerSensor,
  closestCenter,
  useSensor,
  useSensors,
} from "@dnd-kit/core"
import { SortableContext, arrayMove, sortableKeyboardCoordinates, useSortable, verticalListSortingStrategy } from "@dnd-kit/sortable"
import { CSS } from "@dnd-kit/utilities"
import { useMutation, useQueryClient } from "@tanstack/react-query"
import { Database, GripVertical, MoreHorizontal, Pencil, Trash2 } from "lucide-react"
import { toast } from "sonner"

import { Badge } from "~/components/ui/badge"
import { Button } from "~/components/ui/button"
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "~/components/ui/dropdown-menu"
import { Skeleton } from "~/components/ui/skeleton"
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "~/components/ui/table"
import { api, errorText } from "~/lib/api"
import { SOURCE_TYPE_LABEL } from "~/lib/format"
import { queryKeys } from "~/lib/query"
import type { Endpoint } from "~/lib/types"

interface Props {
  endpoints: Endpoint[] | undefined
  loading: boolean
  error: boolean
  onRetry: () => void
  onEdit: (e: Endpoint) => void
  onSources: (e: Endpoint) => void
  onDelete: (e: Endpoint) => void
}

export function EndpointTable({ endpoints, loading, error, onRetry, onEdit, onSources, onDelete }: Props) {
  const queryClient = useQueryClient()
  // 拖动时先本地重排, 请求失败再回滚到服务端顺序
  const [rows, setRows] = useState<Endpoint[]>([])
  useEffect(() => setRows(endpoints ?? []), [endpoints])

  const reorder = useMutation({
    mutationFn: (ordered: Endpoint[]) =>
      api.put("/api/admin/endpoints/sort-order", { items: ordered.map((e, i) => ({ id: e.id, sortOrder: i + 1 })) }),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: queryKeys.endpoints }),
    onError: (e) => {
      toast.error(errorText(e))
      setRows(endpoints ?? [])
    },
  })

  const sensors = useSensors(
    useSensor(PointerSensor, { activationConstraint: { distance: 4 } }),
    useSensor(KeyboardSensor, { coordinateGetter: sortableKeyboardCoordinates }),
  )

  const handleDragEnd = ({ active, over }: DragEndEvent) => {
    if (!over || active.id === over.id) return
    const from = rows.findIndex((r) => r.id === active.id)
    const to = rows.findIndex((r) => r.id === over.id)
    if (from < 0 || to < 0) return
    const next = arrayMove(rows, from, to)
    setRows(next)
    reorder.mutate(next)
  }

  return (
    <div className="min-h-0 flex-1 overflow-auto rounded-xl border bg-card shadow-card">
      <DndContext sensors={sensors} collisionDetection={closestCenter} onDragEnd={handleDragEnd}>
        <Table>
          <TableHeader className="sticky top-0 z-10 bg-muted">
            <TableRow>
              <TableHead className="w-10" />
              <TableHead>名称</TableHead>
              <TableHead>路径</TableHead>
              <TableHead>数据源</TableHead>
              <TableHead>状态</TableHead>
              <TableHead className="w-32 text-right">操作</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {loading ? (
              Array.from({ length: 6 }, (_, i) => (
                <TableRow key={i}>
                  <TableCell colSpan={6}>
                    <Skeleton className="h-6" />
                  </TableCell>
                </TableRow>
              ))
            ) : error ? (
              <TableRow>
                <TableCell colSpan={6} className="py-12 text-center text-sm text-foreground-muted">
                  加载失败
                  <Button variant="link" onClick={onRetry}>
                    重试
                  </Button>
                </TableCell>
              </TableRow>
            ) : rows.length === 0 ? (
              <TableRow>
                <TableCell colSpan={6} className="py-12 text-center text-sm text-foreground-muted">
                  还没有端点，点击右上角「新建端点」开始
                </TableCell>
              </TableRow>
            ) : (
              <SortableContext items={rows.map((r) => r.id)} strategy={verticalListSortingStrategy}>
                {rows.map((e) => (
                  <SortableRow key={e.id} endpoint={e} onEdit={onEdit} onSources={onSources} onDelete={onDelete} />
                ))}
              </SortableContext>
            )}
          </TableBody>
        </Table>
      </DndContext>
    </div>
  )
}

function SortableRow({
  endpoint: e,
  onEdit,
  onSources,
  onDelete,
}: {
  endpoint: Endpoint
  onEdit: (e: Endpoint) => void
  onSources: (e: Endpoint) => void
  onDelete: (e: Endpoint) => void
}) {
  const { attributes, listeners, setNodeRef, transform, transition, isDragging } = useSortable({ id: e.id })
  const active = e.dataSources.filter((s) => s.isActive)
  const kinds = [...new Set(active.map((s) => SOURCE_TYPE_LABEL[s.type] ?? s.type))]

  return (
    <TableRow
      ref={setNodeRef}
      style={{ transform: CSS.Transform.toString(transform), transition }}
      className={isDragging ? "relative z-20 bg-card shadow-card" : undefined}
    >
      <TableCell>
        <button
          type="button"
          aria-label="拖动排序"
          className="flex cursor-grab items-center rounded p-1 text-foreground-subtle hover:bg-accent active:cursor-grabbing"
          {...attributes}
          {...listeners}
        >
          <GripVertical className="size-4" />
        </button>
      </TableCell>
      <TableCell className="max-w-64">
        <div className="truncate font-medium">{e.name}</div>
        {e.description && <div className="truncate text-xs text-foreground-subtle">{e.description}</div>}
      </TableCell>
      <TableCell>
        <a href={`/${e.url}`} target="_blank" rel="noopener noreferrer" className="font-mono text-xs text-link hover:underline">
          /{e.url}
        </a>
      </TableCell>
      <TableCell className="text-sm text-foreground-muted">
        {active.length === 0 ? (
          <Badge variant="outline" className="border-warning text-warning">
            无启用数据源
          </Badge>
        ) : (
          <span>
            {active.length} 个 · {kinds.join(" / ")}
          </span>
        )}
      </TableCell>
      <TableCell>
        <div className="flex gap-1">
          {e.isActive ? <Badge variant="secondary">启用</Badge> : <Badge variant="outline">停用</Badge>}
          {!e.showOnHomepage && <Badge variant="outline">首页隐藏</Badge>}
        </div>
      </TableCell>
      <TableCell className="text-right">
        <div className="flex justify-end gap-1">
          <Button variant="outline" size="sm" onClick={() => onSources(e)}>
            <Database />
            数据源
          </Button>
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <Button variant="ghost" size="icon-sm" aria-label="更多操作">
                <MoreHorizontal />
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end">
              <DropdownMenuItem onClick={() => onEdit(e)}>
                <Pencil />
                编辑
              </DropdownMenuItem>
              <DropdownMenuItem variant="destructive" onClick={() => onDelete(e)}>
                <Trash2 />
                删除
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
      </TableCell>
    </TableRow>
  )
}

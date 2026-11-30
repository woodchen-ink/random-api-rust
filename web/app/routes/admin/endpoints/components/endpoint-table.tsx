import { Fragment, useEffect, useState } from "react"
import {
  DndContext,
  type DragEndEvent,
  KeyboardSensor,
  PointerSensor,
  closestCenter,
  useSensor,
  useSensors,
} from "@dnd-kit/core"
import {
  SortableContext,
  arrayMove,
  sortableKeyboardCoordinates,
  useSortable,
  verticalListSortingStrategy,
} from "@dnd-kit/sortable"
import { CSS } from "@dnd-kit/utilities"
import { useMutation, useQueryClient } from "@tanstack/react-query"
import {
  ChevronRight,
  GripVertical,
  MoreHorizontal,
  Pencil,
  Plus,
  Trash2,
} from "lucide-react"
import { toast } from "sonner"

import { Badge } from "~/components/ui/badge"
import { Button } from "~/components/ui/button"
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "~/components/ui/dropdown-menu"
import { Skeleton } from "~/components/ui/skeleton"
import { Switch } from "~/components/ui/switch"
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "~/components/ui/table"
import { api, errorText } from "~/lib/api"
import { SOURCE_TYPE_LABEL } from "~/lib/format"
import { queryKeys } from "~/lib/query"
import type { Connection, DataSource, Endpoint } from "~/lib/types"
import { cn } from "~/lib/utils"
import { SourceList } from "./source-list"

interface Props {
  endpoints: Endpoint[] | undefined
  loading: boolean
  error: boolean
  onRetry: () => void
  connections: Connection[]
  onEdit: (e: Endpoint) => void
  onDelete: (e: Endpoint) => void
  onEditSource: (e: Endpoint, s: DataSource | null) => void
}

export function EndpointTable({
  endpoints,
  loading,
  error,
  onRetry,
  connections,
  onEdit,
  onDelete,
  onEditSource,
}: Props) {
  const queryClient = useQueryClient()
  // 拖动时先本地重排, 请求失败再回滚到服务端顺序
  const [rows, setRows] = useState<Endpoint[]>([])
  useEffect(() => setRows(endpoints ?? []), [endpoints])
  const [expanded, setExpanded] = useState<Set<number>>(new Set())
  const toggleExpand = (id: number) =>
    setExpanded((prev) => {
      const next = new Set(prev)
      if (next.has(id)) next.delete(id)
      else next.add(id)
      return next
    })

  // 启用 / 首页开关直接在行内切换, 先本地改再提交, 失败回滚
  const patch = useMutation({
    mutationFn: (e: Endpoint) =>
      api.put(`/api/admin/endpoints/${e.id}`, {
        name: e.name,
        url: e.url,
        description: e.description,
        isActive: e.isActive,
        showOnHomepage: e.showOnHomepage,
      }),
    onSuccess: () =>
      queryClient.invalidateQueries({ queryKey: queryKeys.endpoints }),
    onError: (err) => {
      toast.error(errorText(err))
      setRows(endpoints ?? [])
    },
  })
  const handlePatch = (e: Endpoint) => {
    setRows((rs) => rs.map((r) => (r.id === e.id ? e : r)))
    patch.mutate(e)
  }

  const reorder = useMutation({
    mutationFn: (ordered: Endpoint[]) =>
      api.put("/api/admin/endpoints/sort-order", {
        items: ordered.map((e, i) => ({ id: e.id, sortOrder: i + 1 })),
      }),
    onSuccess: () =>
      queryClient.invalidateQueries({ queryKey: queryKeys.endpoints }),
    onError: (e) => {
      toast.error(errorText(e))
      setRows(endpoints ?? [])
    },
  })

  const sensors = useSensors(
    useSensor(PointerSensor, { activationConstraint: { distance: 4 } }),
    useSensor(KeyboardSensor, { coordinateGetter: sortableKeyboardCoordinates })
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
      <DndContext
        sensors={sensors}
        collisionDetection={closestCenter}
        onDragStart={() => setExpanded(new Set())}
        onDragEnd={handleDragEnd}
      >
        <Table>
          <TableHeader className="sticky top-0 z-10 bg-muted">
            <TableRow>
              <TableHead className="w-10" />
              <TableHead>名称</TableHead>
              <TableHead>路径</TableHead>
              <TableHead>数据源</TableHead>
              <TableHead className="w-16 text-center">启用</TableHead>
              <TableHead className="w-16 text-center">首页</TableHead>
              <TableHead className="w-20 text-right">操作</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {loading ? (
              Array.from({ length: 6 }, (_, i) => (
                <TableRow key={i}>
                  <TableCell colSpan={7}>
                    <Skeleton className="h-6" />
                  </TableCell>
                </TableRow>
              ))
            ) : error ? (
              <TableRow>
                <TableCell
                  colSpan={7}
                  className="py-12 text-center text-sm text-foreground-muted"
                >
                  加载失败
                  <Button variant="link" onClick={onRetry}>
                    重试
                  </Button>
                </TableCell>
              </TableRow>
            ) : rows.length === 0 ? (
              <TableRow>
                <TableCell
                  colSpan={7}
                  className="py-12 text-center text-sm text-foreground-muted"
                >
                  还没有端点，点击右上角「新建端点」开始
                </TableCell>
              </TableRow>
            ) : (
              <SortableContext
                items={rows.map((r) => r.id)}
                strategy={verticalListSortingStrategy}
              >
                {rows.map((e) => (
                  <Fragment key={e.id}>
                    <SortableRow
                      endpoint={e}
                      expanded={expanded.has(e.id)}
                      onToggle={() => toggleExpand(e.id)}
                      onPatch={handlePatch}
                      onEdit={onEdit}
                      onAddSource={() => onEditSource(e, null)}
                      onDelete={onDelete}
                    />
                    {expanded.has(e.id) && (
                      <TableRow className="hover:bg-transparent">
                        <TableCell
                          colSpan={7}
                          className="bg-muted/40 px-3 pt-0 pb-3 sm:pl-12"
                        >
                          <SourceList
                            endpoint={e}
                            endpoints={rows}
                            connections={connections}
                            onAdd={() => onEditSource(e, null)}
                            onEdit={(s) => onEditSource(e, s)}
                          />
                        </TableCell>
                      </TableRow>
                    )}
                  </Fragment>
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
  expanded,
  onToggle,
  onPatch,
  onEdit,
  onAddSource,
  onDelete,
}: {
  endpoint: Endpoint
  expanded: boolean
  onToggle: () => void
  onPatch: (e: Endpoint) => void
  onEdit: (e: Endpoint) => void
  onAddSource: () => void
  onDelete: (e: Endpoint) => void
}) {
  const {
    attributes,
    listeners,
    setNodeRef,
    transform,
    transition,
    isDragging,
  } = useSortable({ id: e.id })
  const active = e.dataSources.filter((s) => s.isActive)
  const kinds = [
    ...new Set(active.map((s) => SOURCE_TYPE_LABEL[s.type] ?? s.type)),
  ]
  const stop = (ev: React.SyntheticEvent) => ev.stopPropagation()

  return (
    <TableRow
      ref={setNodeRef}
      style={{ transform: CSS.Transform.toString(transform), transition }}
      onClick={onToggle}
      className={cn(
        "cursor-pointer",
        isDragging && "relative z-20 bg-card shadow-card",
        expanded && "bg-muted/40"
      )}
    >
      <TableCell onClick={stop}>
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
        <div className="flex items-center gap-1.5">
          <ChevronRight
            className={cn(
              "size-4 shrink-0 text-foreground-subtle transition-transform",
              expanded && "rotate-90"
            )}
          />
          <div className="min-w-0">
            <div className="truncate font-medium">{e.name}</div>
            {e.description && (
              <div className="truncate text-xs text-foreground-subtle">
                {e.description}
              </div>
            )}
          </div>
        </div>
      </TableCell>
      <TableCell onClick={stop}>
        <a
          href={`/${e.url}`}
          target="_blank"
          rel="noopener noreferrer"
          className="font-mono text-xs text-link hover:underline"
        >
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
      <TableCell className="text-center" onClick={stop}>
        <Switch
          checked={e.isActive}
          onCheckedChange={(v) => onPatch({ ...e, isActive: v })}
          aria-label="启用端点"
        />
      </TableCell>
      <TableCell className="text-center" onClick={stop}>
        <Switch
          checked={e.showOnHomepage}
          onCheckedChange={(v) => onPatch({ ...e, showOnHomepage: v })}
          aria-label="首页展示"
        />
      </TableCell>
      <TableCell className="text-right" onClick={stop}>
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <Button variant="ghost" size="icon-sm" aria-label="更多操作">
              <MoreHorizontal />
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end">
            <DropdownMenuItem onClick={onAddSource}>
              <Plus />
              添加数据源
            </DropdownMenuItem>
            <DropdownMenuItem onClick={() => onEdit(e)}>
              <Pencil />
              编辑名称与路径
            </DropdownMenuItem>
            <DropdownMenuItem variant="destructive" onClick={() => onDelete(e)}>
              <Trash2 />
              删除
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      </TableCell>
    </TableRow>
  )
}

import { useState } from "react"
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query"
import { Plus } from "lucide-react"
import { toast } from "sonner"

import type { Route } from "./+types/route"
import { ConfirmDialog } from "~/components/confirm-dialog"
import { PageHeader } from "~/components/page-header"
import { Button } from "~/components/ui/button"
import { api, errorText } from "~/lib/api"
import { queryKeys } from "~/lib/query"
import { siteMeta } from "~/lib/seo"
import { useConnections } from "~/lib/hooks/use-connections"
import type { DataSource, Endpoint } from "~/lib/types"
import { EndpointDialog } from "./components/endpoint-dialog"
import { EndpointTable } from "./components/endpoint-table"
import { SourceDialog } from "./components/source-dialog"

export const meta: Route.MetaFunction = () => siteMeta("API 端点")

export default function EndpointsPage() {
  const queryClient = useQueryClient()
  const {
    data: endpoints,
    isPending,
    isError,
    refetch,
  } = useQuery({
    queryKey: queryKeys.endpoints,
    queryFn: () => api.get<Endpoint[]>("/api/admin/endpoints"),
  })

  const [editing, setEditing] = useState<Endpoint | "new" | null>(null)
  const [sourceTarget, setSourceTarget] = useState<{
    endpoint: Endpoint
    source: DataSource | null
  } | null>(null)
  const connections = useConnections()
  const [deleting, setDeleting] = useState<Endpoint | null>(null)

  const remove = useMutation({
    mutationFn: (id: number) => api.del(`/api/admin/endpoints/${id}`),
    onSuccess: () => {
      toast.success("端点已删除")
      setDeleting(null)
      queryClient.invalidateQueries({ queryKey: queryKeys.endpoints })
    },
    onError: (e) => toast.error(errorText(e)),
  })

  return (
    <div className="flex h-full min-h-0 flex-col">
      <PageHeader
        title="API 端点"
        description="点击行展开数据源，开关与相册 ID / 目录可直接修改；拖动左侧手柄调整首页顺序"
        actions={
          <Button onClick={() => setEditing("new")}>
            <Plus />
            新建端点
          </Button>
        }
      />
      <EndpointTable
        endpoints={endpoints}
        loading={isPending}
        error={isError}
        onRetry={() => refetch()}
        connections={connections.data ?? []}
        onEdit={setEditing}
        onDelete={setDeleting}
        onEditSource={(endpoint, source) =>
          setSourceTarget({ endpoint, source })
        }
      />

      <EndpointDialog
        endpoint={editing === "new" ? null : editing}
        open={editing !== null}
        onOpenChange={(open) => !open && setEditing(null)}
      />
      <SourceDialog
        target={sourceTarget}
        endpoints={endpoints ?? []}
        onClose={() => setSourceTarget(null)}
      />
      <ConfirmDialog
        open={deleting !== null}
        title="删除端点"
        description={
          <>
            确定删除「{deleting?.name}
            」吗？该端点下的数据源与专属替换规则会一并删除，且无法恢复。
          </>
        }
        pending={remove.isPending}
        onConfirm={() => deleting && remove.mutate(deleting.id)}
        onOpenChange={(open) => !open && setDeleting(null)}
      />
    </div>
  )
}

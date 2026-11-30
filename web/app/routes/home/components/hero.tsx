import { useEffect, useState } from "react"
import { ArrowDown, RefreshCw, Zap } from "lucide-react"

import { Button } from "~/components/ui/button"
import type { HomeData } from "~/lib/types"
import { ServiceClock } from "./service-clock"
import { SystemStatus } from "./system-status"

/** 首屏: 深色紧凑横幅, 左侧价值陈述, 右侧用真实接口出图作为视觉锚点 */
export function Hero({ data }: { data: HomeData | undefined }) {
  const preview = data?.endpoints.find((e) => /pic|img|image/i.test(e.url)) ?? null
  const [origin, setOrigin] = useState("")
  const [nonce, setNonce] = useState(0)
  useEffect(() => setOrigin(window.location.origin), [])

  const snippet = `<img src="${origin || "https://your.domain"}/${preview?.url ?? "pic/all"}" />`

  return (
    <div className="dark relative flex flex-col bg-background text-foreground">
      <div
        aria-hidden
        className="pointer-events-none absolute inset-0 bg-[linear-gradient(var(--border)_1px,transparent_1px),linear-gradient(90deg,var(--border)_1px,transparent_1px)] bg-[size:48px_48px] opacity-40"
      />
      <header className="relative z-10 mx-auto flex w-full max-w-6xl items-center justify-between px-4 py-4 sm:px-6">
        <a href="/" className="flex items-center gap-2 text-sm font-semibold">
          <span className="flex size-7 items-center justify-center rounded-md bg-primary text-primary-foreground">
            <Zap className="size-4" />
          </span>
          Random API
        </a>
        <a href="/admin" className="text-sm text-foreground-muted hover:text-foreground">
          管理后台
        </a>
      </header>

      <div className="relative z-10 mx-auto grid w-full max-w-6xl items-center gap-8 px-4 pb-10 pt-4 sm:px-6 lg:grid-cols-[1.3fr_1fr] lg:pb-12">
        <div className="space-y-5">
          <h1 className="text-3xl font-semibold tracking-tight sm:text-4xl">
            随机图片与视频接口
            <span className="mt-1 block text-foreground-muted">一行代码接入</span>
          </h1>
          <p className="max-w-lg text-sm leading-6 text-foreground-muted">
            每次请求返回一张不同的图片或视频，直接用在 &lt;img&gt;、CSS 背景或播放器里。数据源统一托管，地址长期稳定。
          </p>
          <pre className="max-w-lg overflow-x-auto rounded-lg border bg-card px-4 py-3 font-mono text-xs text-foreground-muted">
            {snippet}
          </pre>
          <div className="flex flex-wrap items-center gap-4">
            <Button asChild>
              <a href="#endpoints">
                查看全部接口
                <ArrowDown />
              </a>
            </Button>
            {data?.serviceStartTime && <ServiceClock since={data.serviceStartTime} />}
          </div>
          {data && (
            <div className="border-t pt-4">
              <SystemStatus data={data} />
            </div>
          )}
        </div>

        <div className="relative mx-auto w-full max-w-sm lg:max-w-none">
          <div className="aspect-[4/3] overflow-hidden rounded-xl border bg-card">
            {preview ? (
              <img
                key={nonce}
                src={`/${preview.url}?n=${nonce}`}
                alt={`${preview.name} 随机示例`}
                className="size-full object-cover"
              />
            ) : (
              <div className="size-full animate-pulse bg-muted" />
            )}
          </div>
          {preview && (
            <div className="mt-2 flex items-center justify-between text-xs text-foreground-subtle">
              <span className="font-mono">/{preview.url}</span>
              <Button variant="ghost" size="sm" onClick={() => setNonce((n) => n + 1)}>
                <RefreshCw />
                换一张
              </Button>
            </div>
          )}
        </div>
      </div>
    </div>
  )
}

import { useState } from "react"
import { Check, Copy, ExternalLink, ImageOff, Play, Shuffle } from "lucide-react"
import { toast } from "sonner"

import { copyText } from "~/lib/clipboard"
import { formatNumber } from "~/lib/format"
import type { HomeData } from "~/lib/types"
import { cn } from "~/lib/utils"

type HomeEndpoint = HomeData["endpoints"][number]

const isVideo = (url: string) => /video|mp4|movie/i.test(url)

/** 图墙: 每个接口一块实时缩略图, 悬停出操作, 点「换一张」就地重抽 */
export function EndpointGrid({ endpoints }: { endpoints: HomeEndpoint[] }) {
  if (endpoints.length === 0) {
    return <p className="rounded-xl border bg-card p-8 text-center text-sm text-foreground-muted">暂无公开接口</p>
  }
  return (
    <div className="grid grid-cols-2 gap-2 sm:grid-cols-3 lg:grid-cols-4 xl:grid-cols-5">
      {endpoints.map((e) => (
        <Tile key={e.url} endpoint={e} />
      ))}
    </div>
  )
}

function Tile({ endpoint: e }: { endpoint: HomeEndpoint }) {
  const [nonce, setNonce] = useState(0)
  const [loaded, setLoaded] = useState(false)
  const [failed, setFailed] = useState(false)
  const [copied, setCopied] = useState(false)
  const video = isVideo(e.url)

  const handleShuffle = () => {
    setLoaded(false)
    setFailed(false)
    setNonce((n) => n + 1)
  }
  const handleCopy = async () => {
    try {
      await copyText(`${window.location.origin}/${e.url}`)
      setCopied(true)
      setTimeout(() => setCopied(false), 1500)
    } catch {
      toast.error("复制失败，请手动复制")
    }
  }

  return (
    <div className="group relative aspect-[4/3] overflow-hidden rounded-lg border bg-muted" title={e.description || e.name}>
      {video ? (
        <div className="flex size-full items-center justify-center text-foreground-subtle">
          <Play className="size-8" />
        </div>
      ) : failed ? (
        <div className="flex size-full items-center justify-center text-foreground-subtle">
          <ImageOff className="size-6" />
        </div>
      ) : (
        <img
          key={nonce}
          src={`/${e.url}?n=${nonce}`}
          alt={e.name}
          loading="lazy"
          onLoad={() => setLoaded(true)}
          onError={() => setFailed(true)}
          className={cn(
            "size-full object-cover transition-[opacity,transform] duration-300 group-hover:scale-105",
            loaded ? "opacity-100" : "opacity-0",
          )}
        />
      )}
      {!video && !loaded && !failed && <div className="absolute inset-0 animate-pulse bg-muted" />}

      <span className="absolute top-1.5 right-1.5 rounded-full bg-black/55 px-2 py-0.5 font-mono text-[11px] text-white tabular-nums backdrop-blur-sm">
        今日 {formatNumber(e.todayCalls)}
      </span>

      <div className="absolute inset-x-0 bottom-0 bg-black/60 px-2.5 py-1.5 text-white backdrop-blur-sm">
        <div className="truncate text-sm font-medium">{e.name}</div>
        <div className="flex items-center justify-between gap-2 font-mono text-[11px] text-white/70">
          <span className="truncate">/{e.url}</span>
          <span className="shrink-0 tabular-nums">{formatNumber(e.totalUrls)} 项</span>
        </div>
      </div>

      <div className="absolute top-2 left-2 flex gap-1.5 opacity-0 transition-opacity group-hover:opacity-100 group-focus-within:opacity-100 [@media(hover:none)]:opacity-100">
        {!video && <TileButton label="换一张" onClick={handleShuffle} icon={<Shuffle />} />}
        <TileButton label="复制地址" onClick={handleCopy} icon={copied ? <Check /> : <Copy />} />
        <a
          href={`/${e.url}`}
          target="_blank"
          rel="noopener noreferrer"
          aria-label="打开"
          className="flex size-9 items-center justify-center rounded-lg bg-black/55 text-white backdrop-blur-sm hover:bg-black/75 [&_svg]:size-4.5"
        >
          <ExternalLink />
        </a>
      </div>
    </div>
  )
}

function TileButton({ label, icon, onClick }: { label: string; icon: React.ReactNode; onClick: () => void }) {
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      onClick={onClick}
      className="flex size-9 items-center justify-center rounded-lg bg-black/55 text-white backdrop-blur-sm hover:bg-black/75 [&_svg]:size-4.5"
    >
      {icon}
    </button>
  )
}

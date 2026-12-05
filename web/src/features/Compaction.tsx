import { useState } from 'react'
import { Archive, Loader2 } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { ChatMarkdown } from '../markdown/ChatMarkdown'
import type { Compaction, ContextInfo, ContextPartKey } from '../types'
import { Button } from '../ui/components/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '../ui/components/dialog'
import { Popover, PopoverContent, PopoverTrigger } from '../ui/components/popover'
import { Textarea } from '../ui/components/textarea'
import { cn } from '../ui/lib/cn'
import { fmtCount, levelOf } from './Usage'

const RING: Record<string, string> = { ok: 'stroke-primary', warning: 'stroke-status-warn', danger: 'stroke-status-danger' }

const PART_COLOR: Record<ContextPartKey, string> = {
  system: 'bg-primary',
  tools: 'bg-primary/50',
  summary: 'bg-status-warn',
  user: 'bg-status-ok',
  assistant: 'bg-status-neutral',
  files: 'bg-destructive/70',
  overhead: 'bg-muted-foreground/50',
}

/**
 * How full the model's context is, relative to the point where the chat is
 * compacted automatically: a small ring in the conversation bar that opens a
 * breakdown (system prompt, tools, summary, messages, files, free space).
 */
export function ContextMeter({ info, onCompact }: { info: ContextInfo; onCompact?: () => void }) {
  const { t } = useTranslation()
  const [open, setOpen] = useState(false)
  const ratio = Math.min(1, info.used / Math.max(1, info.threshold))
  const level = levelOf(ratio)
  const r = 7
  const c = 2 * Math.PI * r
  const label = t('compaction.meter', {
    used: fmtCount(info.used),
    threshold: fmtCount(info.threshold),
    window: fmtCount(info.window),
  })
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <button
          type="button"
          className="inline-flex h-7 min-w-7 shrink-0 items-center justify-center gap-1 rounded-md px-1 font-mono text-xs text-muted-foreground hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          aria-label={label}
        >
          <svg viewBox="0 0 18 18" className="size-3.5 -rotate-90" aria-hidden>
            <circle cx="9" cy="9" r={r} fill="none" strokeWidth="2.5" className="stroke-muted" />
            <circle cx="9" cy="9" r={r} fill="none" strokeWidth="2.5" strokeLinecap="round" className={RING[level]} strokeDasharray={`${ratio * c} ${c}`} />
          </svg>
          {/* the number, not only the ring: a thin ring alone reads as a spinner */}
          <span>{Math.round(ratio * 100)}%</span>
        </button>
      </PopoverTrigger>
      <PopoverContent align="end" className="w-[22rem] max-w-[calc(100vw-2rem)]">
        <ContextDetails
          info={info}
          onCompact={
            onCompact
              ? () => {
                  setOpen(false)
                  onCompact()
                }
              : undefined
          }
        />
      </PopoverContent>
    </Popover>
  )
}

/** The breakdown: a stacked bar over the whole window and one row per part. */
function ContextDetails({ info, onCompact }: { info: ContextInfo; onCompact?: () => void }) {
  const { t } = useTranslation()
  const pct = (n: number) => `${((n / Math.max(1, info.window)) * 100).toFixed(n > 0 && n < info.window / 1000 ? 2 : 1)}%`
  const reserve = info.window - info.threshold
  const free = Math.max(0, info.threshold - info.used)
  const shown = info.parts.filter((p) => p.tokens > 0 || p.key === 'files' || p.key === 'user' || p.key === 'assistant')

  return (
    <div className="space-y-4">
      <div>
        <p className="text-sm font-medium">{t('context.title')}</p>
        <p className="font-mono text-xs text-muted-foreground">
          {t('context.total', { used: fmtCount(info.used), window: fmtCount(info.window), pct: pct(info.used) })}
        </p>
      </div>

      {/* the whole window: parts, free space, and the reserve kept for compaction */}
      <div className="flex h-3 w-full overflow-hidden rounded-full bg-muted" aria-hidden>
        {info.parts.map((p) =>
          p.tokens > 0 ? (
            <span key={p.key} className={PART_COLOR[p.key]} style={{ width: `${(p.tokens / info.window) * 100}%` }} />
          ) : null,
        )}
        <span style={{ width: `${(free / info.window) * 100}%` }} />
        <span
          className="bg-[repeating-linear-gradient(135deg,var(--color-muted-foreground)_0_2px,transparent_2px_6px)] opacity-30"
          style={{ width: `${(reserve / info.window) * 100}%` }}
        />
      </div>

      <ul className="space-y-1.5 text-sm">
        {shown.map((p) => (
          <li key={p.key} className="flex items-center gap-2">
            <span className={cn('size-2.5 shrink-0 rounded-sm', PART_COLOR[p.key])} aria-hidden />
            <span className="min-w-0 flex-1 truncate">
              {t(`context.part.${p.key}`)}
              {p.count != null ? <span className="text-muted-foreground"> · {t('context.items', { count: p.count })}</span> : null}
            </span>
            <span className="font-mono text-xs tabular-nums text-muted-foreground">
              {fmtCount(p.tokens)} <span className="opacity-70">({pct(p.tokens)})</span>
            </span>
          </li>
        ))}
        <li className="flex items-center gap-2">
          <span className="size-2.5 shrink-0 rounded-sm border border-border bg-muted" aria-hidden />
          <span className="min-w-0 flex-1">{t('context.part.free')}</span>
          <span className="font-mono text-xs tabular-nums text-muted-foreground">
            {fmtCount(free)} <span className="opacity-70">({pct(free)})</span>
          </span>
        </li>
        <li className="flex items-center gap-2">
          <span className="size-2.5 shrink-0 rounded-sm bg-[repeating-linear-gradient(135deg,var(--color-muted-foreground)_0_2px,transparent_2px_4px)] opacity-50" aria-hidden />
          <span className="min-w-0 flex-1">{t('context.part.reserve')}</span>
          <span className="font-mono text-xs tabular-nums text-muted-foreground">
            {fmtCount(reserve)} <span className="opacity-70">({pct(reserve)})</span>
          </span>
        </li>
      </ul>

      <p className="text-xs text-muted-foreground">
        {info.measured != null ? t('context.noteMeasured', { measured: fmtCount(info.measured) }) : t('context.noteEstimated')}
      </p>
      {onCompact ? (
        <div className="flex justify-end">
          <Button size="sm" variant="outline" onClick={onCompact}>
            <Archive />
            {t('compaction.menu')}
          </Button>
        </div>
      ) : null}
    </div>
  )
}

/** Marks where the older part of the chat was summarized; the summary opens on click. */
export function CompactionDivider({ compaction }: { compaction: Compaction }) {
  const { t } = useTranslation()
  return (
    <details className="group/compact">
      <summary className="flex cursor-pointer select-none items-center gap-3 text-xs text-muted-foreground [&::-webkit-details-marker]:hidden">
        <span className="h-px flex-1 bg-border" />
        <span className="inline-flex items-center gap-1.5 rounded-full border border-border px-2.5 py-1 hover:bg-muted">
          <Archive className="size-3.5" aria-hidden />
          {t(compaction.auto ? 'compaction.dividerAuto' : 'compaction.divider', {
            before: fmtCount(compaction.tokens_before),
            after: fmtCount(compaction.tokens_after),
          })}
        </span>
        <span className="h-px flex-1 bg-border" />
      </summary>
      <div className="mt-3 rounded-lg border border-border bg-muted/40 p-4">
        <p className="mb-2 text-xs text-muted-foreground">{t('compaction.summaryNote')}</p>
        <ChatMarkdown source={compaction.summary} />
      </div>
    </details>
  )
}

/** Shown in the thread while a summary is being written. */
export function CompactingNotice() {
  const { t } = useTranslation()
  return (
    <p className="flex items-center justify-center gap-2 text-sm text-muted-foreground" role="status">
      <Loader2 className="size-4 animate-spin motion-reduce:animate-none" aria-hidden />
      {t('compaction.running')}
    </p>
  )
}

/** Manual compaction with an optional note on what to keep. */
export function CompactDialog({
  open,
  onOpenChange,
  onCompact,
}: {
  open: boolean
  onOpenChange: (o: boolean) => void
  onCompact: (focus: string) => Promise<void>
}) {
  const { t } = useTranslation()
  const [focus, setFocus] = useState('')
  const [busy, setBusy] = useState(false)
  const run = async () => {
    setBusy(true)
    try {
      await onCompact(focus)
      setFocus('')
      onOpenChange(false)
    } finally {
      setBusy(false)
    }
  }
  return (
    <Dialog open={open} onOpenChange={(o) => !busy && onOpenChange(o)}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>{t('compaction.dialogTitle')}</DialogTitle>
          <DialogDescription>{t('compaction.dialogDescription')}</DialogDescription>
        </DialogHeader>
        <Textarea
          rows={3}
          value={focus}
          maxLength={2000}
          aria-label={t('compaction.focus')}
          placeholder={t('compaction.focusPlaceholder')}
          onChange={(e) => setFocus(e.target.value)}
        />
        <DialogFooter>
          <Button variant="outline" disabled={busy} onClick={() => onOpenChange(false)}>
            {t('common.cancel')}
          </Button>
          <Button disabled={busy} onClick={() => void run()} className={cn(busy && 'gap-2')}>
            {busy ? <Loader2 className="size-4 animate-spin" aria-hidden /> : null}
            {busy ? t('compaction.running') : t('compaction.run')}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

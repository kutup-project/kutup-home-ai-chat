import { createContext, useCallback, useContext, useEffect, useMemo, useState, type ReactNode } from 'react'
import { Link } from 'react-router-dom'
import { useTranslation } from 'react-i18next'
import { api } from '../api'
import { locale } from '../i18n'
import { WINDOWS, type Limits, type MyUsage, type Usage, type Window } from '../types'
import { Button } from '../ui/components/button'
import { Donut } from '../ui/components/donut'
import { Popover, PopoverContent, PopoverTrigger } from '../ui/components/popover'
import { cn } from '../ui/lib/cn'

// --- shared state: the caller's usage, refreshed after every reply ---

interface UsageState {
  data: MyUsage | null
  refresh: () => void
}

const UsageContext = createContext<UsageState>({ data: null, refresh: () => {} })

export function UsageProvider({ children }: { children: ReactNode }) {
  const [data, setData] = useState<MyUsage | null>(null)
  const refresh = useCallback(() => {
    api.myUsage().then(setData, () => {})
  }, [])
  useEffect(() => {
    refresh()
    // usage ages out of the rolling windows: keep the meter roughly current
    const timer = setInterval(refresh, 60_000)
    return () => clearInterval(timer)
  }, [refresh])
  const value = useMemo(() => ({ data, refresh }), [data, refresh])
  return <UsageContext.Provider value={value}>{children}</UsageContext.Provider>
}

export const useUsage = () => useContext(UsageContext)

// --- helpers ---

type Kind = 'tokens' | 'messages'

export interface Meter {
  window: Window
  kind: Kind
  used: number
  limit: number
  ratio: number
}

/** Every limited metric with its fill ratio, fullest first. */
export function meters(limits: Limits, usage: Usage): Meter[] {
  const out: Meter[] = []
  for (const window of WINDOWS) {
    for (const kind of ['tokens', 'messages'] as const) {
      const limit = limits[`${window}_${kind}`]
      if (limit == null) continue
      const used = usage[window][kind]
      out.push({ window, kind, used, limit, ratio: limit === 0 ? 1 : Math.min(1, used / limit) })
    }
  }
  return out.sort((a, b) => b.ratio - a.ratio)
}

export type Level = 'ok' | 'warning' | 'danger'
export const levelOf = (ratio: number): Level => (ratio >= 1 ? 'danger' : ratio >= 0.8 ? 'warning' : 'ok')

const LEVEL_BAR: Record<Level, string> = { ok: 'bg-chrome-active', warning: 'bg-status-warn', danger: 'bg-status-danger' }
const LEVEL_BAR_CONTENT: Record<Level, string> = { ok: 'bg-primary', warning: 'bg-status-warn', danger: 'bg-status-danger' }
const LEVEL_RING: Record<Level, string> = { ok: 'var(--primary)', warning: 'var(--status-warn)', danger: 'var(--status-danger)' }

export function fmtCount(n: number): string {
  return new Intl.NumberFormat(locale(), { notation: n >= 10_000 ? 'compact' : 'standard', maximumFractionDigits: 1 }).format(n)
}

// --- the sidebar meter (like Kutup Drive's storage meter) ---

/**
 * The caller's quota in the chrome's footer: the limit closest to being reached,
 * read as "X of Y". Clicking it opens every window, with a link to Settings.
 */
export function QuotaMeter() {
  const { t } = useTranslation()
  const { data } = useUsage()
  const [open, setOpen] = useState(false)
  if (!data) return null

  const top = data.unlimited ? null : (meters(data.limits, data.usage)[0] ?? null)
  const level = top ? levelOf(top.ratio) : 'ok'
  const caption = top
    ? t('usage.meter', { used: fmtCount(top.used), limit: fmtCount(top.limit), what: t(`usage.per.${top.window}.${top.kind}`) })
    : t('usage.meterUnlimited', { used: fmtCount(data.usage.day.tokens) })

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <button
          type="button"
          className="block w-full space-y-2 rounded-md px-1 py-1 text-left hover:bg-chrome-accent/60 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          aria-label={t('usage.open', { caption })}
        >
          {top ? (
            <div
              className="h-1.5 overflow-hidden rounded-full bg-chrome-accent"
              role="meter"
              aria-valuemin={0}
              aria-valuemax={top.limit}
              aria-valuenow={top.used}
              aria-label={t('usage.label')}
            >
              <div className={cn('h-full rounded-full', LEVEL_BAR[level])} style={{ width: `${top.ratio * 100}%` }} />
            </div>
          ) : null}
          <p className={cn('text-xs', level === 'danger' ? 'text-destructive' : 'text-chrome-muted')}>{caption}</p>
        </button>
      </PopoverTrigger>
      <PopoverContent side="top" align="start" className="w-80">
        <UsageSummary data={data} onNavigate={() => setOpen(false)} />
      </PopoverContent>
    </Popover>
  )
}

function UsageSummary({ data, onNavigate }: { data: MyUsage; onNavigate: () => void }) {
  const { t } = useTranslation()
  const all = data.unlimited ? [] : meters(data.limits, data.usage)
  const top = all[0]
  const level = top ? levelOf(top.ratio) : 'ok'
  return (
    <div className="space-y-4">
      <div className="flex items-center gap-3">
        <Donut
          className="size-12 shrink-0"
          thickness={0.2}
          minPercent={3}
          segments={top ? [[top.ratio * 100, LEVEL_RING[level]]] : []}
        />
        <div className="min-w-0">
          <p className="text-sm font-medium">{t('usage.title')}</p>
          <p className="text-sm text-muted-foreground">
            {data.unlimited ? t('usage.unlimited') : top ? t(`usage.level.${level}`) : t('usage.noLimits')}
          </p>
        </div>
      </div>
      <UsageTable data={data} compact />
      <div className="flex justify-end">
        <Button asChild size="sm" variant="outline" onClick={onNavigate}>
          <Link to="/settings#usage">{t('usage.details')}</Link>
        </Button>
      </div>
    </div>
  )
}

/** Usage per window: a bar per limited metric, plain numbers otherwise. */
export function UsageTable({ data, compact = false }: { data: MyUsage | { unlimited: boolean; limits: Limits; usage: Usage }; compact?: boolean }) {
  const { t } = useTranslation()
  return (
    <ul className={cn('space-y-3', compact && 'space-y-2.5')}>
      {WINDOWS.map((w) => (
        <li key={w} className="space-y-1.5">
          <p className="text-xs font-semibold uppercase tracking-wide text-muted-foreground">{t(`usage.window.${w}`)}</p>
          {(['tokens', 'messages'] as const).map((kind) => {
            const used = data.usage[w][kind]
            const limit = data.unlimited ? null : data.limits[`${w}_${kind}`]
            const ratio = limit == null ? 0 : limit === 0 ? 1 : Math.min(1, used / limit)
            return (
              <div key={kind} className="space-y-1">
                <div className="flex items-baseline justify-between gap-2 text-sm">
                  <span>{t(`usage.kind.${kind}`)}</span>
                  <span className="font-mono text-xs tabular-nums text-muted-foreground">
                    {limit == null
                      ? fmtCount(used)
                      : t('usage.ofLimit', { used: fmtCount(used), limit: fmtCount(limit) })}
                  </span>
                </div>
                {limit != null ? (
                  <div className="h-1.5 overflow-hidden rounded-full bg-muted" role="meter" aria-valuemin={0} aria-valuemax={limit} aria-valuenow={used} aria-label={t(`usage.per.${w}.${kind}`)}>
                    <div className={cn('h-full rounded-full', LEVEL_BAR_CONTENT[levelOf(ratio)])} style={{ width: `${ratio * 100}%` }} />
                  </div>
                ) : null}
              </div>
            )
          })}
        </li>
      ))}
      {!data.unlimited && data.limits.max_output_tokens != null ? (
        <li className="text-xs text-muted-foreground">{t('usage.maxReply', { n: fmtCount(data.limits.max_output_tokens) })}</li>
      ) : null}
    </ul>
  )
}

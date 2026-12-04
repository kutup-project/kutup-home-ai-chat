import { Check, CircleAlert, FileImage, FileText, Globe, Loader2, Search } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import type { ToolStep } from '../types'
import { cn } from '../ui/lib/cn'

/** A tool call still running (only id, name and input are known yet). */
export interface PendingStep {
  id: string
  name: string
  input: string
}

export type LiveStep = (ToolStep & { pending?: false }) | (PendingStep & { pending: true })

function hostOf(url: string): string {
  try {
    return new URL(url).host.replace(/^www\./, '')
  } catch {
    return url
  }
}

/**
 * The searches and page reads behind a reply: one line per step, with the
 * sources of each step under it. Open while running, collapsed afterwards.
 */
export function ToolSteps({ steps, live = false }: { steps: LiveStep[]; live?: boolean }) {
  const { t } = useTranslation()
  if (steps.length === 0) return null
  const searches = steps.filter((s) => s.name === 'web_search').length
  const reads = steps.filter((s) => s.name === 'web_fetch' || s.name === 'pdf_pages').length
  const running = steps.some((s) => s.pending)

  return (
    <details className="group/tools mb-2 text-sm" open={live}>
      <summary className="flex w-fit cursor-pointer select-none items-center gap-1.5 rounded-md px-1.5 py-0.5 text-xs font-medium text-muted-foreground hover:bg-muted">
        {running ? <Loader2 className="size-3.5 animate-spin" aria-hidden /> : <Globe className="size-3.5" aria-hidden />}
        {t('tools.summary', { searches, count: reads })}
      </summary>
      <ol className="mt-1.5 space-y-2 border-l-2 border-border pl-3">
        {steps.map((s) => (
          <li key={s.id} className="space-y-1">
            <div className="flex items-start gap-2 text-xs">
              <StepIcon step={s} />
              <span className="min-w-0 flex-1">
                <span className="text-foreground">
                  {s.name === 'web_search'
                    ? t(s.pending ? 'tools.searching' : 'tools.searched', { query: s.input })
                    : s.name === 'web_fetch'
                      ? t(s.pending ? 'tools.reading' : 'tools.read', { host: hostOf(s.input) })
                      : s.name === 'pdf_pages'
                        ? t(s.pending ? 'tools.viewing' : 'tools.viewed', { host: hostOf(s.input.split(' ')[0]) })
                        : s.name}
                </span>
                {!s.pending ? (
                  <span className={cn('ml-1.5', s.ok ? 'text-muted-foreground' : 'text-destructive')}>
                    · {s.ok ? stepSummary(s, t) : s.summary}
                  </span>
                ) : null}
              </span>
            </div>
            {!s.pending && s.ok && s.sources?.length ? (
              <ul className="ml-5 flex flex-wrap gap-1.5">
                {s.sources.slice(0, s.name === 'web_search' ? 6 : 1).map((src) => (
                  <li key={src.url} className="max-w-full">
                    <a
                      href={src.url}
                      target="_blank"
                      rel="noopener noreferrer"
                      title={src.title}
                      className="flex max-w-[16rem] items-center gap-1 truncate rounded-full border border-border bg-background px-2 py-0.5 text-xs text-muted-foreground hover:border-primary hover:text-foreground"
                    >
                      <span className="truncate">{hostOf(src.url)}</span>
                    </a>
                  </li>
                ))}
              </ul>
            ) : null}
          </li>
        ))}
      </ol>
    </details>
  )
}

function StepIcon({ step }: { step: LiveStep }) {
  const cls = 'mt-0.5 size-3.5 shrink-0'
  if (step.pending) return <Loader2 className={cn(cls, 'animate-spin text-muted-foreground')} aria-hidden />
  if (!step.ok) return <CircleAlert className={cn(cls, 'text-destructive')} aria-hidden />
  if (step.name === 'web_search') return <Search className={cn(cls, 'text-muted-foreground')} aria-hidden />
  if (step.name === 'web_fetch') return <FileText className={cn(cls, 'text-muted-foreground')} aria-hidden />
  if (step.name === 'pdf_pages') return <FileImage className={cn(cls, 'text-muted-foreground')} aria-hidden />
  return <Check className={cn(cls, 'text-muted-foreground')} aria-hidden />
}

/** "8 results" / "28,283 characters", from the stored summary's leading number. */
function stepSummary(s: ToolStep, t: (k: string, o?: Record<string, unknown>) => string): string {
  const n = Number.parseInt(s.summary, 10)
  if (Number.isNaN(n)) return s.summary
  if (s.name === 'web_search') return t('tools.results', { count: n })
  if (s.name === 'pdf_pages') return t('tools.pages', { count: n })
  return t('tools.chars', { count: n.toLocaleString() })
}

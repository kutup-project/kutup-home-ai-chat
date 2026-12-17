import { Brain, Check, ChevronRight, CircleAlert, FileImage, FileText, Globe, Loader2, Search, Wrench } from 'lucide-react'
import { useState } from 'react'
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

const READS = new Set(['web_fetch', 'pdf_pages'])

/** What a step does, in words: "Searching the web for …", "Read example.com". */
function stepText(s: LiveStep, t: (k: string, o?: Record<string, unknown>) => string): string {
  if (s.name === 'web_search') return t(s.pending ? 'tools.searching' : 'tools.searched', { query: s.input })
  if (s.name === 'web_fetch') return t(s.pending ? 'tools.reading' : 'tools.read', { host: hostOf(s.input) })
  if (s.name === 'pdf_pages') return t(s.pending ? 'tools.viewing' : 'tools.viewed', { host: hostOf(s.input.split(' ')[0]) })
  if (s.name === 'list_files') return t(s.pending ? 'files.toolListing' : 'files.toolListed')
  if (s.name === 'read_file') return t(s.pending ? 'files.toolReading' : 'files.toolRead', { name: s.input })
  if (s.name === 'search_files') return t(s.pending ? 'files.toolSearching' : 'files.toolSearched', { query: s.input })
  if (s.name === 'write_file') return t(s.pending ? 'files.toolWriting' : 'files.toolWritten', { name: s.input })
  if (s.name === 'edit_file') return t(s.pending ? 'files.toolEditing' : 'files.toolEdited', { name: s.input })
  if (s.name === 'run_code') return t(s.pending ? 'files.toolRunningCode' : 'files.toolRanCode', { lang: s.input || 'python' })
  if (s.name === 'convert_document') return t(s.pending ? 'files.toolConverting' : 'files.toolConverted', { name: s.input })
  if (s.name === 'generate_image') return t(s.pending ? 'tools.generatingImage' : 'tools.generatedImage', { prompt: s.input })
  return t(s.pending ? 'tools.using' : 'tools.used', { name: s.name })
}

/**
 * What happened before the answer, in one line that never changes height:
 * while the model works, a spinner and what it is doing now (thinking, the
 * search or page in progress); afterwards a summary ("Thought process · 2
 * searches · 3 pages read"). The reasoning and the steps open only when the
 * reader asks, so nothing opens and closes by itself and pushes the answer
 * around (as HuggingChat does).
 */
export function Activity({
  reasoning,
  steps,
  live = false,
  answering = false,
}: {
  reasoning?: string | null
  steps: LiveStep[]
  /** The reply is still streaming. */
  live?: boolean
  /** The answer text has started (the work before it is done). */
  answering?: boolean
}) {
  const { t } = useTranslation()
  const [open, setOpen] = useState(false)
  const hasDetails = Boolean(reasoning) || steps.length > 0
  const busy = live && !answering
  if (!busy && !hasDetails) return null

  const searches = steps.filter((s) => s.name === 'web_search').length
  const reads = steps.filter((s) => READS.has(s.name)).length
  const others = steps.length - searches - reads
  const pending = [...steps].reverse().find((s) => s.pending)

  let label: string
  if (busy) {
    label = pending ? stepText(pending, t) : reasoning || steps.length > 0 ? t('message.thinking') : t('message.waiting')
  } else {
    label = [
      reasoning ? t('message.thoughts') : null,
      searches ? t('tools.searchCount', { count: searches }) : null,
      reads ? t('tools.readCount', { count: reads }) : null,
      others ? t('tools.otherCount', { count: others }) : null,
    ]
      .filter(Boolean)
      .join(' · ')
  }
  const Icon = busy ? Loader2 : searches || reads ? Globe : others ? Wrench : Brain

  return (
    <div className="mb-2 text-sm">
      <button
        type="button"
        disabled={!hasDetails}
        aria-expanded={hasDetails ? open : undefined}
        aria-busy={busy || undefined}
        title={hasDetails ? t('tools.details') : undefined}
        onClick={() => setOpen((v) => !v)}
        className={cn(
          'flex h-7 max-w-full items-center gap-1.5 rounded-md px-1.5 text-xs font-medium text-muted-foreground outline-none',
          'enabled:hover:bg-muted enabled:hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring',
        )}
      >
        <Icon className={cn('size-3.5 shrink-0', busy && 'animate-spin motion-reduce:animate-none')} aria-hidden />
        <span className={cn('truncate', busy && 'animate-pulse motion-reduce:animate-none')}>{label}</span>
        {hasDetails ? (
          <ChevronRight className={cn('size-3.5 shrink-0 transition-transform', open && 'rotate-90')} aria-hidden />
        ) : null}
      </button>
      {open ? (
        <div className="mt-1.5 space-y-3 border-l-2 border-border pl-3">
          {reasoning ? (
            <div className="max-h-80 overflow-y-auto whitespace-pre-wrap text-xs leading-relaxed text-muted-foreground">
              {reasoning}
            </div>
          ) : null}
          {steps.length ? <StepList steps={steps} /> : null}
        </div>
      ) : null}
    </div>
  )
}

/** One line per step, with the sources of each step under it. */
function StepList({ steps }: { steps: LiveStep[] }) {
  const { t } = useTranslation()
  return (
    <ol className="space-y-2">
      {steps.map((s) => (
        <li key={s.id} className="space-y-1">
          <div className="flex items-start gap-2 text-xs">
            <StepIcon step={s} />
            <span className="min-w-0 flex-1">
              <span className="text-foreground">{stepText(s, t)}</span>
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
  )
}

function StepIcon({ step }: { step: LiveStep }) {
  const cls = 'mt-0.5 size-3.5 shrink-0'
  if (step.pending) return <Loader2 className={cn(cls, 'animate-spin text-muted-foreground')} aria-hidden />
  if (!step.ok) return <CircleAlert className={cn(cls, 'text-destructive')} aria-hidden />
  if (step.name === 'web_search') return <Search className={cn(cls, 'text-muted-foreground')} aria-hidden />
  if (step.name === 'web_fetch') return <FileText className={cn(cls, 'text-muted-foreground')} aria-hidden />
  if (step.name === 'pdf_pages' || step.name === 'generate_image') return <FileImage className={cn(cls, 'text-muted-foreground')} aria-hidden />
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

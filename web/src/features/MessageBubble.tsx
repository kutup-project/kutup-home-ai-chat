import { useState } from 'react'
import { Hourglass, AlertCircle, Check, Copy, Pencil, RotateCcw, Square } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { locale } from '../i18n'
import { ChatMarkdown } from '../markdown/ChatMarkdown'
import { ToolSteps, type LiveStep } from './ToolSteps'
import type { Message } from '../types'
import { Button } from '../ui/components/button'
import { Textarea } from '../ui/components/textarea'
import { Tooltip } from '../ui/components/tooltip'
import { cn } from '../ui/lib/cn'

function time(ts: number) {
  return new Date(ts * 1000).toLocaleTimeString(locale(), { hour: '2-digit', minute: '2-digit' })
}

/** Your message: a bubble on the right (Kutup's outgoing style). */
export function UserBubble({
  message: m,
  busy,
  onEdit,
}: {
  message: Message
  busy: boolean
  onEdit: (content: string) => void
}) {
  const { t } = useTranslation()
  const [editing, setEditing] = useState(false)
  const [draft, setDraft] = useState(m.content)

  if (editing) {
    return (
      <div className="flex justify-end">
        <div className="w-full max-w-[min(36rem,100%)] space-y-2">
          <Textarea
            value={draft}
            aria-label={t('message.editLabel')}
            rows={Math.min(12, draft.split('\n').length + 1)}
            onChange={(e) => setDraft(e.target.value)}
            autoFocus
          />
          <div className="flex justify-end gap-2">
            <Button variant="outline" size="sm" onClick={() => setEditing(false)}>
              {t('common.cancel')}
            </Button>
            <Button
              size="sm"
              disabled={!draft.trim() || busy}
              onClick={() => {
                setEditing(false)
                onEdit(draft.trim())
              }}
            >
              {t('message.saveSend')}
            </Button>
          </div>
        </div>
      </div>
    )
  }

  return (
    <div className="group/msg flex flex-col items-end">
      <div className="max-w-[min(36rem,calc(100%-3rem))] whitespace-pre-wrap break-words rounded-2xl rounded-br-md bg-primary px-3.5 py-2 text-sm text-primary-foreground dark:bg-accent dark:text-foreground">
        {m.content}
      </div>
      <div className="mt-1 flex h-6 items-center gap-1 text-xs text-muted-foreground">
        <span>{time(m.created_at)}</span>
        {!busy && m.id > 0 ? (
          <Tooltip label={t('message.edit')}>
            <Button
              variant="ghost"
              size="icon"
              className="size-6 opacity-0 group-hover/msg:opacity-100 focus-visible:opacity-100 [@media(hover:none)]:opacity-100"
              aria-label={t('message.edit')}
              onClick={() => {
                setDraft(m.content)
                setEditing(true)
              }}
            >
              <Pencil className="size-3.5" />
            </Button>
          </Tooltip>
        ) : null}
      </div>
    </div>
  )
}

/** A reply: full-width Markdown (AI answers are documents, not chat bubbles). */
export function AssistantMessage({
  message: m,
  canRetry,
  onRetry,
}: {
  message: Message
  canRetry: boolean
  onRetry: () => void
}) {
  const { t } = useTranslation()
  const [copied, setCopied] = useState(false)
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(m.content)
      setCopied(true)
      setTimeout(() => setCopied(false), 1500)
    } catch {
      // no clipboard access
    }
  }

  return (
    <div className="group/msg min-w-0">
      {m.reasoning ? <Thinking text={m.reasoning} /> : null}
      {m.tools?.length ? <ToolSteps steps={m.tools} /> : null}
      {m.content ? <ChatMarkdown source={m.content} /> : null}
      {m.status === 'stopped' ? (
        <p className="mt-2 inline-flex items-center gap-1 rounded-md bg-muted px-2 py-0.5 text-xs text-muted-foreground">
          <Square className="size-3" aria-hidden /> {t('message.stopped')}
        </p>
      ) : null}
      {m.status === 'error' ? (
        <p role="alert" className="mt-2 inline-flex items-center gap-1.5 rounded-md bg-destructive/10 px-2 py-1 text-xs text-destructive">
          <AlertCircle className="size-3.5" aria-hidden /> {m.error ?? t('message.error')}
        </p>
      ) : null}
      <div className="mt-1.5 flex h-7 items-center gap-0.5 text-xs text-muted-foreground">
        {m.content ? (
          <Tooltip label={copied ? t('message.copied') : t('message.copy')}>
            <Button variant="ghost" size="icon" className="size-7" aria-label={t('message.copyReply')} onClick={() => void copy()}>
              {copied ? <Check className="size-3.5" /> : <Copy className="size-3.5" />}
            </Button>
          </Tooltip>
        ) : null}
        {canRetry ? (
          <Tooltip label={t('message.regenerate')}>
            <Button variant="ghost" size="icon" className="size-7" aria-label={t('message.regenerate')} onClick={onRetry}>
              <RotateCcw className="size-3.5" />
            </Button>
          </Tooltip>
        ) : null}
        <span className="ml-1 min-w-0 truncate font-mono">
          {m.model}
          {m.completion_tokens != null ? (
            <span className="hidden sm:inline">{` · ${m.prompt_tokens ?? 0} → ${m.completion_tokens} tok`}</span>
          ) : null}
          {` · ${time(m.created_at)}`}
        </span>
      </div>
    </div>
  )
}

/** The reply while it streams in. */
export function StreamingMessage({
  content,
  reasoning,
  steps,
  queued,
}: {
  content: string
  reasoning: string
  steps: LiveStep[]
  /** Waiting for a free model slot (place in line, null = unknown). */
  queued?: number | null
}) {
  const { t } = useTranslation()
  if (queued !== undefined && !content && !reasoning && steps.length === 0) {
    return (
      <div className="min-w-0" aria-busy="true" aria-live="polite">
        <p className="inline-flex items-center gap-2 rounded-md bg-muted px-3 py-1.5 text-sm text-muted-foreground">
          <Hourglass className="size-4 animate-pulse motion-reduce:animate-none" aria-hidden />
          {queued ? t('message.queuedAt', { position: queued }) : t('message.queued')}
        </p>
      </div>
    )
  }
  return (
    <div className="min-w-0" aria-busy="true" aria-live="polite">
      {reasoning ? <Thinking text={reasoning} live={!content && steps.length === 0} /> : null}
      <ToolSteps steps={steps} live />
      {content ? (
        <ChatMarkdown source={content} streaming />
      ) : !reasoning && steps.length === 0 ? (
        <p className="flex gap-1 py-2" aria-label={t('message.waiting')}>
          {[0, 1, 2].map((i) => (
            <span
              key={i}
              className="size-1.5 animate-pulse rounded-full bg-muted-foreground motion-reduce:animate-none"
              style={{ animationDelay: `${i * 150}ms` }}
            />
          ))}
        </p>
      ) : null}
    </div>
  )
}

/** The model's reasoning, collapsed once the answer starts. */
function Thinking({ text, live = false }: { text: string; live?: boolean }) {
  const { t } = useTranslation()
  return (
    <details className="group/think mb-2 text-sm" open={live}>
      <summary
        className={cn(
          'w-fit cursor-pointer select-none rounded-md px-1.5 py-0.5 text-xs font-medium text-muted-foreground hover:bg-muted',
          live && 'animate-pulse motion-reduce:animate-none',
        )}
      >
        {live ? t('message.thinking') : t('message.thoughts')}
      </summary>
      <div className="mt-1.5 max-h-80 overflow-y-auto whitespace-pre-wrap border-l-2 border-border pl-3 text-xs leading-relaxed text-muted-foreground">
        {text}
      </div>
    </details>
  )
}

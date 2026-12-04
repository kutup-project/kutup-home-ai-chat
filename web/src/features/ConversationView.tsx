import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react'
import { Link, useNavigate, useSearchParams } from 'react-router-dom'
import { Archive, ArrowDown, ArrowLeft, Download, MoreVertical, ScrollText, Sparkles } from 'lucide-react'
import { toast } from 'sonner'
import { useTranslation } from 'react-i18next'
import { useConversations, useSession } from '../App'
import { api, sendMessage, serverMessage } from '../api'
import type { Compaction, ContextInfo, Conversation, Message } from '../types'
import { Button } from '../ui/components/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '../ui/components/dialog'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '../ui/components/dropdown-menu'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '../ui/components/select'
import { Textarea } from '../ui/components/textarea'
import { cn } from '../ui/lib/cn'
import { Composer } from './Composer'
import { useUsage } from './Usage'
import { AssistantMessage, StreamingMessage, UserBubble } from './MessageBubble'
import { CompactDialog, CompactingNotice, CompactionDivider, ContextMeter } from './Compaction'
import type { LiveStep } from './ToolSteps'

interface Draft {
  content: string
  reasoning: string
  steps: LiveStep[]
  /** Waiting for a gateway slot: place in line (null = unknown); absent once it runs. */
  queued?: number | null
}

const WEB_KEY = 'kutup-ai-chat.web'

function readWeb(): boolean {
  try {
    return localStorage.getItem(WEB_KEY) !== 'off'
  } catch {
    return true
  }
}

export function ConversationView({ conversationId }: { conversationId: string | null }) {
  const me = useSession()
  const [web, setWeb] = useState(readWeb)
  const toggleWeb = () =>
    setWeb((on) => {
      try {
        localStorage.setItem(WEB_KEY, on ? 'off' : 'on')
      } catch {
        // remembered for this page only
      }
      return !on
    })
  const { t } = useTranslation()
  const { upsert } = useConversations()
  const usage = useUsage()
  const navigate = useNavigate()
  const [conv, setConv] = useState<Conversation | null>(null)
  const [messages, setMessages] = useState<Message[]>([])
  const [draft, setDraft] = useState<Draft | null>(null)
  const [busy, setBusy] = useState(false)
  const [remoteBusy, setRemoteBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [models, setModels] = useState<string[]>([])
  const [model, setModel] = useState(me.default_model)
  // a new chat follows the model the server actually serves until one is picked here
  const picked = useRef(false)
  const [promptOpen, setPromptOpen] = useState(false)
  const [compactOpen, setCompactOpen] = useState(false)
  const [compactions, setCompactions] = useState<Compaction[]>([])
  const [context, setContext] = useState<ContextInfo | null>(null)
  const [compacting, setCompacting] = useState(false)
  const [loading, setLoading] = useState(conversationId !== null)
  const scroller = useRef<HTMLDivElement>(null)
  // jump to a message from a search result (?m=<id>), then highlight it briefly
  const [searchParams] = useSearchParams()
  const jumpTo = Number(searchParams.get('m')) || null
  const [flashId, setFlashId] = useState<number | null>(null)
  const stick = useRef(true)
  // scrolled up from the newest message: a button brings the reader back
  const [away, setAway] = useState(false)

  const load = useCallback(async () => {
    if (conversationId === null) return
    try {
      const d = await api.conversation(conversationId)
      setConv(d.conversation)
      setModel(d.conversation.model)
      setMessages(d.messages)
      setCompactions(d.compactions)
      setContext(d.context)
      setRemoteBusy(d.generating)
      setError(null)
    } catch (e) {
      setError(e instanceof Error ? e.message : t('thread.loadFailed'))
    } finally {
      setLoading(false)
    }
  }, [conversationId])

  useEffect(() => {
    void load()
  }, [load])

  // A reply started in another tab or device: poll until it is saved.
  useEffect(() => {
    if (!remoteBusy || busy) return
    const timer = setInterval(() => void load(), 2000)
    return () => clearInterval(timer)
  }, [remoteBusy, busy, load])

  useEffect(() => {
    api.models().then(
      (m) => {
        setModels(m.models)
        if (conversationId === null && !picked.current) setModel(m.default)
      },
      () => setModels([]),
    )
  }, [conversationId])

  useEffect(() => {
    if (!jumpTo || loading) return
    const el = document.getElementById(`msg-${jumpTo}`)
    if (!el) return
    stick.current = false
    el.scrollIntoView({ block: 'center', behavior: 'smooth' })
    setFlashId(jumpTo)
    const timer = setTimeout(() => setFlashId(null), 2500)
    return () => clearTimeout(timer)
  }, [jumpTo, loading, messages.length])

  // Stay pinned to the newest message unless the reader scrolled up.
  useLayoutEffect(() => {
    const el = scroller.current
    if (el && stick.current) el.scrollTop = el.scrollHeight
  }, [messages, draft])

  const onScroll = () => {
    const el = scroller.current
    if (!el) return
    stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 96
    setAway(!stick.current)
  }

  const toLatest = () => {
    const el = scroller.current
    if (!el) return
    stick.current = true
    el.scrollTo({ top: el.scrollHeight, behavior: 'smooth' })
  }

  const send = async (content: string, replaceFrom?: number) => {
    setError(null)
    setBusy(true)
    stick.current = true
    let id = conversationId
    try {
      if (id === null) {
        const c = await api.createConversation(model)
        id = c.id
        setConv(c)
        upsert(c)
        // Show the chat's address now without remounting this view mid-stream;
        // the router catches up when the reply is done.
        history.replaceState(history.state, '', `/c/${id}`)
      }
      const kept = replaceFrom === undefined ? messages : messages.filter((m) => m.id < replaceFrom)
      const pending: Message = {
        id: -1,
        role: 'user',
        content,
        reasoning: null,
        model: null,
        status: 'done',
        error: null,
        prompt_tokens: null,
        completion_tokens: null,
        created_at: Date.now() / 1000,
        tools: null,
        context_tokens: null,
      }
      setMessages([...kept, pending])
      setDraft({ content: '', reasoning: '', steps: [] })

      await sendMessage(
        id,
        { content, replace_from: replaceFrom, tools: me.tools && web },
        {
          user: ({ message, conversation }) => {
            setMessages((list) => list.map((m) => (m.id === -1 ? message : m)))
            setConv(conversation)
            upsert(conversation)
          },
          queued: ({ position }) =>
            setDraft((d) => (d ? { ...d, queued: position ?? (d.queued === undefined ? null : d.queued) } : d)),
          delta: ({ t }) => setDraft((d) => (d ? { ...d, queued: undefined, content: d.content + t } : d)),
          reasoning: ({ t }) => setDraft((d) => (d ? { ...d, queued: undefined, reasoning: d.reasoning + t } : d)),
          title: ({ conversation }) => {
            setConv((c) => (c && c.id === conversation.id ? conversation : c))
            upsert(conversation)
          },
          compaction_start: () => setCompacting(true),
          compaction: ({ compaction }) => {
            setCompacting(false)
            setCompactions((list) => [...list, compaction])
          },
          compaction_failed: () => setCompacting(false),
          tool_start: (s) =>
            setDraft((d) => (d ? { ...d, queued: undefined, steps: [...d.steps, { ...s, pending: true }] } : d)),
          tool_end: ({ step }) =>
            setDraft((d) =>
              d ? { ...d, steps: d.steps.map((x) => (x.id === step.id ? { ...step, pending: false } : x)) } : d,
            ),
          done: ({ message }) => setMessages((list) => [...list, message]),
          error: (e) => setError(serverMessage(e)),
        },
      )
    } catch (e) {
      setError(e instanceof Error ? e.message : t('thread.sendFailed'))
      if (id !== null) void load()
    } finally {
      setDraft(null)
      setBusy(false)
      setCompacting(false)
      usage.refresh()
      if (conversationId !== null) void api.conversation(conversationId).then((d) => setContext(d.context), () => {})
      if (conversationId === null && id !== null) navigate(`/c/${id}`, { replace: true })
    }
  }

  const stop = () => {
    if (conv) void api.stop(conv.id)
  }

  const changeModel = async (m: string) => {
    picked.current = true
    setModel(m)
    if (!conv) return
    try {
      const c = await api.updateConversation(conv.id, { model: m })
      setConv(c)
      upsert(c)
    } catch (e) {
      toast.error(e instanceof Error ? e.message : t('thread.modelFailed'))
    }
  }

  const lastUser = [...messages].reverse().find((m) => m.role === 'user')
  const lastAssistantId = [...messages].reverse().find((m) => m.role === 'assistant')?.id
  const generating = busy || remoteBusy
  const modelOptions = models.includes(model) ? models : [model, ...models]

  return (
    <div className="flex h-full min-h-0 flex-col">
      {/* Conversation bar, as Kutup Chat's: back (phones), the title with the model and the
          context meter under it (so the title keeps the width), then the chat's menu. */}
      <div className="flex h-14 shrink-0 items-center gap-1 border-b border-border px-1.5 md:gap-2 md:px-4">
        <Button asChild variant="ghost" size="icon" className="shrink-0 lg:hidden" aria-label={t('thread.back')}>
          <Link to="/">
            <ArrowLeft />
          </Link>
        </Button>
        <div className="flex min-w-0 flex-1 flex-col justify-center pl-1 lg:pl-0">
          <h1 className="flex min-w-0 items-center gap-1.5 font-display text-[0.95rem] font-semibold leading-5">
            {conv ? null : <Sparkles className="size-4 shrink-0 text-primary" aria-hidden />}
            <span className="truncate">{conv?.title ?? t('thread.newChat')}</span>
          </h1>
          <div className="flex h-5 min-w-0 items-center gap-1 text-xs text-muted-foreground">
            <Select value={model} onValueChange={(v) => void changeModel(v)} disabled={generating}>
              <SelectTrigger
                className={cn(
                  'h-5 w-auto min-w-0 justify-start gap-0.5 rounded-sm border-0 bg-transparent px-0.5 py-0 font-mono text-xs text-muted-foreground',
                  'hover:text-foreground focus:ring-offset-0 [&>svg]:size-3.5',
                )}
                aria-label={t('thread.model')}
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent align="start">
                {modelOptions.map((m) => (
                  <SelectItem key={m} value={m} className="font-mono text-xs">
                    {m}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
            {context ? (
              <>
                <span aria-hidden>·</span>
                <ContextMeter info={context} onCompact={!generating && messages.length >= 4 ? () => setCompactOpen(true) : undefined} />
              </>
            ) : null}
          </div>
        </div>
        {conv ? (
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <Button variant="ghost" size="icon" aria-label={t('thread.options')}>
                <MoreVertical />
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end">
              <DropdownMenuItem onSelect={() => setPromptOpen(true)}>
                <ScrollText />
                {t('thread.systemPrompt')}
              </DropdownMenuItem>
              <DropdownMenuItem disabled={generating || messages.length < 4} onSelect={() => setCompactOpen(true)}>
                <Archive />
                {t('compaction.menu')}
              </DropdownMenuItem>
              <DropdownMenuItem asChild>
                <a href={api.exportUrl(conv.id)} download>
                  <Download />
                  {t('thread.export')}
                </a>
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        ) : null}
      </div>

      <div className="relative flex min-h-0 flex-1 flex-col">
        <div ref={scroller} onScroll={onScroll} className="min-h-0 flex-1 overflow-y-auto overscroll-contain">
          <div className="mx-auto flex max-w-3xl flex-col gap-6 px-4 py-6">
            {loading ? <p className="text-center text-sm text-muted-foreground">{t('common.loading')}</p> : null}
            {!loading && messages.length === 0 && !draft ? (
              <div className="mt-[16vh] flex flex-col items-center gap-2 text-center">
                <Sparkles className="size-9 text-primary" aria-hidden />
                <p className="font-display text-xl font-semibold">{t('thread.emptyTitle')}</p>
                <p className="font-mono text-xs text-muted-foreground">{model}</p>
              </div>
            ) : null}
            {messages.map((m, i) => {
              // a divider after the last message folded into each summary
              const folded = compactions.filter(
                (c) => c.upto_message_id >= m.id && (messages[i + 1] === undefined || c.upto_message_id < messages[i + 1].id),
              )
              return (
                <div key={m.id} id={`msg-${m.id}`} className={cn('scroll-mt-24 rounded-xl transition-shadow duration-700', flashId === m.id && 'ring-2 ring-status-warn ring-offset-4 ring-offset-background')}>
                  {m.role === 'user' ? (
                    <UserBubble message={m} busy={generating} onEdit={(c) => void send(c, m.id)} />
                  ) : (
                    <AssistantMessage
                      message={m}
                      canRetry={m.id === lastAssistantId && !generating && !!lastUser}
                      onRetry={() => lastUser && void send(lastUser.content, lastUser.id)}
                    />
                  )}
                  {folded.map((c) => (
                    <CompactionDivider key={`c${c.id}`} compaction={c} />
                  ))}
                </div>
              )
            })}
            {compacting ? <CompactingNotice /> : null}
            {draft ? <StreamingMessage content={draft.content} reasoning={draft.reasoning} steps={draft.steps} queued={draft.queued} /> : null}
            {remoteBusy && !busy ? (
              <p className="text-center text-sm text-muted-foreground">{t('thread.remoteBusy')}</p>
            ) : null}
            {error ? (
              <p role="alert" className="text-center text-sm text-destructive">
                {error}
              </p>
            ) : null}
          </div>
        </div>
        {/* over the messages, so showing it moves nothing */}
        <Button
          variant="outline"
          size="icon"
          onClick={toLatest}
          aria-label={t('thread.toLatest')}
          title={t('thread.toLatest')}
          tabIndex={away ? 0 : -1}
          aria-hidden={!away}
          className={cn(
            'absolute bottom-3 left-1/2 size-10 -translate-x-1/2 rounded-full bg-background shadow-md transition-opacity',
            away ? 'opacity-100' : 'pointer-events-none opacity-0',
          )}
        >
          <ArrowDown />
        </Button>
      </div>

      <div className="shrink-0 border-t border-border px-2 pb-[max(0.5rem,env(safe-area-inset-bottom))] pt-2 md:px-3 md:pb-[max(0.75rem,env(safe-area-inset-bottom))] md:pt-3">
        <div className="mx-auto max-w-3xl">
          <Composer
            generating={generating}
            onSend={(c) => void send(c)}
            onStop={stop}
            web={me.tools ? { on: web, toggle: toggleWeb } : undefined}
          />
        </div>
      </div>

      {conv ? (
        <CompactDialog
          open={compactOpen}
          onOpenChange={setCompactOpen}
          onCompact={async (focus) => {
            try {
              await api.compact(conv.id, focus)
              toast.success(t('compaction.done'))
              await load()
              usage.refresh()
            } catch (e) {
              toast.error(e instanceof Error ? e.message : t('compaction.failed'))
            }
          }}
        />
      ) : null}

      {conv ? (
        <SystemPromptDialog
          open={promptOpen}
          onOpenChange={setPromptOpen}
          conv={conv}
          onSaved={(c) => {
            setConv(c)
            upsert(c)
          }}
        />
      ) : null}
    </div>
  )
}

function SystemPromptDialog({
  open,
  onOpenChange,
  conv,
  onSaved,
}: {
  open: boolean
  onOpenChange: (o: boolean) => void
  conv: Conversation
  onSaved: (c: Conversation) => void
}) {
  const { t } = useTranslation()
  const [text, setText] = useState(conv.system_prompt ?? '')
  const [saving, setSaving] = useState(false)
  useEffect(() => {
    if (open) setText(conv.system_prompt ?? '')
  }, [open, conv.system_prompt])

  const save = async (value: string | null) => {
    setSaving(true)
    try {
      onSaved(await api.updateConversation(conv.id, { system_prompt: value }))
      onOpenChange(false)
      toast.success(value ? t('thread.promptSaved') : t('thread.promptDefault'))
    } catch (e) {
      toast.error(e instanceof Error ? e.message : t('thread.saveFailed'))
    } finally {
      setSaving(false)
    }
  }

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-xl">
        <DialogHeader>
          <DialogTitle>{t('thread.systemPrompt')}</DialogTitle>
          <DialogDescription>{t('thread.promptDescription')}</DialogDescription>
        </DialogHeader>
        <Textarea
          rows={8}
          value={text}
          aria-label={t('thread.systemPrompt')}
          placeholder={t('thread.promptPlaceholder')}
          onChange={(e) => setText(e.target.value)}
        />
        <DialogFooter>
          <Button variant="outline" disabled={saving} onClick={() => void save(null)}>
            {t('thread.useDefault')}
          </Button>
          <Button disabled={saving} onClick={() => void save(text)}>
            {t('common.save')}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

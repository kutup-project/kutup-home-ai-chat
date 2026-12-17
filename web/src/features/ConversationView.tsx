import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react'
import { Link, useNavigate, useSearchParams } from 'react-router-dom'
import { Archive, ArrowDown, ChevronDown, Download, FileText, FolderKanban, Image as ImageIcon, Menu, ScrollText, Sparkles, SquarePen } from 'lucide-react'
import { toast } from 'sonner'
import { useTranslation } from 'react-i18next'
import { useConversations, useSession } from '../App'
import { api, sendMessage, serverMessage } from '../api'
import type { Compaction, ContextInfo, Conversation, FileSummary, Message } from '../types'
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
import { Textarea } from '../ui/components/textarea'
import { cn } from '../ui/lib/cn'
import { Composer } from './Composer'
import { FileDrawer } from './FileDrawer'
import { ModelPicker } from './ModelPicker'
import { useShellNav } from '../ui/components/app-shell'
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
  const { openNavigation } = useShellNav()
  const [conv, setConv] = useState<Conversation | null>(null)
  const [messages, setMessages] = useState<Message[]>([])
  const [files, setFiles] = useState<FileSummary[]>([])
  const [pendingFiles, setPendingFiles] = useState<File[]>([])
  const [activeFileId, setActiveFileId] = useState<string | null>(null)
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
  // the floating composer's height: the messages keep that much room at the bottom
  const composerBox = useRef<HTMLDivElement>(null)
  const content = useRef<HTMLDivElement>(null)
  const [composerH, setComposerH] = useState(0)
  useLayoutEffect(() => {
    const box = composerBox.current
    if (!box) return
    const obs = new ResizeObserver(() => setComposerH(box.offsetHeight))
    obs.observe(box)
    return () => obs.disconnect()
  }, [])
  // content that grows after it is shown (a diagram drawn, an image loaded) keeps a pinned
  // reader at the newest message
  useEffect(() => {
    const el = content.current
    if (!el) return
    const obs = new ResizeObserver(() => {
      const sc = scroller.current
      if (sc && stick.current) sc.scrollTop = sc.scrollHeight
    })
    obs.observe(el)
    return () => obs.disconnect()
  }, [])

  const load = useCallback(async () => {
    if (conversationId === null) return
    try {
      const d = await api.conversation(conversationId)
      setConv(d.conversation)
      setModel(d.conversation.model)
      setMessages(d.messages)
      setFiles(d.files ?? [])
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
    const toUpload = replaceFrom === undefined ? pendingFiles : []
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
      let uploadedIds: string[] = []
      if (toUpload.length > 0 && me.files) {
        const uploaded = await api.uploadFiles(id, toUpload)
        uploadedIds = uploaded.map((f) => f.id)
        setPendingFiles([])
        const latest = await api.listFiles(id)
        setFiles(latest)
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
        {
          content,
          replace_from: replaceFrom,
          tools: me.tools && web,
          file_ids: uploadedIds.length ? uploadedIds : undefined,
        },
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
          files_updated: () => {
            if (id) {
              void api.listFiles(id).then(
                (list) => {
                  setFiles(list)
                  // Auto-open the newest generated/edited artifact on desktop (Claude-style),
                  // except raster images which already render inline in chat.
                  const newest = list[0]
                  const isRasterImage =
                    newest?.mime_type.startsWith('image/') && newest.mime_type !== 'image/svg+xml'
                  if (newest && window.innerWidth >= 1024 && !isRasterImage) {
                    setActiveFileId(newest.id)
                  }
                },
                () => {},
              )
            }
          },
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
  const activeFile = files.find((f) => f.id === activeFileId) ?? null

  const removeFile = async (fileId: string) => {
    try {
      await api.deleteFile(fileId)
      setFiles((list) => list.filter((f) => f.id !== fileId))
      if (activeFileId === fileId) setActiveFileId(null)
    } catch (e) {
      toast.error(e instanceof Error ? e.message : t('files.deleteFailed'))
    }
  }

  return (
    <div className="flex h-full min-h-0">
      <div className="flex min-w-0 flex-1 flex-col">
      {/* The bar, as in HuggingChat on phones: a floating rounded bar with the sheet (the
          list), the title and New chat. The title opens the chat's menu. From lg it is a
          plain bar over the chat (the list and New chat are on the left). */}
      <div className="shrink-0 px-2.5 pt-[max(0.5rem,env(safe-area-inset-top))] lg:px-0 lg:pt-0">
        <div className="flex h-12 items-center gap-1 rounded-2xl border border-border bg-muted/50 px-1 lg:h-14 lg:rounded-none lg:border-0 lg:border-b lg:bg-transparent lg:px-4">
          <Button variant="ghost" size="icon" className="shrink-0 lg:hidden" aria-label={t('shell.openNavigation')} onClick={openNavigation}>
            <Menu />
          </Button>
          <div className="flex min-w-0 flex-1 items-center justify-center gap-2 lg:justify-start">
            {conv?.project_id && conv.project_name ? (
              <Link
                to={`/p/${conv.project_id}`}
                className="hidden shrink-0 items-center gap-1 rounded-md border border-border bg-muted/60 px-2 py-0.5 text-xs font-medium text-muted-foreground hover:text-foreground sm:inline-flex"
              >
                <FolderKanban className="size-3.5" />
                <span className="max-w-[10rem] truncate">{conv.project_name}</span>
              </Link>
            ) : null}
            {conv ? (
              <DropdownMenu>
                <DropdownMenuTrigger asChild>
                  <button
                    type="button"
                    className="flex h-9 min-w-0 items-center gap-1 rounded-lg px-2 font-display text-[0.95rem] font-semibold outline-none hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring lg:-ml-2"
                    aria-label={`${conv.title}: ${t('thread.options')}`}
                  >
                    <span className="truncate">{conv.title}</span>
                    <ChevronDown className="size-4 shrink-0 text-muted-foreground" aria-hidden />
                  </button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="center">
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
            ) : (
              <h1 className="truncate px-2 font-display text-[0.95rem] font-semibold">{t('thread.newChat')}</h1>
            )}
          </div>
          <Button asChild variant="ghost" size="icon" className="shrink-0 lg:hidden">
            <Link to="/?new=1" aria-label={t('nav.newChat')}>
              <SquarePen />
            </Link>
          </Button>
        </div>
        {files.length > 0 ? (
          <div className="flex items-center gap-1.5 overflow-x-auto border-b border-border/70 px-3 py-1.5 lg:px-4">
            {files.map((f) => (
              <button
                key={f.id}
                type="button"
                onClick={() => setActiveFileId((cur) => (cur === f.id ? null : f.id))}
                className={cn(
                  'inline-flex shrink-0 items-center gap-1.5 rounded-lg border px-2.5 py-1 text-xs font-medium transition-colors',
                  activeFileId === f.id
                    ? 'border-primary bg-primary/10 text-primary'
                    : 'border-border bg-muted/60 text-foreground hover:bg-muted',
                )}
              >
                {f.is_image ? (
                  <ImageIcon className="size-3.5 shrink-0 text-muted-foreground" aria-hidden />
                ) : (
                  <FileText className="size-3.5 shrink-0 text-muted-foreground" aria-hidden />
                )}
                <span className="max-w-[12rem] truncate">{f.name}</span>
                <span className="text-[0.68rem] text-muted-foreground">v{f.version}</span>
              </button>
            ))}
          </div>
        ) : null}
      </div>

      <div className="relative flex min-h-0 flex-1 flex-col">
        <div ref={scroller} onScroll={onScroll} className="min-h-0 flex-1 overflow-y-auto overscroll-contain">
          <div ref={content} className="mx-auto flex max-w-3xl flex-col gap-6 px-4 pt-6" style={{ paddingBottom: composerH + 16 }}>
            {loading ? <p className="text-center text-sm text-muted-foreground">{t('common.loading')}</p> : null}
            {!loading && messages.length === 0 && !draft ? (
              <div className="mt-[22vh] flex flex-col items-center gap-3 text-center">
                <Sparkles className="size-8 text-muted-foreground" aria-hidden />
                <p className="font-display text-2xl font-semibold md:text-3xl">{t('thread.emptyTitle')}</p>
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
                      tts={me.tts}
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
          style={{ bottom: composerH + 8 }}
          className={cn(
            'absolute left-1/2 z-10 size-10 -translate-x-1/2 rounded-full bg-background shadow-md transition-opacity',
            away ? 'opacity-100' : 'pointer-events-none opacity-0',
          )}
        >
          <ArrowDown />
        </Button>
        {/* The composer floats over the end of the messages, which fade out behind it
            (HuggingChat); the messages leave room for it at the bottom. */}
        <div
          ref={composerBox}
          className="pointer-events-none absolute inset-x-0 bottom-0 bg-gradient-to-t from-background from-60% to-transparent px-2.5 pb-[calc(0.75rem+env(safe-area-inset-bottom))] pt-5 md:px-4 md:pb-[max(0.75rem,env(safe-area-inset-bottom))]"
        >
          <div className="pointer-events-auto mx-auto max-w-3xl">
              <Composer
                generating={generating}
                onSend={(c) => void send(c)}
                onStop={stop}
                web={me.tools ? { on: web, toggle: toggleWeb } : undefined}
                stt={me.stt}
                files={
                  me.files
                    ? {
                        pending: pendingFiles,
                        onAdd: (added) => setPendingFiles((prev) => [...prev, ...added]),
                        onRemove: (idx) => setPendingFiles((prev) => prev.filter((_, i) => i !== idx)),
                      }
                    : undefined
                }
                controls={
                  <>
                    <ModelPicker value={model} options={modelOptions} onChange={(v) => void changeModel(v)} disabled={generating} />
                    {context ? (
                      <ContextMeter info={context} onCompact={!generating && messages.length >= 4 ? () => setCompactOpen(true) : undefined} />
                    ) : null}
                  </>
                }
              />
          </div>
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
      {activeFile ? (
        <FileDrawer
          file={activeFile}
          onClose={() => setActiveFileId(null)}
          onDelete={(fileId) => void removeFile(fileId)}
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

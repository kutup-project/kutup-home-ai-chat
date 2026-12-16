import { useEffect, useLayoutEffect, useRef, useState, type ClipboardEvent, type DragEvent, type KeyboardEvent } from 'react'
import { ArrowUp, FileText, Globe, Image as ImageIcon, Loader2, Mic, Paperclip, SlidersHorizontal, Square, X } from 'lucide-react'
import { toast } from 'sonner'
import { useTranslation } from 'react-i18next'
import { api } from '../api'
import { Button } from '../ui/components/button'
import { DropdownMenu, DropdownMenuContent, DropdownMenuLabel, DropdownMenuTrigger } from '../ui/components/dropdown-menu'
import { cn } from '../ui/lib/cn'

/**
 * The message box: one rounded card with the field, which grows with the
 * text, and under it a row with the tools on the left and, on the right, the
 * caller's controls (the model and the context meter) next to a round send
 * button, where Claude and ChatGPT put the model. Wide screens get a quiet
 * caveat under the card. While a reply streams the send button becomes Stop.
 *
 * Keys: with a keyboard, Enter sends and Shift+Enter starts a new line. On a
 * touch screen there is no Shift: Enter starts a new line and the button sends,
 * and the field does not take the focus on its own (that would open the
 * on-screen keyboard over the chat).
 *
 * Tools work as in Claude / Open WebUI: a tools button opens a menu of
 * switches. The button shows what is on (the globe for web search), so the
 * field never moves when a tool is switched.
 */
export function Composer({
  generating,
  onSend,
  onStop,
  web,
  files,
  stt,
  controls,
}: {
  generating: boolean
  onSend: (content: string) => void
  onStop: () => void
  /** Web search toggle; absent when the server has no web tools. */
  web?: { on: boolean; toggle: () => void }
  /** Pending file attachments; absent when file uploads are disabled on the server. */
  files?: {
    pending: File[]
    onAdd: (added: File[]) => void
    onRemove: (index: number) => void
  }
  /** Speech-to-text microphone button enabled when the server has stt_model configured. */
  stt?: boolean
  /** Next to the send button: the model picker, the context meter. */
  controls?: React.ReactNode
}) {
  const { t } = useTranslation()
  const [touch] = useState(isTouch)
  const [text, setText] = useState('')
  const [dragging, setDragging] = useState(false)
  const [recording, setRecording] = useState(false)
  const [transcribing, setTranscribing] = useState(false)
  const ref = useRef<HTMLTextAreaElement>(null)
  const fileInput = useRef<HTMLInputElement>(null)
  const recorderRef = useRef<MediaRecorder | null>(null)
  const chunksRef = useRef<BlobPart[]>([])
  const trimmed = text.trim()

  useEffect(() => {
    return () => {
      const r = recorderRef.current
      if (r && r.state !== 'inactive') {
        r.stop()
        r.stream.getTracks().forEach((tr) => tr.stop())
      }
    }
  }, [])

  const toggleRecord = async () => {
    if (recording) {
      recorderRef.current?.stop()
      return
    }
    if (!navigator.mediaDevices?.getUserMedia) {
      toast.error(t('voice.micDenied'))
      return
    }
    try {
      const stream = await navigator.mediaDevices.getUserMedia({ audio: true })
      const mimeType = MediaRecorder.isTypeSupported('audio/webm;codecs=opus')
        ? 'audio/webm;codecs=opus'
        : MediaRecorder.isTypeSupported('audio/webm')
          ? 'audio/webm'
          : ''
      const rec = mimeType ? new MediaRecorder(stream, { mimeType }) : new MediaRecorder(stream)
      chunksRef.current = []
      rec.ondataavailable = (ev) => {
        if (ev.data.size > 0) chunksRef.current.push(ev.data)
      }
      rec.onstop = async () => {
        setRecording(false)
        stream.getTracks().forEach((tr) => tr.stop())
        const blob = new Blob(chunksRef.current, { type: rec.mimeType || 'audio/webm' })
        chunksRef.current = []
        if (blob.size === 0) return
        setTranscribing(true)
        try {
          const ext = (rec.mimeType || '').includes('ogg') ? 'ogg' : (rec.mimeType || '').includes('mp4') ? 'm4a' : 'webm'
          const { text: spoken } = await api.transcribeAudio(blob, `voice.${ext}`)
          if (spoken) {
            setText((prev) => (prev.trim() ? `${prev.trimEnd()} ${spoken}` : spoken))
            ref.current?.focus()
          }
        } catch (e) {
          toast.error(e instanceof Error ? e.message : t('errors.failed'))
        } finally {
          setTranscribing(false)
        }
      }
      recorderRef.current = rec
      rec.start()
      setRecording(true)
    } catch {
      toast.error(t('voice.micDenied'))
    }
  }

  const onDragOver = (e: DragEvent<HTMLDivElement>) => {
    if (!files) return
    e.preventDefault()
    setDragging(true)
  }
  const onDragLeave = (e: DragEvent<HTMLDivElement>) => {
    if (!files) return
    if (e.currentTarget.contains(e.relatedTarget as Node | null)) return
    setDragging(false)
  }
  const onDrop = (e: DragEvent<HTMLDivElement>) => {
    if (!files) return
    e.preventDefault()
    setDragging(false)
    const dropped = Array.from(e.dataTransfer.files ?? [])
    if (dropped.length) files.onAdd(dropped)
  }
  const onPaste = (e: ClipboardEvent<HTMLTextAreaElement>) => {
    if (!files) return
    const pasted = Array.from(e.clipboardData.files ?? [])
    if (pasted.length) {
      e.preventDefault()
      files.onAdd(pasted)
    }
  }

  useLayoutEffect(() => {
    const el = ref.current
    if (!el) return
    el.style.height = 'auto'
    el.style.height = `${Math.min(el.scrollHeight, 240)}px`
  }, [text])

  const submit = () => {
    if (!trimmed || generating) return
    onSend(trimmed)
    setText('')
    // keep the on-screen keyboard closed after sending: the reply is what to read now
    if (touch) ref.current?.blur()
    else ref.current?.focus()
  }

  const onKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === 'Enter' && !e.shiftKey && !touch && !e.nativeEvent.isComposing) {
      e.preventDefault()
      submit()
    }
  }

  const tools = web ? (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button
          type="button"
          size="icon"
          variant="ghost"
          className={cn(
            'size-8 shrink-0 rounded-full',
            web.on ? 'bg-primary/10 text-primary hover:bg-primary/15' : 'text-muted-foreground hover:bg-background',
          )}
          aria-label={`${t('tools.menu')}: ${web.on ? t('tools.webOn') : t('tools.webOff')}`}
        >
          {web.on ? <Globe /> : <SlidersHorizontal />}
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent side="top" align="start" className="w-72">
        <DropdownMenuLabel className="text-xs font-semibold uppercase tracking-wide text-muted-foreground">
          {t('tools.menu')}
        </DropdownMenuLabel>
        <ToolSwitch
          icon={<Globe className="size-4" />}
          label={t('tools.webToggle')}
          description={t('tools.webDescription')}
          checked={web.on}
          onChange={web.toggle}
        />
      </DropdownMenuContent>
    </DropdownMenu>
  ) : null

  return (
    <div>
      <div
        onDragOver={onDragOver}
        onDragLeave={onDragLeave}
        onDrop={onDrop}
        className={cn(
          'rounded-[1.375rem] border border-border bg-muted shadow-sm transition-colors',
          'focus-within:border-foreground/20',
          dragging && 'border-primary ring-2 ring-primary/30',
        )}
      >
        {files && files.pending.length > 0 ? (
          <div className="flex flex-wrap gap-1.5 px-3 pt-2.5">
            {files.pending.map((f, idx) => {
              const isImg = f.type.startsWith('image/')
              return (
                <span
                  key={`${f.name}-${f.size}-${idx}`}
                  className="inline-flex max-w-[14rem] items-center gap-1.5 rounded-lg border border-border bg-background px-2 py-1 text-xs"
                >
                  {isImg ? (
                    <ImageIcon className="size-3.5 shrink-0 text-muted-foreground" aria-hidden />
                  ) : (
                    <FileText className="size-3.5 shrink-0 text-muted-foreground" aria-hidden />
                  )}
                  <span className="truncate font-medium">{f.name}</span>
                  <span className="shrink-0 text-muted-foreground">{formatBytes(f.size)}</span>
                  <button
                    type="button"
                    onClick={() => files.onRemove(idx)}
                    aria-label={t('files.remove')}
                    className="rounded p-0.5 text-muted-foreground hover:bg-muted hover:text-foreground"
                  >
                    <X className="size-3" />
                  </button>
                </span>
              )
            })}
          </div>
        ) : null}
        <label className="block">
          <span className="sr-only">{t('composer.label')}</span>
          <textarea
            ref={ref}
            rows={1}
            value={text}
            placeholder={web?.on ? t('composer.placeholderWeb') : t('composer.placeholder')}
            onChange={(e) => setText(e.target.value)}
            onKeyDown={onKeyDown}
            onPaste={onPaste}
            autoFocus={!touch}
            enterKeyHint={touch ? 'enter' : 'send'}
            className={cn(
              'block max-h-60 min-h-11 w-full resize-none bg-transparent px-4 pb-1 pt-3',
              'text-base leading-6 placeholder:text-muted-foreground focus:outline-none md:text-sm md:leading-6',
            )}
          />
        </label>
        <div className="flex h-11 items-center gap-0.5 px-1.5 pb-1.5">
          {files ? (
            <>
              <input
                ref={fileInput}
                type="file"
                multiple
                className="hidden"
                onChange={(e) => {
                  const list = Array.from(e.target.files ?? [])
                  if (list.length) files.onAdd(list)
                  e.target.value = ''
                }}
              />
              <Button
                type="button"
                size="icon"
                variant="ghost"
                disabled={generating}
                className="size-8 shrink-0 rounded-full text-muted-foreground hover:bg-background"
                onClick={() => fileInput.current?.click()}
                aria-label={t('files.attach')}
                title={t('files.attach')}
              >
                <Paperclip className="size-4" />
              </Button>
            </>
          ) : null}
          {tools}
          <div className="flex min-w-0 flex-1 items-center justify-end gap-0.5 pl-1">{controls}</div>
          {stt ? (
            <Button
              type="button"
              size="icon"
              variant="ghost"
              disabled={generating || transcribing}
              onClick={() => void toggleRecord()}
              className={cn(
                'size-8 shrink-0 rounded-full',
                recording
                  ? 'animate-pulse bg-destructive/15 text-destructive hover:bg-destructive/20'
                  : 'text-muted-foreground hover:bg-background',
              )}
              aria-label={transcribing ? t('voice.transcribing') : recording ? t('voice.stopRecording') : t('voice.record')}
              title={transcribing ? t('voice.transcribing') : recording ? t('voice.stopRecording') : t('voice.record')}
            >
              {transcribing ? (
                <Loader2 className="size-4 animate-spin" />
              ) : recording ? (
                <Square className="size-3.5 fill-current" />
              ) : (
                <Mic className="size-4" />
              )}
            </Button>
          ) : null}
          {generating ? (
            <Button
              type="button"
              size="icon"
              variant="outline"
              className="size-8 shrink-0 rounded-full"
              onClick={onStop}
              aria-label={t('composer.stop')}
            >
              <Square className="size-3.5 fill-current" />
            </Button>
          ) : (
            <Button
              type="button"
              size="icon"
              className="size-8 shrink-0 rounded-full bg-foreground text-background hover:bg-foreground/85 disabled:bg-foreground/25 disabled:opacity-100"
              onClick={submit}
              disabled={!trimmed}
              aria-label={t('composer.send')}
            >
              <ArrowUp />
            </Button>
          )}
        </div>
      </div>
      <p className="mt-1.5 hidden truncate px-1 text-center text-xs text-muted-foreground md:block">{t('composer.caveat')}</p>
    </div>
  )
}

/** A touch screen without a mouse: phones and tablets (no Shift key, an on-screen keyboard). */
function isTouch(): boolean {
  return typeof window !== 'undefined' && window.matchMedia?.('(hover: none) and (pointer: coarse)').matches === true
}

function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`
  return `${(n / (1024 * 1024)).toFixed(1)} MB`
}

/** One row in the tools menu: icon, label, description and an on/off switch. */
function ToolSwitch({
  icon,
  label,
  description,
  checked,
  onChange,
}: {
  icon: React.ReactNode
  label: string
  description: string
  checked: boolean
  onChange: () => void
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      onClick={onChange}
      className="flex w-full items-start gap-3 rounded-sm px-2 py-2 text-left outline-none hover:bg-accent focus-visible:bg-accent"
    >
      <span className="mt-0.5 text-muted-foreground">{icon}</span>
      <span className="min-w-0 flex-1">
        <span className="block text-sm font-medium">{label}</span>
        <span className="block text-xs text-muted-foreground">{description}</span>
      </span>
      <span
        aria-hidden
        className={cn(
          'mt-0.5 inline-flex h-5 w-9 shrink-0 items-center rounded-full p-0.5 transition-colors',
          checked ? 'bg-primary' : 'bg-input',
        )}
      >
        <span
          className={cn(
            'size-4 rounded-full bg-background shadow-sm transition-transform motion-reduce:transition-none',
            checked && 'translate-x-4',
          )}
        />
      </span>
    </button>
  )
}

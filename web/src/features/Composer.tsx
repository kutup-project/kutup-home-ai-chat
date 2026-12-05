import { useLayoutEffect, useRef, useState, type KeyboardEvent } from 'react'
import { ArrowUp, Globe, SlidersHorizontal, Square } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { Button } from '../ui/components/button'
import { DropdownMenu, DropdownMenuContent, DropdownMenuLabel, DropdownMenuTrigger } from '../ui/components/dropdown-menu'
import { cn } from '../ui/lib/cn'

/**
 * The message box, as in HuggingChat: one rounded card with the field, which
 * grows with the text, the tools and a round send button; under the card a
 * quiet line with the caller's controls (the model and the context meter) and
 * a caveat on wide screens. That line lifts the card off the screen's bottom
 * edge; on a touch screen it steps aside while the field has the focus (the
 * on-screen keyboard is up), so the card sits right on the keyboard. While a
 * reply streams the send button becomes Stop.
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
  controls,
}: {
  generating: boolean
  onSend: (content: string) => void
  onStop: () => void
  /** Web search toggle; absent when the server has no web tools. */
  web?: { on: boolean; toggle: () => void }
  /** The line under the card: the model picker, the context meter. */
  controls?: React.ReactNode
}) {
  const { t } = useTranslation()
  const [touch] = useState(isTouch)
  const [text, setText] = useState('')
  const [focused, setFocused] = useState(false)
  const ref = useRef<HTMLTextAreaElement>(null)
  const trimmed = text.trim()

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
        className={cn(
          'rounded-[1.375rem] border border-border bg-muted shadow-sm transition-colors',
          'focus-within:border-foreground/20',
        )}
      >
        <label className="block">
          <span className="sr-only">{t('composer.label')}</span>
          <textarea
            ref={ref}
            rows={1}
            value={text}
            placeholder={web?.on ? t('composer.placeholderWeb') : t('composer.placeholder')}
            onChange={(e) => setText(e.target.value)}
            onKeyDown={onKeyDown}
            onFocus={() => setFocused(true)}
            onBlur={() => setFocused(false)}
            autoFocus={!touch}
            enterKeyHint={touch ? 'enter' : 'send'}
            className={cn(
              'block max-h-60 min-h-11 w-full resize-none bg-transparent px-4 pb-1 pt-3',
              'text-base leading-6 placeholder:text-muted-foreground focus:outline-none md:text-sm md:leading-6',
            )}
          />
        </label>
        <div className="flex h-11 items-center gap-0.5 px-1.5 pb-1.5">
          {tools}
          <div className="flex-1" />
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
      <div
        className={cn(
          'mt-1 flex h-7 min-w-0 items-center gap-0.5 px-1 text-xs text-muted-foreground',
          touch && focused && 'hidden',
        )}
      >
        {controls}
        <span className="ml-auto hidden truncate pl-3 md:inline">{t('composer.caveat')}</span>
      </div>
    </div>
  )
}

/** A touch screen without a mouse: phones and tablets (no Shift key, an on-screen keyboard). */
function isTouch(): boolean {
  return typeof window !== 'undefined' && window.matchMedia?.('(hover: none) and (pointer: coarse)').matches === true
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

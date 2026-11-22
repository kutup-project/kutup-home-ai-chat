import { useLayoutEffect, useRef, useState, type KeyboardEvent } from 'react'
import { Globe, SendHorizontal, SlidersHorizontal, Square } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { Button } from '../ui/components/button'
import { Tooltip } from '../ui/components/tooltip'
import { DropdownMenu, DropdownMenuContent, DropdownMenuLabel, DropdownMenuTrigger } from '../ui/components/dropdown-menu'
import { cn } from '../ui/lib/cn'

/**
 * The message box, in Kutup Chat's shape: a rounded field that grows with the
 * text and a round send button. Enter sends, Shift+Enter starts a new line.
 * While a reply streams the button becomes Stop.
 *
 * Tools work as in Claude / Open WebUI: a tools button opens a menu of
 * switches, and every tool that is on shows as an icon chip above the field
 * (clicking it turns the tool off).
 */
export function Composer({
  generating,
  onSend,
  onStop,
  web,
}: {
  generating: boolean
  onSend: (content: string) => void
  onStop: () => void
  /** Web search toggle; absent when the server has no web tools. */
  web?: { on: boolean; toggle: () => void }
}) {
  const { t } = useTranslation()
  const [text, setText] = useState('')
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
    ref.current?.focus()
  }

  const onKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
      e.preventDefault()
      submit()
    }
  }

  return (
    <div className="space-y-2">
      {web?.on ? (
        <div className="flex flex-wrap gap-1.5 pl-12">
          <Tooltip label={t('tools.webTurnOff')}>
            <button
              type="button"
              onClick={web.toggle}
              aria-label={t('tools.webTurnOff')}
              className="inline-flex size-7 items-center justify-center rounded-full border border-primary/40 bg-accent text-primary hover:bg-primary/10 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
            >
              <Globe className="size-4" aria-hidden />
            </button>
          </Tooltip>
        </div>
      ) : null}

      <div className="flex items-end gap-1.5">
        {web ? (
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <Button
                type="button"
                size="icon"
                variant="ghost"
                className={cn('size-10 shrink-0 rounded-full', web.on ? 'text-primary' : 'text-muted-foreground')}
                aria-label={t('tools.menu')}
              >
                <SlidersHorizontal />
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
        ) : null}
        <label className="min-w-0 flex-1">
          <span className="sr-only">{t('composer.label')}</span>
          <textarea
            ref={ref}
            rows={1}
            value={text}
            placeholder={web?.on ? t('composer.placeholderWeb') : t('composer.placeholder')}
            onChange={(e) => setText(e.target.value)}
            onKeyDown={onKeyDown}
            autoFocus
            className={cn(
              'block max-h-60 min-h-10 w-full resize-none rounded-[1.25rem] border border-input bg-background px-4 py-2.5',
              'text-base leading-5 placeholder:text-muted-foreground md:text-sm',
              'focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring',
            )}
          />
        </label>
        {generating ? (
          <Button
            type="button"
            size="icon"
            variant="outline"
            className="size-10 shrink-0 rounded-full"
            onClick={onStop}
            aria-label={t('composer.stop')}
          >
            <Square className="fill-current" />
          </Button>
        ) : (
          <Button
            type="button"
            size="icon"
            className="size-10 shrink-0 rounded-full"
            onClick={submit}
            disabled={!trimmed}
            aria-label={t('composer.send')}
          >
            <SendHorizontal />
          </Button>
        )}
      </div>
    </div>
  )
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

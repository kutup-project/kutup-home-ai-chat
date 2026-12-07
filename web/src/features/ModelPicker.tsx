import * as DialogPrimitive from '@radix-ui/react-dialog'
import { Check, ChevronDown } from 'lucide-react'
import { useState, useSyncExternalStore } from 'react'
import { useTranslation } from 'react-i18next'
import { Popover, PopoverContent, PopoverTrigger } from '../ui/components/popover'
import { cn } from '../ui/lib/cn'

/**
 * The model switch in the composer.
 *
 * On a phone a dropdown anchored to a small trigger above the keyboard is a
 * poor target: its rows are small and it covers what you were typing. There
 * the list opens as a sheet from the bottom edge, with full-width rows and
 * room for the thumb. From `md` it is a panel above the trigger.
 */
export function ModelPicker({
  value,
  options,
  onChange,
  disabled,
}: {
  value: string
  options: string[]
  onChange: (model: string) => void
  disabled?: boolean
}) {
  const { t } = useTranslation()
  const [open, setOpen] = useState(false)
  const wide = useMediaQuery('(min-width: 768px)')

  const pick = (m: string) => {
    setOpen(false)
    if (m !== value) onChange(m)
  }

  const trigger = (
    <button
      type="button"
      disabled={disabled}
      aria-label={t('thread.model')}
      className={cn(
        'inline-flex h-7 min-w-0 items-center gap-1 rounded-md px-1.5 font-mono text-xs text-muted-foreground transition-colors',
        'hover:bg-background hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring',
        'disabled:cursor-not-allowed disabled:opacity-50',
        open && 'bg-background text-foreground',
      )}
    >
      <span className="truncate">{value}</span>
      <ChevronDown className="size-3.5 shrink-0" />
    </button>
  )

  if (wide) {
    return (
      <Popover open={open} onOpenChange={setOpen}>
        <PopoverTrigger asChild>{trigger}</PopoverTrigger>
        <PopoverContent side="top" align="end" className="w-72 p-1.5">
          <p className="px-2.5 pb-1.5 pt-1 text-xs font-medium text-muted-foreground">{t('thread.model')}</p>
          <ModelList value={value} options={options} onPick={pick} />
        </PopoverContent>
      </Popover>
    )
  }

  return (
    <DialogPrimitive.Root open={open} onOpenChange={setOpen}>
      <DialogPrimitive.Trigger asChild>{trigger}</DialogPrimitive.Trigger>
      <DialogPrimitive.Portal>
        <DialogPrimitive.Overlay className="sheet-overlay fixed inset-0 z-50 bg-foreground/40" />
        <DialogPrimitive.Content
          aria-describedby={undefined}
          className={cn(
            'sheet-bottom fixed inset-x-0 bottom-0 z-50 max-h-[80dvh] overflow-y-auto rounded-t-2xl border-t border-border',
            'bg-popover px-2 pb-[calc(0.75rem+env(safe-area-inset-bottom))] pt-2 text-popover-foreground shadow-lg focus:outline-none',
          )}
        >
          <div aria-hidden className="mx-auto mb-2 h-1 w-10 rounded-full bg-muted-foreground/30" />
          <DialogPrimitive.Title className="px-3 pb-2 text-sm font-semibold">{t('thread.model')}</DialogPrimitive.Title>
          <ModelList value={value} options={options} onPick={pick} large />
        </DialogPrimitive.Content>
      </DialogPrimitive.Portal>
    </DialogPrimitive.Root>
  )
}

function ModelList({
  value,
  options,
  onPick,
  large,
}: {
  value: string
  options: string[]
  onPick: (model: string) => void
  large?: boolean
}) {
  const { t } = useTranslation()
  return (
    <div role="radiogroup" aria-label={t('thread.model')} className="flex flex-col gap-0.5">
      {options.map((m) => {
        const on = m === value
        return (
          <button
            key={m}
            type="button"
            role="radio"
            aria-checked={on}
            onClick={() => onPick(m)}
            className={cn(
              'flex w-full items-center gap-3 rounded-lg text-left font-mono transition-colors',
              'hover:bg-muted focus-visible:bg-muted focus-visible:outline-none',
              large ? 'h-12 px-3 text-sm' : 'h-9 px-2.5 text-xs',
              on && 'bg-muted font-medium',
            )}
          >
            <span className="min-w-0 flex-1 truncate">{m}</span>
            <Check className={cn('size-4 shrink-0', on ? 'opacity-100' : 'opacity-0')} />
          </button>
        )
      })}
    </div>
  )
}

function useMediaQuery(query: string): boolean {
  return useSyncExternalStore(
    (notify) => {
      const list = window.matchMedia(query)
      list.addEventListener('change', notify)
      return () => list.removeEventListener('change', notify)
    },
    () => window.matchMedia(query).matches,
    () => false,
  )
}

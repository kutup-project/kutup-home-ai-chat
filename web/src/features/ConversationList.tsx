import { useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { locale } from '../i18n'
import { Link, useNavigate, useSearchParams } from 'react-router-dom'
import { MessageSquareDashed, MoreHorizontal, Pencil, Trash2 } from 'lucide-react'
import { useConversations } from '../App'
import { useShellNav } from '../ui/components/app-shell'
import { MessageResults, useMessageSearch } from './MessageSearch'
import type { Conversation } from '../types'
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
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '../ui/components/dropdown-menu'
import { Input } from '../ui/components/input'
import { cn } from '../ui/lib/cn'
import { toast } from 'sonner'

const DAY = 86_400

/** Message key of the date group a chat falls in. */
function groupOf(ts: number): string {
  const startOfToday = new Date().setHours(0, 0, 0, 0) / 1000
  if (ts >= startOfToday) return 'list.today'
  if (ts >= startOfToday - DAY) return 'list.yesterday'
  if (ts >= startOfToday - 7 * DAY) return 'list.week'
  if (ts >= startOfToday - 30 * DAY) return 'list.month'
  return 'list.older'
}

/** Time in the row: hh:mm today, the weekday this week, the date before that. */
function rowTime(ts: number): string {
  const d = new Date(ts * 1000)
  const startOfToday = new Date().setHours(0, 0, 0, 0) / 1000
  if (ts >= startOfToday) return d.toLocaleTimeString(locale(), { hour: '2-digit', minute: '2-digit' })
  if (ts >= startOfToday - 6 * DAY) return d.toLocaleDateString(locale(), { weekday: 'short' })
  return d.toLocaleDateString(locale(), { day: 'numeric', month: 'short' })
}

export function ConversationList({ selectedId }: { selectedId: string | null }) {
  const { t } = useTranslation()
  const { items, loaded } = useConversations()
  const [params] = useSearchParams()
  const q = (params.get('q') ?? '').trim().toLowerCase()
  const rawQ = params.get('q') ?? ''
  const hits = useMessageSearch(rawQ)

  const groups = useMemo(() => {
    const out: [string, Conversation[]][] = []
    for (const c of items) {
      if (q && !c.title.toLowerCase().includes(q)) continue
      const g = groupOf(c.updated_at)
      const last = out[out.length - 1]
      if (last && last[0] === g) last[1].push(c)
      else out.push([g, [c]])
    }
    return out
  }, [items, q])

  if (loaded && groups.length === 0 && rawQ.trim().length < 2) {
    return (
      <div className="flex flex-col items-center gap-3 px-8 pt-24 text-center text-sm text-muted-foreground">
        <MessageSquareDashed className="size-8" aria-hidden />
        <p>{q ? t('list.noMatch') : t('list.empty')}</p>
      </div>
    )
  }

  return (
    <div className="px-2 py-2">
      {q && groups.length === 0 ? <p className="px-3 pb-1 pt-2 text-sm text-muted-foreground">{t('list.noMatch')}</p> : null}
      {groups.map(([name, rows]) => (
        <section key={name} className="mb-2">
          <h2 className="px-3 pb-1 pt-2 text-xs font-semibold uppercase tracking-wide text-muted-foreground">
            {t(name)}
          </h2>
          <ul className="space-y-0.5" aria-label={t(name)}>
            {rows.map((c) => (
              <ConversationRow key={c.id} conversation={c} selected={c.id === selectedId} />
            ))}
          </ul>
        </section>
      ))}
      <MessageResults hits={hits} q={rawQ} />
    </div>
  )
}

function ConversationRow({ conversation: c, selected }: { conversation: Conversation; selected: boolean }) {
  const { t } = useTranslation()
  const { remove, rename } = useConversations()
  const navigate = useNavigate()
  const { closeNavigation } = useShellNav()
  const [menuOpen, setMenuOpen] = useState(false)
  const [renaming, setRenaming] = useState(false)
  const [confirming, setConfirming] = useState(false)
  const [title, setTitle] = useState(c.title)

  const doRename = async () => {
    const next = title.trim()
    if (!next) return
    try {
      await rename(c.id, next)
      setRenaming(false)
    } catch (e) {
      toast.error(e instanceof Error ? e.message : t('list.renameFailed'))
    }
  }

  const doDelete = async () => {
    try {
      await remove(c.id)
      setConfirming(false)
      if (selected) navigate('/', { replace: true })
    } catch (e) {
      toast.error(e instanceof Error ? e.message : t('list.deleteFailed'))
    }
  }

  return (
    <li className="group/row relative">
      <Link
        to={`/c/${c.id}`}
        onClick={closeNavigation}
        aria-current={selected ? 'page' : undefined}
        className={cn(
          'flex h-[4.5rem] items-center gap-3 rounded-[10px] px-3 outline-none transition-colors',
          'hover:bg-muted focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring',
          selected && 'bg-accent hover:bg-accent',
        )}
      >
        <span className="min-w-0 flex-1">
          <span className="flex items-baseline gap-1.5">
            <span className="min-w-0 flex-1 truncate text-sm font-semibold text-foreground">{c.title}</span>
            <span
              className={cn(
                'shrink-0 text-xs text-muted-foreground group-focus-within/row:invisible group-hover/row:invisible',
                '[@media(hover:none)]:visible',
                menuOpen && '[@media(hover:hover)]:invisible',
              )}
            >
              {rowTime(c.updated_at)}
            </span>
          </span>
          <span className="mt-0.5 block truncate font-mono text-xs text-muted-foreground [@media(hover:none)]:pr-9">{c.model}</span>
        </span>
      </Link>

      <DropdownMenu open={menuOpen} onOpenChange={setMenuOpen}>
        <DropdownMenuTrigger asChild>
          <Button
            variant="ghost"
            size="icon"
            aria-label={t('list.actions', { title: c.title })}
            className={cn(
              'absolute right-2 top-2 size-8 opacity-0 group-focus-within/row:opacity-100 group-hover/row:opacity-100',
              menuOpen && 'opacity-100',
              // touch screens have no hover: always shown, on the second line so the time stays readable
              '[@media(hover:none)]:bottom-2 [@media(hover:none)]:top-auto [@media(hover:none)]:opacity-100',
            )}
          >
            <MoreHorizontal />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end">
          <DropdownMenuItem
            onSelect={() => {
              setTitle(c.title)
              setRenaming(true)
            }}
          >
            <Pencil />
            {t('list.rename')}
          </DropdownMenuItem>
          <DropdownMenuSeparator />
          <DropdownMenuItem className="text-destructive focus:text-destructive" onSelect={() => setConfirming(true)}>
            <Trash2 />
            {t('common.delete')}
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>

      <Dialog open={renaming} onOpenChange={setRenaming}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>{t('list.renameTitle')}</DialogTitle>
            <DialogDescription>{t('list.renameDescription')}</DialogDescription>
          </DialogHeader>
          <form
            onSubmit={(e) => {
              e.preventDefault()
              void doRename()
            }}
          >
            <Input value={title} onChange={(e) => setTitle(e.target.value)} aria-label={t('list.titleLabel')} autoFocus maxLength={200} />
            <DialogFooter className="mt-4">
              <Button type="button" variant="outline" onClick={() => setRenaming(false)}>
                {t('common.cancel')}
              </Button>
              <Button type="submit" disabled={!title.trim()}>
                {t('common.save')}
              </Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>

      <Dialog open={confirming} onOpenChange={setConfirming}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>{t('list.deleteTitle')}</DialogTitle>
            <DialogDescription>{t('list.deleteDescription', { title: c.title })}</DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button variant="outline" onClick={() => setConfirming(false)}>
              {t('common.cancel')}
            </Button>
            <Button variant="destructive" onClick={() => void doDelete()}>
              {t('common.delete')}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </li>
  )
}

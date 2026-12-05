import { Fragment, useEffect, useState } from 'react'
import { useShellNav } from '../ui/components/app-shell'
import { Link } from 'react-router-dom'
import { Bot, User } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { api } from '../api'
import { locale } from '../i18n'
import type { SearchHit } from '../types'
import { cn } from '../ui/lib/cn'

const MARK_START = '\u0002'
const MARK_END = '\u0003'

/** Full-text results for the header search, debounced; null while typing / loading. */
export function useMessageSearch(q: string): SearchHit[] | null {
  const [hits, setHits] = useState<SearchHit[] | null>([])
  useEffect(() => {
    const query = q.trim()
    if (query.length < 2) {
      setHits([])
      return
    }
    setHits(null)
    let alive = true
    const timer = setTimeout(() => {
      api.search(query).then(
        (h) => alive && setHits(h),
        () => alive && setHits([]),
      )
    }, 250)
    return () => {
      alive = false
      clearTimeout(timer)
    }
  }, [q])
  return hits
}

/** Snippet text with the matched words highlighted (rendered as text, never as HTML). */
function Snippet({ text }: { text: string }) {
  const parts: { text: string; hit: boolean }[] = []
  let rest = text
  while (rest.length) {
    const s = rest.indexOf(MARK_START)
    if (s < 0) {
      parts.push({ text: rest, hit: false })
      break
    }
    if (s > 0) parts.push({ text: rest.slice(0, s), hit: false })
    const e = rest.indexOf(MARK_END, s)
    const end = e < 0 ? rest.length : e
    parts.push({ text: rest.slice(s + 1, end), hit: true })
    rest = e < 0 ? '' : rest.slice(e + 1)
  }
  return (
    <>
      {parts.map((p, i) =>
        p.hit ? (
          <mark key={i} className="rounded-sm bg-status-warn/30 px-0.5 text-foreground">
            {p.text}
          </mark>
        ) : (
          <Fragment key={i}>{p.text}</Fragment>
        ),
      )}
    </>
  )
}

export function MessageResults({ hits, q }: { hits: SearchHit[] | null; q: string }) {
  const { closeNavigation } = useShellNav()
  const { t } = useTranslation()
  if (q.trim().length < 2) return null
  return (
    <section className="mb-2" aria-label={t('search.messages')}>
      <h2 className="px-3 pb-1 pt-2 text-xs font-semibold uppercase tracking-wide text-muted-foreground">{t('search.messages')}</h2>
      {hits === null ? (
        <p className="px-3 py-2 text-sm text-muted-foreground">{t('search.searching')}</p>
      ) : hits.length === 0 ? (
        <p className="px-3 py-2 text-sm text-muted-foreground">{t('search.none')}</p>
      ) : (
        <ul className="space-y-0.5">
          {hits.map((h) => (
            <li key={h.message_id}>
              <Link
                to={`/c/${h.conversation_id}?m=${h.message_id}`}
                onClick={closeNavigation}
                className={cn(
                  'block rounded-[10px] px-3 py-2 outline-none transition-colors',
                  'hover:bg-muted focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring',
                )}
              >
                <span className="flex items-baseline gap-1.5">
                  {h.role === 'user' ? (
                    <User className="size-3.5 shrink-0 self-center text-muted-foreground" aria-label={t('search.you')} />
                  ) : (
                    <Bot className="size-3.5 shrink-0 self-center text-muted-foreground" aria-label={t('search.assistant')} />
                  )}
                  <span className="min-w-0 flex-1 truncate text-sm font-semibold">{h.title}</span>
                  <span className="shrink-0 text-xs text-muted-foreground">
                    {new Date(h.created_at * 1000).toLocaleDateString(locale(), { day: 'numeric', month: 'short' })}
                  </span>
                </span>
                <span className="mt-0.5 line-clamp-2 text-xs text-muted-foreground">
                  <Snippet text={h.snippet} />
                </span>
              </Link>
            </li>
          ))}
        </ul>
      )}
    </section>
  )
}

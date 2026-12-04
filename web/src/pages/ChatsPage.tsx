import { SquarePen } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { Link, useParams, useSearchParams } from 'react-router-dom'
import { ConversationList } from '../features/ConversationList'
import { ConversationView } from '../features/ConversationView'
import { cn } from '../ui/lib/cn'

/**
 * Signal-style panes, as in Kutup Chat: the list on the left, the open chat on
 * the right, side by side from `lg` (a tablet in portrait is too narrow for the
 * sidebar, the list and a readable chat). Below that one pane shows at a time;
 * on phones the open chat takes the whole screen with its own bar (the shell
 * hides its header then). "/" is the list plus a new chat on wide screens.
 *
 * Heights use the dynamic viewport (dvh), so the composer stays above a
 * phone's on-screen keyboard and browser bars.
 */
export function ChatsPage() {
  const { t } = useTranslation()
  const { id } = useParams()
  const [params] = useSearchParams()
  const conversationId = id ?? null
  const composing = params.get('new') === '1'
  const threadOpen = conversationId !== null || composing

  return (
    <div
      className={cn(
        'flex min-h-0 md:h-[calc(100dvh-3.5rem)]',
        threadOpen ? 'h-dvh' : 'h-[calc(100dvh-3.5rem)]',
      )}
    >
      <section
        aria-label={t('list.label')}
        className={cn(
          'relative flex w-full min-w-0 flex-col border-border lg:w-80 lg:shrink-0 lg:border-r',
          threadOpen && 'hidden lg:flex',
        )}
      >
        <div className="min-h-0 flex-1 overflow-y-auto pb-24 lg:pb-0">
          <ConversationList selectedId={conversationId} />
        </div>
        {/* Without the list beside a chat (phones, tablets): New chat sits where the thumb is. */}
        <Link
          to="/?new=1"
          aria-label={t('nav.newChat')}
          className={cn(
            'absolute bottom-[max(1.25rem,env(safe-area-inset-bottom))] right-5 inline-flex size-14 items-center justify-center rounded-2xl',
            'bg-primary text-primary-foreground shadow-lg transition-colors hover:bg-primary/90 lg:hidden',
            'focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 focus-visible:ring-offset-background',
          )}
        >
          <SquarePen className="size-6" aria-hidden />
        </Link>
      </section>

      <section className={cn('flex min-w-0 flex-1 flex-col', !threadOpen && 'hidden lg:flex')}>
        {/* "/" on a wide screen: the list and a fresh chat side by side */}
        <ConversationView key={conversationId ?? 'new'} conversationId={conversationId} />
      </section>
    </div>
  )
}

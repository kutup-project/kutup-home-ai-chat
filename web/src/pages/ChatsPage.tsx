import { useTranslation } from 'react-i18next'
import { useParams, useSearchParams } from 'react-router-dom'
import { ConversationList } from '../features/ConversationList'
import { ConversationView } from '../features/ConversationView'
import { cn } from '../ui/lib/cn'

/**
 * Signal-style panes, as in Kutup Chat: the list on the left, the open chat on
 * the right. On phones one pane shows at a time; "/" is the list plus a new
 * chat on wider screens.
 */
export function ChatsPage() {
  const { t } = useTranslation()
  const { id } = useParams()
  const [params] = useSearchParams()
  const conversationId = id ?? null
  const composing = params.get('new') === '1'
  const threadOpen = conversationId !== null || composing

  return (
    <div className="flex h-[calc(100svh-3.5rem)] min-h-0">
      <section
        aria-label={t('list.label')}
        className={cn(
          'flex w-full min-w-0 flex-col border-r border-border md:w-80 md:shrink-0',
          threadOpen && 'hidden md:flex',
        )}
      >
        <div className="min-h-0 flex-1 overflow-y-auto">
          <ConversationList selectedId={conversationId} />
        </div>
      </section>

      <section className={cn('flex min-w-0 flex-1 flex-col', !threadOpen && 'hidden md:flex')}>
        {/* "/" on a wide screen: the list and a fresh chat side by side */}
        <ConversationView key={conversationId ?? 'new'} conversationId={conversationId} />
      </section>
    </div>
  )
}

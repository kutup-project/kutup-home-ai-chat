import { useTranslation } from 'react-i18next'
import { useParams } from 'react-router-dom'
import { ConversationList } from '../features/ConversationList'
import { ConversationView } from '../features/ConversationView'

/**
 * From `lg`: the list on the left and the open chat on the right, side by side
 * ("/" is the list and a new chat). Below `lg` (phones, tablets) the screen is
 * always a chat with its own floating bar; the list is in the navigation sheet,
 * opened from that bar. The shell hides its header there.
 *
 * Heights use the dynamic viewport (dvh), so the composer stays above a
 * phone's on-screen keyboard and browser bars.
 */
export function ChatsPage() {
  const { t } = useTranslation()
  const { id } = useParams()
  const conversationId = id ?? null

  return (
    <div className="flex h-dvh min-h-0 lg:h-[calc(100dvh-3.5rem)]">
      <section
        aria-label={t('list.label')}
        className="hidden w-80 min-w-0 shrink-0 flex-col border-r border-border lg:flex"
      >
        <div className="min-h-0 flex-1 overflow-y-auto">
          <ConversationList selectedId={conversationId} />
        </div>
      </section>

      <section className="flex min-w-0 flex-1 flex-col">
        <ConversationView key={conversationId ?? 'new'} conversationId={conversationId} />
      </section>
    </div>
  )
}

import { createContext, useCallback, useContext, useEffect, useMemo, useState } from 'react'
import { Navigate, Route, Routes, useMatch, useNavigate, useSearchParams } from 'react-router-dom'
import { Inbox, MessageSquare, Search, Settings, SquarePen, Users } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { api } from './api'
import { FeedbackButton } from './features/Feedback'
import { QuotaMeter, UsageProvider } from './features/Usage'
import { FeedbackPage } from './pages/FeedbackPage'
import { ChatsPage } from './pages/ChatsPage'
import { LoginPage } from './pages/LoginPage'
import { SettingsPage } from './pages/SettingsPage'
import { UsersPage } from './pages/UsersPage'
import type { Conversation, Me } from './types'
import { AppShell, SidebarNavLink } from './ui/components/app-shell'
import { AppSwitcher } from './ui/components/app-switcher'
import { Button } from './ui/components/button'
import { Input } from './ui/components/input'
import { LoadingPanel } from './ui/components/states'
import { UserMenu } from './ui/components/user-menu'
import { useAppList } from './ui/lib/use-app-list'

export function App() {
  const [me, setMe] = useState<Me | null | undefined>(undefined)
  const loadMe = useCallback(() => {
    api.me().then(setMe, () => setMe(null))
  }, [])
  useEffect(loadMe, [loadMe])

  if (me === undefined) return <LoadingPanel label="…" />
  if (me === null) return <LoginPage onSignedIn={loadMe} />
  return (
    <SessionContext.Provider value={me}>
      <UsageProvider>
        <ChatShell onSignedOut={() => setMe(null)} />
      </UsageProvider>
    </SessionContext.Provider>
  )
}

const SessionContext = createContext<Me | null>(null)

export function useSession(): Me {
  const me = useContext(SessionContext)
  if (!me) throw new Error('useSession outside a signed-in shell')
  return me
}

/** The conversation list, shared by the list pane and the thread (titles, ordering). */
interface Conversations {
  items: Conversation[]
  loaded: boolean
  upsert: (c: Conversation) => void
  remove: (id: string) => Promise<void>
  rename: (id: string, title: string) => Promise<void>
}

const ConversationsContext = createContext<Conversations | null>(null)

export function useConversations(): Conversations {
  const c = useContext(ConversationsContext)
  if (!c) throw new Error('useConversations outside the shell')
  return c
}

/** Chat in the Kutup frame: sidebar (New chat, Chats, Users, Settings), header (search, account menu). */
function ChatShell({ onSignedOut }: { onSignedOut: () => void }) {
  const me = useSession()
  const { t } = useTranslation()
  const navigate = useNavigate()
  const [items, setItems] = useState<Conversation[]>([])
  const [loaded, setLoaded] = useState(false)

  useEffect(() => {
    api
      .conversations()
      .then(setItems)
      .catch(() => {})
      .finally(() => setLoaded(true))
  }, [])

  const upsert = useCallback((c: Conversation) => {
    setItems((list) => [c, ...list.filter((x) => x.id !== c.id)].sort((a, b) => b.updated_at - a.updated_at))
  }, [])

  const remove = useCallback(async (id: string) => {
    await api.deleteConversation(id)
    setItems((list) => list.filter((x) => x.id !== id))
  }, [])

  const rename = useCallback(
    async (id: string, title: string) => {
      upsert(await api.updateConversation(id, { title }))
    },
    [upsert],
  )

  const conversations = useMemo(
    () => ({ items, loaded, upsert, remove, rename }),
    [items, loaded, upsert, remove, rename],
  )

  // An open chat has its own bar (back, title, model): on phones it takes the whole screen.
  const [params] = useSearchParams()
  const chatMatch = useMatch('/c/:id')
  const rootMatch = useMatch('/')
  const inChat = chatMatch !== null || (rootMatch !== null && params.get('new') === '1')

  const apps = useAppList(api.apps)
  const signOut = () => {
    void api
      .logout()
      .catch(() => null)
      .then((r) => {
        // a session that began with Kutup sign-in: end the provider's session too
        if (r?.redirect) {
          window.location.href = r.redirect
          return
        }
        navigate('/', { replace: true })
        onSignedOut()
      })
  }

  return (
    <ConversationsContext.Provider value={conversations}>
      <AppShell
        appName=""
        flush
        phoneHeader={!inChat}
        primaryAction={
          <Button
            variant="chrome"
            className="w-full justify-start border border-chrome-border"
            onClick={() => navigate('/?new=1')}
          >
            <SquarePen />
            {t('nav.newChat')}
          </Button>
        }
        nav={
          <>
            <SidebarNavLink to="/" end icon={<MessageSquare />} label={t('nav.chats')} />
            {me.user.is_admin ? <SidebarNavLink to="/users" icon={<Users />} label={t('nav.users')} /> : null}
            {me.user.is_admin ? <SidebarNavLink to="/feedback" icon={<Inbox />} label={t('nav.feedback')} /> : null}
            <SidebarNavLink to="/settings" icon={<Settings />} label={t('nav.settings')} />
          </>
        }
        sidebarFooter={
          <div className="space-y-2">
            <FeedbackButton />
            <QuotaMeter />
          </div>
        }
        headerStart={<ChatSearchBox />}
        switcher={<AppSwitcher list={apps} />}
        headerEnd={
          <UserMenu
            name={me.user.username}
            address={me.user.is_admin ? t('role.admin') : t('role.user')}
            settingsHref="/settings"
            onSignOut={signOut}
          />
        }
      >
        <Routes>
          <Route path="/" element={<ChatsPage />} />
          <Route path="/c/:id" element={<ChatsPage />} />
          <Route path="/settings" element={<SettingsPage onSignOut={signOut} />} />
          <Route path="/users" element={me.user.is_admin ? <UsersPage /> : <Navigate to="/" replace />} />
          <Route path="/feedback" element={me.user.is_admin ? <FeedbackPage /> : <Navigate to="/" replace />} />
          <Route path="*" element={<Navigate to="/" replace />} />
        </Routes>
      </AppShell>
    </ConversationsContext.Provider>
  )
}

/** Filters the chat list by title; the query lives in the URL (?q=). */
function ChatSearchBox() {
  const { t } = useTranslation()
  const [params, setParams] = useSearchParams()
  const q = params.get('q') ?? ''
  return (
    <label className="relative block max-w-md">
      <span className="sr-only">{t('list.search')}</span>
      <Search className="pointer-events-none absolute left-3 top-1/2 size-4 -translate-y-1/2 text-muted-foreground" aria-hidden />
      <Input
        type="search"
        value={q}
        placeholder={t('list.search')}
        className="h-9 pl-9"
        onChange={(e) => {
          const next = new URLSearchParams(params)
          if (e.target.value) next.set('q', e.target.value)
          else next.delete('q')
          setParams(next, { replace: true })
        }}
      />
    </label>
  )
}

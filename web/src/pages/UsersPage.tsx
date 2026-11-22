import { useCallback, useEffect, useState, type FormEvent } from 'react'
import { Gauge, KeyRound, Link2, Link2Off, MoreHorizontal, ShieldCheck, ShieldOff, Trash2, UserCheck, UserPlus, UserX } from 'lucide-react'
import { toast } from 'sonner'
import { useTranslation } from 'react-i18next'
import i18n, { locale } from '../i18n'
import { useSession } from '../App'
import { api } from '../api'
import { emptyLimits, type AdminUser, type Limits, type UserLimits } from '../types'
import { LimitsForm } from '../features/LimitsForm'
import { UsageTable, fmtCount } from '../features/Usage'
import { Section } from '../ui/components/page'
import { Alert } from '../ui/components/alert'
import { Badge } from '../ui/components/badge'
import { Button } from '../ui/components/button'
import { Card } from '../ui/components/card'
import { Checkbox } from '../ui/components/checkbox'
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
import { Field } from '../ui/components/field'
import { Input } from '../ui/components/input'
import { Label } from '../ui/components/label'
import { PageBody, PageHeader } from '../ui/components/page'
import { PasswordInput } from '../ui/components/password-input'
import { LoadingPanel } from '../ui/components/states'
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '../ui/components/table'

const fmtDate = (ts: number | null) =>
  ts ? new Date(ts * 1000).toLocaleString(locale(), { dateStyle: 'medium', timeStyle: 'short' }) : i18n.t('users.never')
const fmtNum = (n: number) => n.toLocaleString(locale())

type Pending =
  | { kind: 'reset'; user: AdminUser }
  | { kind: 'delete'; user: AdminUser }
  | { kind: 'limits'; user: AdminUser }
  | { kind: 'link'; user: AdminUser }
  | null

export function UsersPage() {
  const me = useSession()
  const { t } = useTranslation()
  const [users, setUsers] = useState<AdminUser[] | null>(null)
  const [adding, setAdding] = useState(false)
  const [pending, setPending] = useState<Pending>(null)

  const load = useCallback(() => {
    api.users().then(setUsers, (e: unknown) => toast.error(e instanceof Error ? e.message : t('users.loadFailed')))
  }, [])
  useEffect(load, [load])

  const act = async (fn: () => Promise<unknown>, done: string) => {
    try {
      await fn()
      toast.success(done)
      load()
      return true
    } catch (e) {
      toast.error(e instanceof Error ? e.message : t('users.failed'))
      return false
    }
  }

  return (
    <div className="px-4 py-6 md:px-8 md:py-8">
      <PageBody>
        <PageHeader
          title={t('users.title')}
          description={t('users.description')}
          actions={
            <Button onClick={() => setAdding(true)}>
              <UserPlus />
              {t('users.add')}
            </Button>
          }
        />

        {users === null ? (
          <LoadingPanel label={t('users.loading')} />
        ) : (
          <Card className="overflow-x-auto">
            <Table>
              <TableHeader>
                <TableRow>
                  <TableHead>{t('users.colUser')}</TableHead>
                  <TableHead>{t('users.colRole')}</TableHead>
                  <TableHead>{t('users.colStatus')}</TableHead>
                  <TableHead className="text-right">{t('users.colChats')}</TableHead>
                  <TableHead className="text-right">{t('users.colTokens')}</TableHead>
                  <TableHead className="text-right">{t('users.colTokens24h')}</TableHead>
                  <TableHead>{t('users.colLastLogin')}</TableHead>
                  <TableHead>
                    <span className="sr-only">{t('users.colActions')}</span>
                  </TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {users.map((u) => {
                  const self = u.id === me.user.id
                  return (
                    <TableRow key={u.id} className={u.disabled ? 'text-muted-foreground' : undefined}>
                      <TableCell className="font-medium">
                        {u.username}
                        {self ? <span className="ml-1 text-muted-foreground">{t('users.you')}</span> : null}
                        {me.kutup && u.kutup_linked ? (
                          <Badge variant="outline" className="ml-2 font-normal">
                            {t('kutup.badge')}
                          </Badge>
                        ) : null}
                      </TableCell>
                      <TableCell>{u.is_admin ? <Badge variant="neutral">{t('role.admin')}</Badge> : t('role.user')}</TableCell>
                      <TableCell>
                        {u.disabled ? <Badge variant="warn">{t('users.disabled')}</Badge> : <Badge variant="ok">{t('users.active')}</Badge>}
                      </TableCell>
                      <TableCell className="text-right font-mono">{fmtNum(u.conversations)}</TableCell>
                      <TableCell className="text-right font-mono">
                        {fmtNum(u.prompt_tokens)} / {fmtNum(u.completion_tokens)}
                      </TableCell>
                      <TableCell className="text-right font-mono">
                        {fmtCount(u.tokens_24h)}
                        {u.has_limits ? (
                          <Badge variant="outline" className="ml-2 font-sans">
                            {t('limits.custom')}
                          </Badge>
                        ) : null}
                      </TableCell>
                      <TableCell className="whitespace-nowrap">{fmtDate(u.last_login_at)}</TableCell>
                      <TableCell className="text-right">
                        {self ? null : (
                          <DropdownMenu>
                            <DropdownMenuTrigger asChild>
                              <Button variant="ghost" size="icon" aria-label={t('users.actions', { name: u.username })}>
                                <MoreHorizontal />
                              </Button>
                            </DropdownMenuTrigger>
                            <DropdownMenuContent align="end">
                              <DropdownMenuItem
                                onSelect={() =>
                                  void act(
                                    () => api.updateUser(u.id, { is_admin: !u.is_admin }),
                                    u.is_admin ? t('users.nowUser', { name: u.username }) : t('users.nowAdmin', { name: u.username }),
                                  )
                                }
                              >
                                {u.is_admin ? <ShieldOff /> : <ShieldCheck />}
                                {u.is_admin ? t('users.removeAdmin') : t('users.makeAdmin')}
                              </DropdownMenuItem>
                              <DropdownMenuItem
                                onSelect={() =>
                                  void act(
                                    () => api.updateUser(u.id, { disabled: !u.disabled }),
                                    u.disabled ? t('users.enabled', { name: u.username }) : t('users.disabledToast', { name: u.username }),
                                  )
                                }
                              >
                                {u.disabled ? <UserCheck /> : <UserX />}
                                {u.disabled ? t('users.enable') : t('users.disable')}
                              </DropdownMenuItem>
                              {me.kutup ? (
                                u.kutup_linked ? (
                                  <DropdownMenuItem
                                    onSelect={() => void act(() => api.unlinkUserKutup(u.id), t('kutup.adminUnlinked', { name: u.username }))}
                                  >
                                    <Link2Off />
                                    {t('kutup.adminUnlink')}
                                  </DropdownMenuItem>
                                ) : (
                                  <DropdownMenuItem onSelect={() => setPending({ kind: 'link', user: u })}>
                                    <Link2 />
                                    {t('kutup.adminLink')}
                                  </DropdownMenuItem>
                                )
                              ) : null}
                              <DropdownMenuItem onSelect={() => setPending({ kind: 'limits', user: u })}>
                                <Gauge />
                                {t('limits.menu')}
                              </DropdownMenuItem>
                              <DropdownMenuItem onSelect={() => setPending({ kind: 'reset', user: u })}>
                                <KeyRound />
                                {t('users.resetPassphrase')}
                              </DropdownMenuItem>
                              <DropdownMenuSeparator />
                              <DropdownMenuItem
                                className="text-destructive focus:text-destructive"
                                onSelect={() => setPending({ kind: 'delete', user: u })}
                              >
                                <Trash2 />
                                {t('common.delete')}
                              </DropdownMenuItem>
                            </DropdownMenuContent>
                          </DropdownMenu>
                        )}
                      </TableCell>
                    </TableRow>
                  )
                })}
              </TableBody>
            </Table>
          </Card>
        )}

        <DefaultLimits />
      </PageBody>

      <AddUserDialog open={adding} onOpenChange={setAdding} onCreated={load} />

      <UserLimitsDialog
        user={pending?.kind === 'limits' ? pending.user : null}
        onClose={() => setPending(null)}
        onSaved={load}
      />

      <ResetPassphraseDialog
        user={pending?.kind === 'reset' ? pending.user : null}
        onClose={() => setPending(null)}
        onSubmit={(u, p) => act(() => api.updateUser(u.id, { password: p }), t('users.passphraseSet', { name: u.username }))}
      />

      <LinkKutupDialog user={pending?.kind === 'link' ? pending.user : null} onClose={() => setPending(null)} onLinked={load} />

      <Dialog open={pending?.kind === 'delete'} onOpenChange={(o) => !o && setPending(null)}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>{t('users.deleteTitle', { name: pending?.user.username })}</DialogTitle>
            <DialogDescription>{t('users.deleteDescription')}</DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button variant="outline" onClick={() => setPending(null)}>
              {t('common.cancel')}
            </Button>
            <Button
              variant="destructive"
              onClick={() => {
                const u = pending?.user
                if (!u) return
                void act(() => api.deleteUser(u.id), t('users.deleted', { name: u.username })).then(() => setPending(null))
              }}
            >
              {t('common.delete')}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  )
}

function AddUserDialog({
  open,
  onOpenChange,
  onCreated,
}: {
  open: boolean
  onOpenChange: (o: boolean) => void
  onCreated: () => void
}) {
  const { t } = useTranslation()
  const [username, setUsername] = useState('')
  const [password, setPassword] = useState('')
  const [isAdmin, setIsAdmin] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)

  useEffect(() => {
    if (open) {
      setUsername('')
      setPassword('')
      setIsAdmin(false)
      setError(null)
    }
  }, [open])

  const submit = async (e: FormEvent) => {
    e.preventDefault()
    setBusy(true)
    setError(null)
    try {
      const u = await api.createUser(username.trim(), password, isAdmin)
      toast.success(t('users.added', { name: u.username }))
      onOpenChange(false)
      onCreated()
    } catch (err) {
      setError(err instanceof Error ? err.message : t('users.addFailed'))
    } finally {
      setBusy(false)
    }
  }

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>{t('users.add')}</DialogTitle>
          <DialogDescription>{t('users.addDescription')}</DialogDescription>
        </DialogHeader>
        <form className="space-y-4" onSubmit={submit}>
          <Field label={t('users.username')} required description={t('users.usernameHint')}>
            {(p) => (
              <Input
                {...p}
                value={username}
                autoComplete="off"
                autoCapitalize="none"
                spellCheck={false}
                pattern="[A-Za-z0-9._\-]{1,32}"
                onChange={(e) => setUsername(e.target.value)}
                required
                autoFocus
              />
            )}
          </Field>
          <Field label={t('users.initialPassphrase')} required description={t('users.passphraseHint')}>
            {(p) => (
              <PasswordInput
                {...p}
                autoComplete="new-password"
                minLength={12}
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                required
              />
            )}
          </Field>
          <div className="flex items-center gap-2">
            <Checkbox id="new-user-admin" checked={isAdmin} onCheckedChange={(c) => setIsAdmin(c === true)} />
            <Label htmlFor="new-user-admin">{t('users.adminCheckbox')}</Label>
          </div>
          {error ? <Alert variant="error">{error}</Alert> : null}
          <DialogFooter>
            <Button type="button" variant="outline" onClick={() => onOpenChange(false)}>
              {t('common.cancel')}
            </Button>
            <Button type="submit" disabled={busy}>
              {t('users.add')}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}

function ResetPassphraseDialog({
  user,
  onClose,
  onSubmit,
}: {
  user: AdminUser | null
  onClose: () => void
  onSubmit: (u: AdminUser, password: string) => Promise<boolean>
}) {
  const { t } = useTranslation()
  const [password, setPassword] = useState('')
  useEffect(() => setPassword(''), [user])
  return (
    <Dialog open={user !== null} onOpenChange={(o) => !o && onClose()}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>{t('users.resetTitle', { name: user?.username })}</DialogTitle>
          <DialogDescription>{t('users.resetDescription')}</DialogDescription>
        </DialogHeader>
        <form
          className="space-y-4"
          onSubmit={(e) => {
            e.preventDefault()
            if (user) void onSubmit(user, password).then((ok) => ok && onClose())
          }}
        >
          <Field label={t('users.newPassphrase')} required description={t('users.passphraseHint')}>
            {(p) => (
              <PasswordInput
                {...p}
                autoComplete="new-password"
                minLength={12}
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                required
                autoFocus
              />
            )}
          </Field>
          <DialogFooter>
            <Button type="button" variant="outline" onClick={onClose}>
              {t('common.cancel')}
            </Button>
            <Button type="submit">{t('users.setPassphrase')}</Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}

/** Links a user to a Kutup account by the account's subject (its stable ID at the provider). */
function LinkKutupDialog({ user, onClose, onLinked }: { user: AdminUser | null; onClose: () => void; onLinked: () => void }) {
  const { t } = useTranslation()
  const [subject, setSubject] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  useEffect(() => {
    setSubject('')
    setError(null)
  }, [user])

  const submit = async (e: FormEvent) => {
    e.preventDefault()
    if (!user) return
    setBusy(true)
    setError(null)
    try {
      await api.linkUserKutup(user.id, subject.trim())
      toast.success(t('kutup.adminLinked', { name: user.username }))
      onLinked()
      onClose()
    } catch (err) {
      setError(err instanceof Error ? err.message : t('kutup.link_failed'))
    } finally {
      setBusy(false)
    }
  }

  return (
    <Dialog open={user !== null} onOpenChange={(o) => !o && onClose()}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>{t('kutup.adminLinkTitle', { name: user?.username })}</DialogTitle>
          <DialogDescription>{t('kutup.adminLinkDescription')}</DialogDescription>
        </DialogHeader>
        <form className="space-y-4" onSubmit={submit}>
          <Field label={t('kutup.subject')} required>
            {(p) => (
              <Input
                {...p}
                value={subject}
                autoComplete="off"
                autoCapitalize="none"
                spellCheck={false}
                maxLength={255}
                className="font-mono"
                onChange={(e) => setSubject(e.target.value)}
                required
                autoFocus
              />
            )}
          </Field>
          {error ? <Alert variant="error">{error}</Alert> : null}
          <DialogFooter>
            <Button type="button" variant="outline" onClick={onClose}>
              {t('common.cancel')}
            </Button>
            <Button type="submit" disabled={busy || subject.trim() === ''}>
              {t('kutup.adminLinkSave')}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}

const DEFAULT_PLACEHOLDER = () => '∞'

/** Limits for every user without their own (admins are never limited). */
function DefaultLimits() {
  const { t } = useTranslation()
  const [value, setValue] = useState<Limits | null>(null)
  const [saving, setSaving] = useState(false)
  useEffect(() => {
    api.defaultLimits().then(setValue, (e: unknown) => toast.error(e instanceof Error ? e.message : t('users.failed')))
  }, [t])

  const save = async () => {
    if (!value) return
    setSaving(true)
    try {
      setValue(await api.setDefaultLimits(value))
      toast.success(t('limits.defaultsSaved'))
    } catch (e) {
      toast.error(e instanceof Error ? e.message : t('users.failed'))
    } finally {
      setSaving(false)
    }
  }

  return (
    <Section title={t('limits.defaultsTitle')} description={t('limits.defaultsDescription')}>
      <Card className="p-5">
        {value ? (
          <div className="space-y-4">
            <LimitsForm value={value} onChange={setValue} placeholder={DEFAULT_PLACEHOLDER} idPrefix="default" />
            <div className="flex justify-end">
              <Button onClick={() => void save()} disabled={saving}>
                {t('common.save')}
              </Button>
            </div>
          </div>
        ) : (
          <LoadingPanel label={t('common.loading')} />
        )}
      </Card>
    </Section>
  )
}

type Mode = 'default' | 'custom' | 'unlimited'

/** One user's limits: the defaults, custom values (empty = default), or unlimited. */
function UserLimitsDialog({ user, onClose, onSaved }: { user: AdminUser | null; onClose: () => void; onSaved: () => void }) {
  const { t } = useTranslation()
  const [info, setInfo] = useState<UserLimits | null>(null)
  const [defaults, setDefaults] = useState<Limits | null>(null)
  const [mode, setMode] = useState<Mode>('default')
  const [value, setValue] = useState<Limits>(emptyLimits())
  const [saving, setSaving] = useState(false)

  useEffect(() => {
    setInfo(null)
    if (!user) return
    void Promise.all([api.userLimits(user.id), api.defaultLimits()]).then(
      ([i, d]) => {
        setInfo(i)
        setDefaults(d)
        setMode(i.override ? (i.override.unlimited ? 'unlimited' : 'custom') : 'default')
        setValue(i.override && !i.override.unlimited ? i.override : emptyLimits())
      },
      (e: unknown) => toast.error(e instanceof Error ? e.message : t('users.failed')),
    )
  }, [user, t])

  const save = async () => {
    if (!user) return
    setSaving(true)
    try {
      if (mode === 'default') await api.clearUserLimits(user.id)
      else await api.setUserLimits(user.id, mode === 'unlimited' ? { ...emptyLimits(), unlimited: true } : { ...value, unlimited: false })
      toast.success(t('limits.saved', { name: user.username }))
      onSaved()
      onClose()
    } catch (e) {
      toast.error(e instanceof Error ? e.message : t('users.failed'))
    } finally {
      setSaving(false)
    }
  }

  const placeholder = (field: keyof Omit<Limits, 'unlimited'>) => {
    const d = defaults?.[field]
    return d == null ? '∞' : `${fmtCount(d)} (${t('limits.defaultShort')})`
  }

  return (
    <Dialog open={user !== null} onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="max-h-[90svh] overflow-y-auto sm:max-w-2xl">
        <DialogHeader>
          <DialogTitle>{t('limits.userTitle', { name: user?.username })}</DialogTitle>
          <DialogDescription>
            {info?.is_admin ? t('limits.adminNote') : t('limits.userDescription')}
          </DialogDescription>
        </DialogHeader>
        {!info ? (
          <LoadingPanel label={t('common.loading')} />
        ) : (
          <div className="space-y-5">
            <div className="inline-flex rounded-md border border-border p-0.5" role="radiogroup" aria-label={t('limits.mode')}>
              {(['default', 'custom', 'unlimited'] as const).map((m) => (
                <button
                  key={m}
                  type="button"
                  role="radio"
                  aria-checked={mode === m}
                  onClick={() => setMode(m)}
                  className={
                    mode === m
                      ? 'rounded bg-accent px-3 py-1.5 text-sm font-medium text-accent-foreground'
                      : 'rounded px-3 py-1.5 text-sm text-muted-foreground hover:bg-accent/60'
                  }
                >
                  {t(`limits.modes.${m}`)}
                </button>
              ))}
            </div>
            {mode === 'custom' ? (
              <LimitsForm value={value} onChange={setValue} placeholder={placeholder} idPrefix="user" />
            ) : (
              <p className="text-sm text-muted-foreground">{t(`limits.modeHint.${mode}`)}</p>
            )}
            <div className="rounded-lg border border-border p-4">
              <p className="mb-3 text-sm font-medium">{t('limits.currentUsage')}</p>
              <UsageTable data={{ unlimited: info.effective.unlimited, limits: info.effective.limits, usage: info.usage }} compact />
            </div>
          </div>
        )}
        <DialogFooter>
          <Button variant="outline" onClick={onClose}>
            {t('common.cancel')}
          </Button>
          <Button onClick={() => void save()} disabled={saving || !info}>
            {t('common.save')}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}


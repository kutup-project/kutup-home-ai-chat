import { useEffect, useState, type FormEvent } from 'react'
import { useSearchParams } from 'react-router-dom'
import { toast } from 'sonner'
import { useTranslation } from 'react-i18next'
import { useSession } from '../App'
import { api } from '../api'
import { Alert } from '../ui/components/alert'
import { Button } from '../ui/components/button'
import { Card, CardContent } from '../ui/components/card'
import { Field } from '../ui/components/field'
import { PageBody, PageHeader, Section } from '../ui/components/page'
import { PasswordInput } from '../ui/components/password-input'
import { LocaleToggle } from '../ui/components/locale-toggle'
import { ThemeToggle } from '../ui/components/theme-toggle'
import { UsageTable, useUsage } from '../features/Usage'

export function SettingsPage({ onSignOut }: { onSignOut: () => void }) {
  const me = useSession()
  const { t } = useTranslation()
  const usage = useUsage()
  const [current, setCurrent] = useState('')
  const [next, setNext] = useState('')
  const [again, setAgain] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)

  const mismatch = again.length > 0 && next !== again

  // outcome of linking the sign-in provider's account (the callback lands here)
  const [params, setParams] = useSearchParams()
  const linkOutcome = params.get('kutup_link')
  useEffect(() => {
    if (!linkOutcome) return
    const text = t(`settings.link_${linkOutcome}`, { defaultValue: t('settings.linkFailed') })
    if (linkOutcome === 'ok') toast.success(text)
    else toast.error(text)
    setParams(
      (p) => {
        p.delete('kutup_link')
        return p
      },
      { replace: true },
    )
  }, [linkOutcome, setParams, t])
  const linked = me.user.oidc_linked || linkOutcome === 'ok'
  const [linking, setLinking] = useState(false)
  const link = async () => {
    setLinking(true)
    try {
      const { url } = await api.kutupLink()
      window.location.href = url
    } catch (err) {
      toast.error(err instanceof Error ? err.message : t('settings.linkFailed'))
      setLinking(false)
    }
  }

  const changePassword = async (e: FormEvent) => {
    e.preventDefault()
    if (next !== again) return
    setBusy(true)
    setError(null)
    try {
      await api.changePassword(current, next)
      setCurrent('')
      setNext('')
      setAgain('')
      toast.success(t('settings.changed'))
    } catch (err) {
      setError(err instanceof Error ? err.message : t('settings.changeFailed'))
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="px-4 py-6 md:px-8 md:py-8">
      <PageBody width="prose">
        <PageHeader
          title={t('settings.title')}
          description={t(me.user.is_admin ? 'settings.signedInAsAdmin' : 'settings.signedInAs', { name: me.user.username })}
        />

        <section id="usage" className="scroll-mt-20">
          <Section
            title={t('usage.title')}
            description={usage.data?.unlimited ? t('usage.unlimited') : t('usage.description')}
          >
            <Card>
              <CardContent className="pt-5">
                {usage.data ? <UsageTable data={usage.data} /> : <p className="text-sm text-muted-foreground">{t('common.loading')}</p>}
              </CardContent>
            </Card>
          </Section>
        </section>

        <Section title={t('settings.appearance')} description={t('settings.appearanceDescription')}>
          <ThemeToggle onChrome={false} />
        </Section>

        <Section title={t('settings.language')} description={t('settings.languageDescription')}>
          <LocaleToggle onChrome={false} />
        </Section>

        <Section title={t('settings.passphrase')} description={t('settings.passphraseDescription')}>
          <Card>
            <CardContent className="pt-5">
              <form className="max-w-sm space-y-4" onSubmit={changePassword}>
                <Field label={t('settings.current')} required>
                  {(p) => (
                    <PasswordInput
                      {...p}
                      autoComplete="current-password"
                      value={current}
                      onChange={(e) => setCurrent(e.target.value)}
                      required
                    />
                  )}
                </Field>
                <Field label={t('settings.new')} required>
                  {(p) => (
                    <PasswordInput
                      {...p}
                      autoComplete="new-password"
                      minLength={12}
                      value={next}
                      onChange={(e) => setNext(e.target.value)}
                      required
                    />
                  )}
                </Field>
                <Field label={t('settings.again')} required error={mismatch ? t('settings.mismatch') : undefined}>
                  {(p) => (
                    <PasswordInput
                      {...p}
                      autoComplete="new-password"
                      minLength={12}
                      value={again}
                      onChange={(e) => setAgain(e.target.value)}
                      required
                    />
                  )}
                </Field>
                {error ? <Alert variant="error">{error}</Alert> : null}
                <Button type="submit" disabled={busy || mismatch}>
                  {t('settings.change')}
                </Button>
              </form>
            </CardContent>
          </Card>
        </Section>

        {me.kutup ? (
          <Section
            title={t('settings.link', { name: me.kutup })}
            description={t(linked ? 'settings.linked' : 'settings.linkDescription', { name: me.kutup })}
          >
            {linked ? null : (
              <Button variant="outline" onClick={() => void link()} disabled={linking}>
                {t('settings.linkAction', { name: me.kutup })}
              </Button>
            )}
          </Section>
        ) : null}

        <Section title={t('settings.session')}>
          <Button variant="outline" onClick={onSignOut}>
            {t('shell.signOut')}
          </Button>
        </Section>
      </PageBody>
    </div>
  )
}

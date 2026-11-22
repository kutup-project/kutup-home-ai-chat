import { useState, type FormEvent } from 'react'
import { MessageSquareText } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { api } from '../api'
import type { FeedbackDetails, FeedbackKind } from '../types'
import { Button } from '../ui/components/button'
import { Checkbox } from '../ui/components/checkbox'
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '../ui/components/dialog'
import { Field } from '../ui/components/field'
import { Label } from '../ui/components/label'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '../ui/components/select'
import { Textarea } from '../ui/components/textarea'
import { cn } from '../ui/lib/cn'

const MAX = 5000
export const FEEDBACK_KINDS: FeedbackKind[] = ['bug', 'feature', 'other']

/**
 * The technical details the form offers: which build, browser, language and
 * window size. Never where in the app the person is: a chat's address names it.
 */
function collectDetails(): FeedbackDetails {
  const details: FeedbackDetails = {}
  // the build, by its main script's content-hashed name (`index-BsTFsULO`)
  const script = [...document.querySelectorAll<HTMLScriptElement>('script[type="module"][src]')]
    .map((s) => s.src.split('/').pop() ?? '')
    .find((name) => /^index-[\w-]+\.js$/.test(name))
  if (script) details.version = script.replace(/\.js$/, '')
  details.browser = navigator.userAgent.slice(0, 300)
  details.language = navigator.language
  details.screen = `${window.innerWidth}×${window.innerHeight}`
  return details
}

/** "Send feedback" at the foot of the sidebar, as in the Kutup apps; it goes to this server's admins. */
export function FeedbackButton({ className }: { className?: string }) {
  const { t } = useTranslation()
  const [open, setOpen] = useState(false)
  return (
    <>
      <button
        type="button"
        onClick={() => setOpen(true)}
        className={cn(
          'flex h-8 w-full items-center gap-3 rounded-md px-3 text-sm text-chrome-muted transition-colors',
          'hover:bg-chrome-accent/60 hover:text-chrome-foreground',
          'focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-chrome-active [&_svg]:size-4 [&_svg]:shrink-0',
          className,
        )}
      >
        <MessageSquareText aria-hidden />
        <span className="truncate">{t('feedback.open')}</span>
      </button>
      {open ? <FeedbackDialog onClose={() => setOpen(false)} /> : null}
    </>
  )
}

function FeedbackDialog({ onClose }: { onClose: () => void }) {
  const { t } = useTranslation()
  const [kind, setKind] = useState<FeedbackKind>('bug')
  const [message, setMessage] = useState('')
  const [withDetails, setWithDetails] = useState(true)
  const [details] = useState(collectDetails)
  const [pending, setPending] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const trimmed = message.trim()

  async function submit(event: FormEvent) {
    event.preventDefault()
    if (!trimmed || pending) return
    setPending(true)
    setError(null)
    try {
      await api.sendFeedback({ kind, message: trimmed, details: withDetails ? details : undefined })
      toast.success(t('feedback.sent'))
      onClose()
    } catch (e) {
      setError(e instanceof Error ? e.message : t('feedback.failed'))
    } finally {
      setPending(false)
    }
  }

  return (
    <Dialog open onOpenChange={(next) => !next && onClose()}>
      <DialogContent className="sm:max-w-lg">
        <form onSubmit={(event) => void submit(event)} className="space-y-4">
          <DialogHeader>
            <DialogTitle>{t('feedback.title')}</DialogTitle>
            <DialogDescription>{t('feedback.description')}</DialogDescription>
          </DialogHeader>
          <Field label={t('feedback.kind')}>
            {(props) => (
              <Select value={kind} onValueChange={(value) => setKind(value as FeedbackKind)}>
                <SelectTrigger id={props.id} aria-describedby={props['aria-describedby']}>
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {FEEDBACK_KINDS.map((value) => (
                    <SelectItem key={value} value={value}>
                      {t(`feedback.kinds.${value}`)}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            )}
          </Field>
          <Field label={t(`feedback.messageLabel.${kind}`)} description={t('feedback.privacy')} error={error ?? undefined}>
            {(props) => (
              <Textarea
                {...props}
                autoFocus
                rows={6}
                maxLength={MAX}
                value={message}
                onChange={(e) => {
                  setMessage(e.target.value)
                  setError(null)
                }}
              />
            )}
          </Field>
          <div className="space-y-2">
            <div className="flex items-start gap-2">
              <Checkbox id="feedback-details" checked={withDetails} onCheckedChange={(value) => setWithDetails(value === true)} />
              <Label htmlFor="feedback-details" className="leading-snug">
                {t('feedback.includeDetails')}
              </Label>
            </div>
            {withDetails ? (
              <dl className="ml-6 grid grid-cols-[auto_1fr] gap-x-3 gap-y-0.5 rounded-md bg-muted/50 px-3 py-2 text-xs text-muted-foreground">
                {Object.entries(details).map(([key, value]) => (
                  <div key={key} className="contents">
                    <dt className="font-medium">{t(`feedback.detail.${key}`)}</dt>
                    <dd className="min-w-0 break-words">{value}</dd>
                  </div>
                ))}
              </dl>
            ) : null}
          </div>
          <DialogFooter>
            <Button type="button" variant="outline" onClick={onClose}>
              {t('common.cancel')}
            </Button>
            <Button type="submit" loading={pending} disabled={!trimmed}>
              {t('feedback.send')}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}

import { useCallback, useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { toast } from 'sonner'
import { api } from '../api'
import { locale } from '../i18n'
import type { FeedbackItem } from '../types'
import { Badge } from '../ui/components/badge'
import { Button } from '../ui/components/button'
import { Card } from '../ui/components/card'
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '../ui/components/dialog'
import { PageBody, PageHeader } from '../ui/components/page'
import { EmptyState, LoadingPanel } from '../ui/components/states'
import { Tabs, TabsList, TabsTrigger } from '../ui/components/tabs'

type Status = 'open' | 'resolved'
const DETAIL_ORDER = ['version', 'browser', 'language', 'screen'] as const
const KIND_VARIANT = { bug: 'warn', feature: 'ok', other: 'outline' } as const

/** Feedback sent from the sidebar: marked done, dismissed or deleted by an admin. */
export function FeedbackPage() {
  const { t } = useTranslation()
  const [status, setStatus] = useState<Status>('open')
  const [items, setItems] = useState<FeedbackItem[] | null>(null)
  const [busy, setBusy] = useState<number | null>(null)
  const [deleting, setDeleting] = useState<FeedbackItem | null>(null)

  const load = useCallback(() => {
    setItems(null)
    api.feedback(status).then(setItems, (e: unknown) => {
      setItems([])
      toast.error(e instanceof Error ? e.message : t('adminFeedback.failed'))
    })
  }, [status, t])
  useEffect(load, [load])

  const act = async (id: number, run: () => Promise<void>, done: string) => {
    setBusy(id)
    try {
      await run()
      setItems((list) => list?.filter((x) => x.id !== id) ?? null)
      toast.success(done)
    } catch (e) {
      toast.error(e instanceof Error ? e.message : t('adminFeedback.failed'))
    } finally {
      setBusy(null)
    }
  }

  return (
    <PageBody>
      <PageHeader title={t('adminFeedback.title')} description={t('adminFeedback.description')} />
      <Tabs value={status} onValueChange={(v) => setStatus(v as Status)}>
        <TabsList>
          <TabsTrigger value="open">{t('adminFeedback.open')}</TabsTrigger>
          <TabsTrigger value="resolved">{t('adminFeedback.resolved')}</TabsTrigger>
        </TabsList>
      </Tabs>
      {items === null ? (
        <LoadingPanel label={t('common.loading')} />
      ) : items.length === 0 ? (
        <EmptyState
          title={t(status === 'open' ? 'adminFeedback.emptyTitle' : 'adminFeedback.noneResolvedTitle')}
          description={t(status === 'open' ? 'adminFeedback.emptyDescription' : 'adminFeedback.noneResolvedDescription')}
        />
      ) : (
        <ul className="space-y-3">
          {items.map((item) => (
            <li key={item.id}>
              <Card className="space-y-3 p-4">
                <div className="flex flex-wrap items-center gap-2">
                  <Badge variant={KIND_VARIANT[item.kind]}>{t(`feedback.kinds.${item.kind}`)}</Badge>
                  <span className="text-sm text-muted-foreground">
                    {new Date(item.created_at * 1000).toLocaleString(locale(), { dateStyle: 'medium', timeStyle: 'short' })}
                  </span>
                  {item.resolution ? (
                    <Badge variant="neutral" className="ml-auto">
                      {t(`adminFeedback.resolution.${item.resolution}`)}
                    </Badge>
                  ) : null}
                </div>
                <p className="whitespace-pre-wrap break-words text-sm">{item.message}</p>
                <dl className="grid gap-x-4 gap-y-1 text-sm sm:grid-cols-[max-content_1fr]">
                  <dt className="text-muted-foreground">{t('adminFeedback.from')}</dt>
                  <dd className="min-w-0 truncate font-medium">
                    {item.username ?? <span className="font-normal text-muted-foreground">{t('adminFeedback.deletedAccount')}</span>}
                  </dd>
                  {DETAIL_ORDER.filter((key) => item.details?.[key]).map((key) => (
                    <div key={key} className="contents">
                      <dt className="text-muted-foreground">{t(`feedback.detail.${key}`)}</dt>
                      <dd className="min-w-0 break-words text-muted-foreground">{item.details?.[key]}</dd>
                    </div>
                  ))}
                </dl>
                <div className="flex flex-wrap justify-end gap-2 border-t border-border pt-3">
                  {item.resolved_at === null ? (
                    <>
                      <Button
                        size="sm"
                        variant="ghost"
                        loading={busy === item.id}
                        onClick={() => void act(item.id, () => api.resolveFeedback(item.id, 'dismissed'), t('adminFeedback.marked.dismissed'))}
                      >
                        {t('adminFeedback.dismiss')}
                      </Button>
                      <Button
                        size="sm"
                        variant="outline"
                        loading={busy === item.id}
                        onClick={() => void act(item.id, () => api.resolveFeedback(item.id, 'done'), t('adminFeedback.marked.done'))}
                      >
                        {t('adminFeedback.done')}
                      </Button>
                    </>
                  ) : null}
                  <Button size="sm" variant="ghost" className="text-destructive" onClick={() => setDeleting(item)}>
                    {t('common.delete')}
                  </Button>
                </div>
              </Card>
            </li>
          ))}
        </ul>
      )}

      <Dialog open={deleting !== null} onOpenChange={(o) => !o && setDeleting(null)}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>{t('adminFeedback.deleteTitle')}</DialogTitle>
            <DialogDescription>{t('adminFeedback.deleteDescription')}</DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button variant="outline" onClick={() => setDeleting(null)}>
              {t('common.cancel')}
            </Button>
            <Button
              variant="destructive"
              loading={busy === deleting?.id}
              onClick={() => {
                const item = deleting
                if (!item) return
                void act(item.id, () => api.deleteFeedback(item.id), t('adminFeedback.deleted')).then(() => setDeleting(null))
              }}
            >
              {t('common.delete')}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </PageBody>
  )
}

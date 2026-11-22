import { useTranslation } from 'react-i18next'
import { WINDOWS, type Limits } from '../types'
import { Input } from '../ui/components/input'
import { Label } from '../ui/components/label'

type Field = keyof Omit<Limits, 'unlimited'>

/**
 * The limit fields: tokens and messages per hour / day / week / 30 days, and the
 * reply length cap. An empty field means "no limit" for the defaults and "use
 * the default" for a user (`placeholder` shows what that is).
 */
export function LimitsForm({
  value,
  onChange,
  placeholder,
  idPrefix,
}: {
  value: Limits
  onChange: (l: Limits) => void
  placeholder: (field: Field) => string
  idPrefix: string
}) {
  const { t } = useTranslation()
  const set = (field: Field, raw: string) => {
    const n = raw.trim() === '' ? null : Math.max(0, Math.floor(Number(raw)))
    onChange({ ...value, [field]: Number.isFinite(n) ? n : null })
  }
  const input = (field: Field, label: string) => (
    <Input
      id={`${idPrefix}-${field}`}
      type="number"
      inputMode="numeric"
      min={field === 'max_output_tokens' ? 1 : 0}
      step={1}
      aria-label={label}
      value={value[field] ?? ''}
      placeholder={placeholder(field)}
      onChange={(e) => set(field, e.target.value)}
      className="h-8 font-mono text-sm"
    />
  )

  return (
    <div className="space-y-4">
      <div className="overflow-x-auto">
        <table className="w-full min-w-[22rem] border-separate border-spacing-x-2 border-spacing-y-1.5 text-sm">
          <thead>
            <tr className="text-left text-xs uppercase tracking-wide text-muted-foreground">
              <th className="font-semibold" />
              <th className="font-semibold">{t('usage.kind.tokens')}</th>
              <th className="font-semibold">{t('usage.kind.messages')}</th>
            </tr>
          </thead>
          <tbody>
            {WINDOWS.map((w) => (
              <tr key={w}>
                <th scope="row" className="whitespace-nowrap pr-2 text-left font-medium">
                  {t(`usage.window.${w}`)}
                </th>
                <td>{input(`${w}_tokens`, t(`usage.per.${w}.tokens`))}</td>
                <td>{input(`${w}_messages`, t(`usage.per.${w}.messages`))}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      <div className="max-w-xs space-y-1.5">
        <Label htmlFor={`${idPrefix}-max_output_tokens`}>{t('limits.maxReply')}</Label>
        {input('max_output_tokens', t('limits.maxReply'))}
        <p className="text-xs text-muted-foreground">{t('limits.maxReplyHint')}</p>
      </div>
    </div>
  )
}

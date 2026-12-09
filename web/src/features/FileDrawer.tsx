import { useEffect, useMemo, useState } from 'react'
import { Check, Code2, Copy, Download, Eye, GitCompareArrows, Trash2, X } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { api } from '../api'
import { ChatMarkdown } from '../markdown/ChatMarkdown'
import type { FileSummary, FileVersionInfo } from '../types'
import { Button } from '../ui/components/button'
import { cn } from '../ui/lib/cn'

type Tab = 'preview' | 'code' | 'diff'

function extOf(name: string): string {
  const i = name.lastIndexOf('.')
  return i >= 0 ? name.slice(i + 1).toLowerCase() : ''
}

function isHtmlLike(file: FileSummary): boolean {
  const ext = extOf(file.name)
  return ext === 'html' || ext === 'htm' || file.mime_type === 'text/html'
}

function isSvgLike(file: FileSummary): boolean {
  const ext = extOf(file.name)
  return ext === 'svg' || file.mime_type === 'image/svg+xml'
}

function isMarkdown(file: FileSummary): boolean {
  const ext = extOf(file.name)
  return ext === 'md' || ext === 'markdown' || file.mime_type === 'text/markdown'
}

function isCsv(file: FileSummary): boolean {
  const ext = extOf(file.name)
  return ext === 'csv' || file.mime_type === 'text/csv'
}

function isPdf(file: FileSummary): boolean {
  const ext = extOf(file.name)
  return ext === 'pdf' || file.mime_type === 'application/pdf'
}

/** Wraps HTML or SVG in a strict CSP sandbox document for safe iframe rendering. */
function buildSandboxedSrcDoc(raw: string, svg: boolean): string {
  const csp =
    `<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; img-src data: blob:; font-src data:;">`
  if (svg) {
    return `<!doctype html><html><head><meta charset="utf-8">${csp}<style>html,body{margin:0;padding:16px;display:flex;align-items:center;justify-content:center;min-height:100vh;box-sizing:border-box;background:#fff}svg{max-width:100%;height:auto}</style></head><body>${raw}</body></html>`
  }
  if (/<head[\s>]/i.test(raw)) {
    return raw.replace(/<head([^>]*)>/i, `<head$1>${csp}`)
  }
  return `<!doctype html><html><head><meta charset="utf-8">${csp}</head><body>${raw}</body></html>`
}

/** Simple RFC-4180-ish CSV parser for previewing tables. */
function parseCsv(text: string): string[][] {
  const rows: string[][] = []
  let row: string[] = []
  let cell = ''
  let inQuotes = false
  for (let i = 0; i < text.length; i++) {
    const ch = text[i]
    if (inQuotes) {
      if (ch === '"' && text[i + 1] === '"') {
        cell += '"'
        i++
      } else if (ch === '"') {
        inQuotes = false
      } else {
        cell += ch
      }
    } else if (ch === '"') {
      inQuotes = true
    } else if (ch === ',') {
      row.push(cell)
      cell = ''
    } else if (ch === '\n' || ch === '\r') {
      if (ch === '\r' && text[i + 1] === '\n') i++
      row.push(cell)
      if (row.some((c) => c.length > 0)) rows.push(row)
      row = []
      cell = ''
    } else {
      cell += ch
    }
  }
  if (cell.length > 0 || row.length > 0) {
    row.push(cell)
    rows.push(row)
  }
  return rows.slice(0, 200)
}

interface DiffLine {
  kind: 'same' | 'add' | 'del'
  text: string
}

/** Compact line diff between two versions (LCS-based for moderate files, fallback for huge ones). */
function computeLineDiff(oldText: string, newText: string): DiffLine[] {
  const a = oldText.split('\n')
  const b = newText.split('\n')
  if (a.length * b.length > 200_000) {
    return [
      ...a.map((text): DiffLine => ({ kind: 'del', text })),
      ...b.map((text): DiffLine => ({ kind: 'add', text })),
    ]
  }
  const dp: number[][] = Array.from({ length: a.length + 1 }, () => new Array<number>(b.length + 1).fill(0))
  for (let i = a.length - 1; i >= 0; i--) {
    for (let j = b.length - 1; j >= 0; j--) {
      dp[i][j] = a[i] === b[j] ? dp[i + 1][j + 1] + 1 : Math.max(dp[i + 1][j], dp[i][j + 1])
    }
  }
  const out: DiffLine[] = []
  let i = 0
  let j = 0
  while (i < a.length && j < b.length) {
    if (a[i] === b[j]) {
      out.push({ kind: 'same', text: a[i] })
      i++
      j++
    } else if (dp[i + 1][j] >= dp[i][j + 1]) {
      out.push({ kind: 'del', text: a[i++] })
    } else {
      out.push({ kind: 'add', text: b[j++] })
    }
  }
  while (i < a.length) out.push({ kind: 'del', text: a[i++] })
  while (j < b.length) out.push({ kind: 'add', text: b[j++] })
  return out
}

export function FileDrawer({
  file,
  onClose,
  onDelete,
}: {
  file: FileSummary
  onClose: () => void
  onDelete: (id: string) => void
}) {
  const { t } = useTranslation()
  const [versions, setVersions] = useState<FileVersionInfo[]>([])
  const [version, setVersion] = useState(file.version)
  const [tab, setTab] = useState<Tab>('preview')
  const [content, setContent] = useState<string | null>(null)
  const [prevContent, setPrevContent] = useState<string | null>(null)
  const [loading, setLoading] = useState(false)
  const [copied, setCopied] = useState(false)

  useEffect(() => {
    setVersion(file.version)
    setTab('preview')
  }, [file.id, file.version])

  useEffect(() => {
    let active = true
    api.listFileVersions(file.id).then(
      (list) => {
        if (active) setVersions(list)
      },
      () => {
        if (active) setVersions([])
      },
    )
    return () => {
      active = false
    }
  }, [file.id, file.version])

  const canText = file.is_text && !file.is_image && !['docx', 'xlsx'].includes(extOf(file.name))

  useEffect(() => {
    if (!canText) {
      setContent(null)
      setPrevContent(null)
      return
    }
    let active = true
    setLoading(true)
    Promise.all([
      api.fileText(file.id, version),
      version > 1 ? api.fileText(file.id, version - 1).catch(() => null) : Promise.resolve(null),
    ])
      .then(([curr, prev]) => {
        if (!active) return
        setContent(curr)
        setPrevContent(prev)
      })
      .catch(() => {
        if (active) setContent(null)
      })
      .finally(() => {
        if (active) setLoading(false)
      })
    return () => {
      active = false
    }
  }, [file.id, version, canText])

  const diffLines = useMemo(() => {
    if (tab !== 'diff' || content === null || prevContent === null) return []
    return computeLineDiff(prevContent, content)
  }, [tab, content, prevContent])

  const csvRows = useMemo(() => {
    if (!isCsv(file) || content === null) return []
    return parseCsv(content)
  }, [file, content])

  const copyCode = async () => {
    if (content === null) return
    try {
      await navigator.clipboard.writeText(content)
      setCopied(true)
      setTimeout(() => setCopied(false), 1500)
    } catch {
      // clipboard blocked
    }
  }

  return (
    <aside
      aria-label={file.name}
      className="fixed inset-0 z-40 flex flex-col border-l border-border bg-background lg:static lg:inset-auto lg:z-auto lg:w-[46%] lg:max-w-2xl lg:shrink-0"
    >
      <div className="flex h-14 shrink-0 items-center gap-2 border-b border-border px-3">
        <div className="min-w-0 flex-1">
          <p className="truncate font-display text-sm font-semibold">{file.name}</p>
          <p className="truncate text-xs text-muted-foreground">{file.mime_type}</p>
        </div>
        {versions.length > 1 ? (
          <select
            aria-label={t('files.version')}
            value={version}
            onChange={(e) => setVersion(Number(e.target.value))}
            className="h-8 rounded-md border border-border bg-muted px-2 text-xs font-medium outline-none focus:ring-2 focus:ring-ring"
          >
            {versions.map((v) => (
              <option key={v.version} value={v.version}>
                v{v.version}
              </option>
            ))}
          </select>
        ) : (
          <span className="rounded-md bg-muted px-2 py-1 text-xs font-medium text-muted-foreground">v{version}</span>
        )}
        <Button asChild size="icon" variant="ghost" className="size-8" title={t('files.download')}>
          <a href={api.fileUrl(file.id, { version, download: true })} download={file.name}>
            <Download className="size-4" />
          </a>
        </Button>
        <Button
          size="icon"
          variant="ghost"
          className="size-8 text-muted-foreground hover:text-destructive"
          onClick={() => onDelete(file.id)}
          aria-label={t('files.delete')}
          title={t('files.delete')}
        >
          <Trash2 className="size-4" />
        </Button>
        <Button size="icon" variant="ghost" className="size-8" onClick={onClose} aria-label={t('files.close')}>
          <X className="size-4" />
        </Button>
      </div>

      {canText ? (
        <div className="flex shrink-0 items-center justify-between border-b border-border px-3 py-1.5">
          <div className="flex items-center gap-1">
            <TabButton active={tab === 'preview'} onClick={() => setTab('preview')} icon={<Eye className="size-3.5" />}>
              {t('files.preview')}
            </TabButton>
            <TabButton active={tab === 'code'} onClick={() => setTab('code')} icon={<Code2 className="size-3.5" />}>
              {t('files.code')}
            </TabButton>
            {version > 1 ? (
              <TabButton active={tab === 'diff'} onClick={() => setTab('diff')} icon={<GitCompareArrows className="size-3.5" />}>
                {t('files.diff')}
              </TabButton>
            ) : null}
          </div>
          {content !== null ? (
            <Button size="sm" variant="ghost" className="h-7 gap-1 px-2 text-xs" onClick={() => void copyCode()}>
              {copied ? <Check className="size-3.5" /> : <Copy className="size-3.5" />}
              {copied ? t('common.copied') : t('common.copy')}
            </Button>
          ) : null}
        </div>
      ) : null}

      <div className="min-h-0 flex-1 overflow-auto">
        {file.is_image ? (
          <div className="flex h-full items-center justify-center p-4">
            <img
              src={api.fileUrl(file.id, { version })}
              alt={file.name}
              className="max-h-full max-w-full rounded-lg border border-border object-contain"
            />
          </div>
        ) : isPdf(file) ? (
          <iframe
            title={file.name}
            src={api.fileUrl(file.id, { version })}
            className="h-full w-full border-0 bg-muted/20"
          />
        ) : !canText ? (
          <div className="flex h-full flex-col items-center justify-center gap-3 p-6 text-center">
            <p className="text-sm text-muted-foreground">{t('files.binaryNotice')}</p>
            <Button asChild variant="outline" size="sm">
              <a href={api.fileUrl(file.id, { version, download: true })} download={file.name}>
                <Download className="size-4" />
                {t('files.download')}
              </a>
            </Button>
          </div>
        ) : loading ? (
          <p className="p-4 text-sm text-muted-foreground">{t('common.loading')}</p>
        ) : content === null ? (
          <p className="p-4 text-sm text-destructive">{t('files.loadFailed')}</p>
        ) : tab === 'code' ? (
          <pre className="p-4 font-mono text-xs leading-relaxed whitespace-pre-wrap break-words">{content}</pre>
        ) : tab === 'diff' ? (
          <pre className="p-3 font-mono text-xs leading-relaxed">
            {diffLines.map((line, idx) => (
              <div
                key={idx}
                className={cn(
                  'whitespace-pre-wrap break-words px-2 py-0.5',
                  line.kind === 'add' && 'bg-emerald-500/15 text-emerald-700 dark:text-emerald-300',
                  line.kind === 'del' && 'bg-rose-500/15 text-rose-700 dark:text-rose-300',
                )}
              >
                <span className="mr-2 select-none opacity-60">
                  {line.kind === 'add' ? '+' : line.kind === 'del' ? '-' : ' '}
                </span>
                {line.text}
              </div>
            ))}
          </pre>
        ) : isHtmlLike(file) || isSvgLike(file) ? (
          <iframe
            title={file.name}
            sandbox="allow-scripts"
            srcDoc={buildSandboxedSrcDoc(content, isSvgLike(file))}
            className="h-full w-full border-0 bg-white"
          />
        ) : isMarkdown(file) ? (
          <div className="p-4">
            <ChatMarkdown source={content} />
          </div>
        ) : isCsv(file) ? (
          <div className="overflow-auto p-3">
            <table className="w-full border-collapse text-xs">
              {csvRows.length > 0 ? (
                <>
                  <thead>
                    <tr className="border-b border-border bg-muted/60">
                      {csvRows[0].map((h, i) => (
                        <th key={i} className="px-2 py-1.5 text-left font-semibold">
                          {h}
                        </th>
                      ))}
                    </tr>
                  </thead>
                  <tbody>
                    {csvRows.slice(1).map((r, ri) => (
                      <tr key={ri} className="border-b border-border/60">
                        {r.map((c, ci) => (
                          <td key={ci} className="px-2 py-1">
                            {c}
                          </td>
                        ))}
                      </tr>
                    ))}
                  </tbody>
                </>
              ) : null}
            </table>
          </div>
        ) : (
          <pre className="p-4 font-mono text-xs leading-relaxed whitespace-pre-wrap break-words">{content}</pre>
        )}
      </div>
    </aside>
  )
}

function TabButton({
  active,
  onClick,
  icon,
  children,
}: {
  active: boolean
  onClick: () => void
  icon: React.ReactNode
  children: React.ReactNode
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      className={cn(
        'inline-flex h-7 items-center gap-1.5 rounded-md px-2.5 text-xs font-medium transition-colors',
        active ? 'bg-muted text-foreground' : 'text-muted-foreground hover:text-foreground',
      )}
    >
      {icon}
      {children}
    </button>
  )
}

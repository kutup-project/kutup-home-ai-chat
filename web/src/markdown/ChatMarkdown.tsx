// Rendered Markdown for assistant replies, adapted from Kutup's notes preview
// (MarkdownPreview.tsx): the same plugin chain and the same `prose` styling.
//
// - remark-gfm: tables, task lists, strikethrough, autolinks, footnotes.
// - remark-math + rehype-katex: `$inline$` and `$$block$$` math.
// - callouts.ts: `> [!NOTE]` / `> [!WARNING]` … callouts and `==highlights==`.
// - codeBlocks.ts: fence titles, line numbers, highlighted lines, copy button.
// - rehype-sanitize runs first: model output is untrusted.
// - rehype-highlight: syntax highlighting (highlight.js).
// - Mermaid fences render as diagrams; mermaid itself is loaded only when a
//   reply contains one (it is large).
//
// Unlike the notes preview there is no scroll sync, task lists are read-only,
// and single newlines stay soft breaks (models write CommonMark).

import { isValidElement, memo, useEffect, useId, useRef, useState } from 'react'
import type { ComponentProps, ReactElement, ReactNode } from 'react'
import ReactMarkdown from 'react-markdown'
import rehypeHighlight from 'rehype-highlight'
import rehypeKatex from 'rehype-katex'
import rehypeSanitize from 'rehype-sanitize'
import remarkGfm from 'remark-gfm'
import remarkMath from 'remark-math'
import { useTranslation } from 'react-i18next'
import {
  Bug, Check, CircleCheck, CircleHelp, ClipboardList, Copy, Flame, Info, List, Pencil, Quote, TriangleAlert, X, Zap,
  type LucideIcon,
} from 'lucide-react'
import 'katex/dist/katex.min.css'
import { cn } from '../ui/lib/cn'
import { calloutKind, remarkCallouts, remarkHighlight, type CalloutKind } from './callouts'
import { rehypeCodeLines, remarkCodeMeta, sanitizeSchema } from './codeBlocks'

/** The text inside rendered children (a code block's source). */
function textOf(node: ReactNode): string {
  if (typeof node === 'string' || typeof node === 'number') return String(node)
  if (Array.isArray(node)) return node.map(textOf).join('')
  if (isValidElement<{ children?: ReactNode }>(node)) return textOf(node.props.children)
  return ''
}

/** Obsidian's icon for each callout kind. */
const CALLOUT_ICONS: Record<CalloutKind, LucideIcon> = {
  note: Pencil, abstract: ClipboardList, info: Info, todo: CircleCheck, tip: Flame, success: Check,
  question: CircleHelp, warning: TriangleAlert, failure: X, danger: Zap, bug: Bug, example: List, quote: Quote,
}

const COPIED_MS = 1500

/**
 * A code block under a header bar: the fence's title, else its language, and a copy button
 * that never covers the code (long first lines stay readable on phones).
 */
function CodeBlock({ pre, label }: { pre: ComponentProps<'pre'>; label: string | null }) {
  const { t } = useTranslation()
  const preRef = useRef<HTMLPreElement>(null)
  const [copied, setCopied] = useState(false)
  useEffect(() => {
    if (!copied) return
    const timer = setTimeout(() => setCopied(false), COPIED_MS)
    return () => clearTimeout(timer)
  }, [copied])

  async function copy() {
    const code = preRef.current?.querySelector('code')
    if (!code) return
    try {
      await navigator.clipboard.writeText(code.innerText.replace(/\n$/, ''))
      setCopied(true)
    } catch {
      // no clipboard access (insecure context or denied): select by hand
    }
  }

  const rest: ComponentProps<'pre'> & { node?: unknown } = { ...pre }
  delete rest.node
  return (
    <div className="code-block">
      <div className="code-block-head">
        <span className="code-block-label">{label}</span>
        <button
          type="button"
          onClick={() => void copy()}
          aria-label={copied ? t('editor.code.copied') : t('editor.code.copy')}
          className="code-block-copy"
        >
          {copied ? <Check className="size-3.5" aria-hidden /> : <Copy className="size-3.5" aria-hidden />}
          {/* both words take the same place, so the bar never shifts */}
          <span className="code-block-copy-text" aria-hidden>
            <span className={copied ? 'invisible' : undefined}>{t('editor.code.copy')}</span>
            <span className={copied ? undefined : 'invisible'}>{t('editor.code.copied')}</span>
          </span>
        </button>
      </div>
      <pre ref={preRef} {...rest} />
    </div>
  )
}

type Mermaid = (typeof import('mermaid'))['default']
let mermaidPromise: Promise<Mermaid> | null = null
function loadMermaid(): Promise<Mermaid> {
  mermaidPromise ??= import('mermaid').then(({ default: m }) => {
    // diagram source comes from model output: keep mermaid's strict mode.
    // layout: the ELK engine (elkjs, EPL-2.0, ~1.4 MB) is left out of the build (vite.config.ts),
    // so dagre lays out every diagram, also one that asks for ELK.
    m.initialize({ startOnLoad: false, securityLevel: 'strict', theme: 'default', layout: 'dagre' })
    return m
  })
  return mermaidPromise
}

/** Renders a mermaid diagram into a real SVG node (no innerHTML). */
function MermaidBlock({ source, streaming }: { source: string; streaming: boolean }) {
  const id = `mmd-${useId().replace(/[:]/g, '_')}`
  const containerRef = useRef<HTMLDivElement>(null)
  const [err, setErr] = useState('')

  useEffect(() => {
    // half-written diagrams fail to parse: wait for the full reply
    if (streaming) return
    let cancelled = false
    void (async () => {
      try {
        const mermaid = await loadMermaid()
        const out = await mermaid.render(id, source)
        if (cancelled) return
        const doc = new DOMParser().parseFromString(out.svg, 'image/svg+xml')
        const svgEl = doc.documentElement
        if (svgEl.nodeName === 'parsererror') {
          setErr('mermaid output failed to parse')
          return
        }
        containerRef.current?.replaceChildren(svgEl)
        setErr('')
      } catch (e) {
        if (!cancelled) {
          setErr(e instanceof Error ? e.message : String(e))
          containerRef.current?.replaceChildren()
        }
      }
    })()
    return () => {
      cancelled = true
    }
  }, [source, id, streaming])

  if (streaming) return <pre className="whitespace-pre-wrap text-xs">{source}</pre>
  if (err) return <pre className="whitespace-pre-wrap text-xs text-destructive">Mermaid error: {err}</pre>
  return <div ref={containerRef} className="not-prose flex justify-center overflow-x-auto" />
}

function ChatMarkdownImpl({
  source,
  streaming = false,
  className,
}: {
  source: string
  /** The reply is still arriving (defers diagram rendering). */
  streaming?: boolean
  className?: string
}) {
  const { t } = useTranslation()
  const calloutLabel = (kind: CalloutKind) => t(`editor.callout.${kind}`)
  return (
    <div
      className={cn(
        'prose prose-sm max-w-none break-words',
        'prose-code:before:hidden prose-code:after:hidden',
        className,
      )}
    >
      <ReactMarkdown
        remarkPlugins={[remarkGfm, remarkMath, remarkCodeMeta, remarkHighlight, [remarkCallouts, { label: calloutLabel }]]}
        rehypePlugins={[[rehypeSanitize, sanitizeSchema], rehypeKatex, rehypeHighlight, rehypeCodeLines]}
        components={{
          div(props) {
            const rest: ComponentProps<'div'> & { node?: unknown; 'data-callout'?: string } = { ...props }
            delete rest.node
            const cls = typeof rest.className === 'string' ? rest.className : ''
            if (cls.split(' ').includes('callout-title')) {
              const Icon = CALLOUT_ICONS[calloutKind(rest['data-callout'] ?? 'note')]
              return (
                <div {...rest}>
                  <Icon className="callout-icon" aria-hidden />
                  <span>{rest.children}</span>
                </div>
              )
            }
            return <div {...rest} />
          },
          table(props) {
            // wide tables scroll on their own instead of squeezing every column on a phone
            const rest: ComponentProps<'table'> & { node?: unknown } = { ...props }
            delete rest.node
            return (
              <div className="table-scroll">
                <table {...rest} />
              </div>
            )
          },
          a(props) {
            const rest: ComponentProps<'a'> & { node?: unknown } = { ...props }
            delete rest.node
            return <a {...rest} target="_blank" rel="noopener noreferrer" />
          },
          pre(props) {
            const child = props.children as ReactNode | undefined
            if (isValidElement(child)) {
              const codeEl = child as ReactElement<{ className?: string; children?: ReactNode }>
              const cls = codeEl.props.className ?? ''
              if (cls.includes('language-mermaid')) {
                const src = textOf(codeEl.props.children).replace(/\n$/, '')
                return <MermaidBlock source={src} streaming={streaming} />
              }
              const title = (codeEl.props as Record<string, unknown>)['data-title']
              const lang = /(?:^|\s)language-([\w+#.-]+)/.exec(cls)?.[1] ?? null
              return <CodeBlock pre={props} label={typeof title === 'string' ? title : lang} />
            }
            return <pre {...props} />
          },
        }}
      >
        {source}
      </ReactMarkdown>
    </div>
  )
}

/** Re-renders only when the text changes (long chats stay fast while one reply streams). */
export const ChatMarkdown = memo(ChatMarkdownImpl)

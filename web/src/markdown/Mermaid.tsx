import { Check, Code2, Copy, Maximize2, Network } from 'lucide-react'
import { useEffect, useId, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Dialog, DialogContent, DialogDescription, DialogTitle } from '../ui/components/dialog'
import { useCopy } from './copy'

/**
 * A mermaid diagram as a card like a code block: a header (Diagram, show the
 * code, full size, copy the code) and the drawing on the card surface.
 *
 * Colours follow the page's theme (light, dark, darker) instead of mermaid's
 * fixed palettes: neutral greys from the theme tokens, as HuggingChat's
 * "neutral" look, and the diagram is drawn again when the theme changes.
 * A diagram fits the column (never larger than drawn); tapping it, or Full
 * size, shows it unscaled in a dialog that scrolls both ways, for wide
 * diagrams on a phone.
 */

type Mermaid = (typeof import('mermaid'))['default']
let mermaidPromise: Promise<Mermaid> | null = null
function loadMermaid(): Promise<Mermaid> {
  mermaidPromise ??= import('mermaid').then(({ default: m }) => m)
  return mermaidPromise
}

// initialize() is global: renders run one after another, each with the theme it was asked for
let queue: Promise<unknown> = Promise.resolve()
function render(id: string, source: string, dark: boolean): Promise<string> {
  const job = queue.then(async () => {
    const m = await loadMermaid()
    m.initialize({
      startOnLoad: false,
      // diagram source comes from model output: keep mermaid's strict mode
      securityLevel: 'strict',
      theme: 'base',
      themeVariables: themeVariables(dark),
      // the ELK engine (elkjs, EPL-2.0, ~1.4 MB) is left out of the build (vite.config.ts),
      // so dagre lays out every diagram, also one that asks for ELK
      layout: 'dagre',
    })
    return (await m.render(id, source)).svg
  })
  queue = job.catch(() => undefined)
  return job
}

type Rgb = [number, number, number]

/** Mermaid's colour maths needs rgb; the tokens are oklch. Read them through a 1×1 canvas. */
function themeVariables(dark: boolean): Record<string, string | boolean> {
  const root = getComputedStyle(document.documentElement)
  const canvas = document.createElement('canvas')
  canvas.width = canvas.height = 1
  const ctx = canvas.getContext('2d', { willReadFrequently: true })
  const token = (name: string) => root.getPropertyValue(name).trim()
  const surface = token('--card') || (dark ? '#111' : '#fff')
  const rgb = (css: string): Rgb => {
    if (!ctx) return dark ? [230, 230, 230] : [20, 20, 20]
    // flattened onto the card colour, so translucent tokens come out opaque
    ctx.globalCompositeOperation = 'copy'
    ctx.fillStyle = dark ? '#000' : '#fff'
    ctx.fillStyle = surface
    ctx.fillRect(0, 0, 1, 1)
    ctx.globalCompositeOperation = 'source-over'
    ctx.fillStyle = css
    ctx.fillRect(0, 0, 1, 1)
    const d = ctx.getImageData(0, 0, 1, 1).data
    return [d[0], d[1], d[2]]
  }
  const mix = (a: Rgb, b: Rgb, t: number): Rgb => a.map((v, i) => Math.round(v + (b[i] - v) * t)) as Rgb
  const hex = (c: Rgb) => `#${c.map((v) => v.toString(16).padStart(2, '0')).join('')}`

  const bg = rgb(surface)
  const fg = rgb(token('--foreground'))
  const primary = rgb(token('--primary'))
  const node = hex(mix(bg, fg, dark ? 0.1 : 0.05))
  const node2 = hex(mix(bg, fg, dark ? 0.17 : 0.1))
  const cluster = hex(mix(bg, fg, dark ? 0.045 : 0.025))
  const border = hex(mix(bg, fg, dark ? 0.42 : 0.35))
  const line = hex(mix(bg, fg, dark ? 0.62 : 0.55))
  const text = hex(fg)
  return {
    darkMode: dark,
    background: hex(bg),
    fontFamily: getComputedStyle(document.body).fontFamily,
    fontSize: '14px',
    // mermaid 12's default is a light grey glow, a halo on a dark page
    dropShadow: 'none',
    primaryColor: node,
    primaryTextColor: text,
    primaryBorderColor: border,
    secondaryColor: node2,
    secondaryTextColor: text,
    secondaryBorderColor: border,
    tertiaryColor: cluster,
    tertiaryTextColor: text,
    tertiaryBorderColor: border,
    mainBkg: node,
    nodeBorder: border,
    nodeTextColor: text,
    textColor: text,
    titleColor: text,
    lineColor: line,
    clusterBkg: cluster,
    clusterBorder: border,
    edgeLabelBackground: hex(bg),
    noteBkgColor: hex(mix(bg, primary, dark ? 0.2 : 0.1)),
    noteTextColor: text,
    noteBorderColor: hex(mix(bg, primary, 0.45)),
    actorBkg: node,
    actorBorder: border,
    actorTextColor: text,
    actorLineColor: line,
    signalColor: line,
    signalTextColor: text,
    labelBoxBkgColor: node,
    labelBoxBorderColor: border,
    labelTextColor: text,
    loopTextColor: text,
    activationBkgColor: node2,
    activationBorderColor: border,
    sequenceNumberColor: hex(bg),
  }
}

/** Whether the page is in a dark theme (.dark or .black on <html>), followed live. */
function useDarkPage(): boolean {
  const read = () => /\b(dark|black)\b/.test(document.documentElement.className)
  const [dark, setDark] = useState(read)
  useEffect(() => {
    const obs = new MutationObserver(() => setDark(read()))
    obs.observe(document.documentElement, { attributes: true, attributeFilter: ['class'] })
    return () => obs.disconnect()
  }, [])
  return dark
}

/** The diagram's own size, from its viewBox. */
function naturalSize(svg: SVGSVGElement): { w: number; h: number } | null {
  const vb = svg.viewBox?.baseVal
  return vb && vb.width > 0 ? { w: vb.width, h: vb.height } : null
}

export function MermaidBlock({ source, streaming }: { source: string; streaming: boolean }) {
  const { t } = useTranslation()
  const id = `mmd-${useId().replace(/[:]/g, '_')}`
  const dark = useDarkPage()
  const body = useRef<HTMLDivElement>(null)
  const [svg, setSvg] = useState<SVGSVGElement | null>(null)
  const [failed, setFailed] = useState<string | null>(null)
  const [showCode, setShowCode] = useState(false)
  const [full, setFull] = useState(false)
  const [copied, copy] = useCopy()

  useEffect(() => {
    // half-written diagrams fail to parse: wait for the full reply
    if (streaming) return
    let cancelled = false
    render(id, source, dark).then(
      (out) => {
        if (cancelled) return
        const el = new DOMParser().parseFromString(out, 'image/svg+xml').documentElement
        if (!(el instanceof SVGSVGElement)) {
          setFailed('mermaid output failed to parse')
          return
        }
        const size = naturalSize(el)
        el.removeAttribute('height')
        // fit the column, never larger than drawn
        el.style.width = '100%'
        if (size) el.style.maxWidth = `${Math.round(size.w)}px`
        setSvg(el)
        setFailed(null)
      },
      (e: unknown) => {
        if (!cancelled) setFailed(e instanceof Error ? e.message : String(e))
      },
    )
    return () => {
      cancelled = true
    }
  }, [source, id, streaming, dark])

  useEffect(() => {
    body.current?.replaceChildren(...(svg ? [svg] : []))
  }, [svg, showCode])

  const codeShown = showCode || streaming || failed !== null
  return (
    <div className="code-block diagram">
      <div className="code-block-head">
        <span className="code-block-label">{t('diagram.label')}</span>
        <span className="flex items-center gap-0.5">
          {!streaming && failed === null ? (
            <>
              <button
                type="button"
                className="code-block-copy"
                onClick={() => setShowCode((v) => !v)}
                aria-label={showCode ? t('diagram.showDiagram') : t('diagram.showCode')}
                title={showCode ? t('diagram.showDiagram') : t('diagram.showCode')}
              >
                {showCode ? <Network className="size-3.5" aria-hidden /> : <Code2 className="size-3.5" aria-hidden />}
              </button>
              <button
                type="button"
                className="code-block-copy"
                onClick={() => setFull(true)}
                disabled={!svg}
                aria-label={t('diagram.expand')}
                title={t('diagram.expand')}
              >
                <Maximize2 className="size-3.5" aria-hidden />
              </button>
            </>
          ) : null}
          <button
            type="button"
            className="code-block-copy"
            onClick={() => void copy(source)}
            aria-label={copied ? t('editor.code.copied') : t('editor.code.copy')}
            title={copied ? t('editor.code.copied') : t('editor.code.copy')}
          >
            {copied ? <Check className="size-3.5" aria-hidden /> : <Copy className="size-3.5" aria-hidden />}
          </button>
        </span>
      </div>
      {codeShown ? (
        <>
          {failed !== null ? (
            <p className="diagram-note">
              {t('diagram.failed')} <span className="font-mono">{failed}</span>
            </p>
          ) : streaming ? (
            <p className="diagram-note">{t('diagram.drawing')}</p>
          ) : null}
          <pre>
            <code>{source}</code>
          </pre>
        </>
      ) : (
        // a tap opens the full size view (the header's button does it for the keyboard)
        <div ref={body} className="diagram-body" onClick={() => svg && setFull(true)} />
      )}
      <Dialog open={full} onOpenChange={setFull}>
        <DialogContent className="w-[96vw] max-w-[96vw] gap-0 p-0 sm:max-w-[min(96vw,90rem)]">
          <DialogTitle className="px-4 pb-2 pt-4 text-sm font-medium">{t('diagram.label')}</DialogTitle>
          <DialogDescription className="sr-only">{t('diagram.expand')}</DialogDescription>
          <FullSize svg={svg} />
        </DialogContent>
      </Dialog>
    </div>
  )
}

/** The diagram unscaled in the dialog, scrolling both ways. */
function FullSize({ svg }: { svg: SVGSVGElement | null }) {
  const ref = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (!svg || !ref.current) return
    const clone = svg.cloneNode(true) as SVGSVGElement
    const size = naturalSize(clone)
    clone.style.width = size ? `${Math.round(size.w)}px` : ''
    clone.style.maxWidth = 'none'
    ref.current.replaceChildren(clone)
  }, [svg])
  return <div ref={ref} className="diagram-full" />
}

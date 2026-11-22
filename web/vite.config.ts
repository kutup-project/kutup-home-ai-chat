import { defineConfig, type Plugin } from 'vite'
import tailwindcss from '@tailwindcss/vite'
import react from '@vitejs/plugin-react'

/**
 * Keeps mermaid's ELK layout engine (elkjs, EPL-2.0, ~1.4 MB) out of the build.
 *
 * mermaid registers its layouts as lazily imported sibling chunks (`import("./dagre-….mjs")`,
 * `import("./elk-….mjs")`, …). The import of the ELK chunk is rewritten to the dagre chunk: both
 * export the same `render()`, so a diagram that asks for ELK is laid out by dagre
 * (ChatMarkdown.tsx also makes dagre the default). The build fails if mermaid's code no longer
 * looks like this or if elkjs ends up in the output anyway.
 */
function mermaidWithoutElk(): Plugin {
  const elkImport = /import\("\.\/elk-[\w-]+\.mjs"\)/g
  const dagreImport = /import\("\.\/dagre-[\w-]+\.mjs"\)/
  let replaced = false
  return {
    name: 'mermaid-without-elk',
    apply: 'build',
    enforce: 'pre',
    transform(code, id) {
      if (!/[\\/]mermaid[\\/]dist[\\/]/.test(id) || !code.includes('import("./elk-')) return null
      const dagre = dagreImport.exec(code)
      if (!dagre) this.error(`mermaid-without-elk: no dagre layout import next to the ELK one in ${id}`)
      replaced = true
      return { code: code.replace(elkImport, dagre[0]), map: null }
    },
    generateBundle(_options, bundle) {
      if (!replaced) this.error('mermaid-without-elk: mermaid no longer imports an elk-*.mjs layout chunk; update this plugin')
      for (const file of Object.values(bundle)) {
        const ids = file.type === 'chunk' ? file.moduleIds : []
        if (/(^|[\\/])elk/i.test(file.fileName) || ids.some((id) => /[\\/]elkjs[\\/]|[\\/]elk-[\w-]+\.mjs/.test(id))) {
          this.error(`mermaid-without-elk: ${file.fileName} still contains the ELK layout`)
        }
      }
    },
  }
}

// Dev: `pnpm dev` serves the frontend on :5173 and proxies /api and /auth to the Rust backend.
// Prod: `pnpm build` writes static files to dist/, served by kutup-ai-chat (static_dir) or any web server.
export default defineConfig({
  plugins: [mermaidWithoutElk(), tailwindcss(), react()],
  server: {
    port: 5173,
    proxy: {
      '/api': { target: 'http://127.0.0.1:18090', changeOrigin: false },
      '/auth': { target: 'http://127.0.0.1:18090', changeOrigin: false },
    },
  },
  build: {
    outDir: 'dist',
    sourcemap: false,
    chunkSizeWarningLimit: 1500,
    // Fonts are always files: Vite would inline the small KaTeX ones as data: URLs, which the
    // Content-Security-Policy (default-src 'self') refuses.
    assetsInlineLimit: (file) => (/\.(woff2?|ttf|otf)$/.test(file) ? false : undefined),
  },
})

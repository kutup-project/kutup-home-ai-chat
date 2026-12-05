import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import { BrowserRouter } from 'react-router-dom'
import { ThemeProvider } from 'next-themes'
import './ui/styles/fonts'
import './ui/styles/tokens.css'
import './ui/styles/sheet.css'
import './markdown/prose.css'
import './i18n'
import { App } from './App'
import { Toaster } from './ui/components/sonner'
import { TooltipProvider } from './ui/components/tooltip'

const root = document.getElementById('root')
if (!root) throw new Error('missing #root')
createRoot(root).render(
  <StrictMode>
    {/* Light / Dark / Darker / System via the `.dark` or `.black` class, as in Kutup */}
    <ThemeProvider
      attribute="class"
      themes={['light', 'dark', 'black']}
      defaultTheme="system"
      enableSystem
      disableTransitionOnChange
    >
      <TooltipProvider delayDuration={300}>
        <BrowserRouter>
          <App />
        </BrowserRouter>
        <Toaster />
      </TooltipProvider>
    </ThemeProvider>
  </StrictMode>,
)

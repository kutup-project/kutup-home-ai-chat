import * as DialogPrimitive from '@radix-ui/react-dialog'
import { Menu, X } from 'lucide-react'
import { createContext, useContext, useEffect, useMemo, useState, type DragEvent, type ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import { NavLink, useLocation } from 'react-router-dom'
import { cn } from '../lib/cn'
import { BrandLockup } from './brand'
import { Button } from './button'
import { Spine } from './spine'

/**
 * The frame every Kutup app shares (Proton's PrivateAppContainer, asec's
 * chrome): a sidebar on its own chrome palette (white in light, ink in
 * dark), and a content column with a thin header.
 *
 * Sidebar, top to bottom: the brand lockup, the app's primary action
 * ("New"), its navigation, and a footer slot (the storage meter in Drive).
 * It holds only what is always there, so it can be used without looking.
 * The header carries the app's search (or a title) on the left and the
 * account-wide controls on the right: the app switcher, then the user menu,
 * where Google and Microsoft put them.
 *
 * Below `md` (or `lg`, see `compactBelow`) the sidebar becomes a slide-in
 * sheet opened from the header; it closes itself on navigation. A page that
 * brings its own bar can take the whole screen there: `phoneHeader` false
 * hides the header, and the page opens the sheet through `useShellNav`.
 * `sheetBody` adds the app's own content to the sheet (Chat's conversation
 * list, which has no pane of its own on a narrow screen).
 */
export interface AppShellProps {
  /** The app's short name next to the logo: "Drive", "Chat", "Account". */
  appName: string
  switcher?: ReactNode
  primaryAction?: ReactNode
  nav: ReactNode
  sidebarFooter?: ReactNode
  headerStart?: ReactNode
  headerEnd?: ReactNode
  /** Content edge to edge (Drive's file list); pages are padded otherwise. */
  flush?: boolean
  /** Shown above the content, under the header: the account's state (HeadStateBanner). */
  banner?: ReactNode
  /** Show the header on phones too (default). False: the page has its own bar there. */
  phoneHeader?: boolean
  /** Where the sidebar becomes a sheet: below `md` (default) or below `lg`. */
  compactBelow?: 'md' | 'lg'
  /** More content in the sheet, under the navigation; it takes the remaining height. */
  sheetBody?: ReactNode
  children: ReactNode
}

/** Opens and closes the navigation sheet from a page's own bar. Outside a shell: no-ops. */
export interface ShellNav {
  openNavigation: () => void
  closeNavigation: () => void
}

const ShellNavContext = createContext<ShellNav>({ openNavigation: () => {}, closeNavigation: () => {} })

export function useShellNav(): ShellNav {
  return useContext(ShellNavContext)
}

function SidebarContent({
  appName,
  primaryAction,
  nav,
  sidebarFooter,
  extra,
}: Pick<AppShellProps, 'appName' | 'primaryAction' | 'nav' | 'sidebarFooter'> & { extra?: ReactNode }) {
  const { t } = useTranslation()
  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex h-14 shrink-0 items-center px-4">
        <BrandLockup app={appName} />
      </div>
      {primaryAction ? <div className="px-3 pb-3 pt-1">{primaryAction}</div> : null}
      <nav
        aria-label={t('shell.navigation')}
        className={cn('px-2 py-1', extra ? 'shrink-0' : 'min-h-0 flex-1 overflow-y-auto')}
      >
        <ul className="space-y-0.5">{nav}</ul>
      </nav>
      {extra ? <div className="mt-1 flex min-h-0 flex-1 flex-col border-t border-chrome-border">{extra}</div> : null}
      {sidebarFooter ? (
        <div className="shrink-0 border-t border-chrome-border px-3 py-3">{sidebarFooter}</div>
      ) : null}
    </div>
  )
}

export function AppShell(props: AppShellProps) {
  const { t } = useTranslation()
  const [sheetOpen, setSheetOpen] = useState(false)
  const location = useLocation()
  const lg = props.compactBelow === 'lg'
  const nav = useMemo<ShellNav>(
    () => ({ openNavigation: () => setSheetOpen(true), closeNavigation: () => setSheetOpen(false) }),
    [],
  )

  useEffect(() => {
    setSheetOpen(false)
  }, [location.pathname])

  return (
    <ShellNavContext.Provider value={nav}>
      <div className="flex min-h-svh bg-background">
        <aside
          className={cn(
            'sticky top-0 hidden h-svh w-64 shrink-0 border-r border-chrome-border bg-chrome text-chrome-foreground',
            lg ? 'lg:block' : 'md:block',
          )}
        >
          <SidebarContent {...props} />
        </aside>

        <DialogPrimitive.Root open={sheetOpen} onOpenChange={setSheetOpen}>
          <DialogPrimitive.Portal>
            <DialogPrimitive.Overlay
              className={cn(
                'sheet-overlay fixed inset-0 z-40 bg-black/40',
                lg ? 'lg:hidden' : 'md:hidden',
              )}
            />
            <DialogPrimitive.Content
              className={cn(
                'sheet-panel fixed inset-y-0 left-0 z-50 w-[85vw] max-w-80 rounded-r-2xl bg-chrome pt-[env(safe-area-inset-top)] text-chrome-foreground shadow-xl focus:outline-none',
                lg ? 'lg:hidden' : 'md:hidden',
              )}
            >
              <DialogPrimitive.Title className="sr-only">{t('shell.navigation')}</DialogPrimitive.Title>
              <DialogPrimitive.Description className="sr-only">
                {t('shell.navigationDescription')}
              </DialogPrimitive.Description>
              <SidebarContent {...props} extra={props.sheetBody} />
              <DialogPrimitive.Close asChild>
                <Button
                  variant="chrome"
                  size="icon"
                  className="absolute right-2 top-[calc(0.625rem+env(safe-area-inset-top))]"
                  aria-label={t('common.close')}
                >
                  <X />
                </Button>
              </DialogPrimitive.Close>
            </DialogPrimitive.Content>
          </DialogPrimitive.Portal>
        </DialogPrimitive.Root>

        <div className="flex min-w-0 flex-1 flex-col">
          <header
            className={cn(
              'sticky top-0 z-30 h-14 shrink-0 items-center gap-2 border-b border-border bg-background/95 px-3 backdrop-blur-sm',
              lg ? 'lg:flex lg:px-6' : 'md:flex md:px-6',
              props.phoneHeader === false ? 'hidden' : 'flex',
            )}
          >
            <Button
              variant="ghost"
              size="icon"
              className={lg ? 'lg:hidden' : 'md:hidden'}
              aria-label={t('shell.openNavigation')}
              onClick={() => setSheetOpen(true)}
            >
              <Menu />
            </Button>
            <div className="min-w-0 flex-1">{props.headerStart}</div>
            <div className="flex shrink-0 items-center gap-1">
              {props.switcher}
              {props.headerEnd}
            </div>
          </header>
          {props.banner}
          <main className={cn('min-w-0 flex-1', !props.flush && 'px-4 py-6 md:px-8 md:py-8')}>
            {props.children}
          </main>
        </div>
      </div>
    </ShellNavContext.Provider>
  )
}

/**
 * One sidebar entry. The active entry gets the chrome accent and the ice
 * spine; `end` matches exactly (for an index route like "/").
 */
/** Something that may be dropped on a sidebar link (mail on a folder). */
export interface SidebarDrop {
  /** Whether a drag carrying these types can land here. */
  accepts: (types: readonly string[]) => boolean
  onDrop: (data: DataTransfer) => void
}

export function SidebarNavLink({
  to,
  icon,
  label,
  end,
  trailing,
  drop,
}: {
  to: string
  icon: ReactNode
  label: string
  end?: boolean
  trailing?: ReactNode
  drop?: SidebarDrop
}) {
  const [over, setOver] = useState(false)
  const dropProps = drop
    ? {
        onDragOver: (e: DragEvent<HTMLLIElement>) => {
          if (!drop.accepts(e.dataTransfer.types)) return
          e.preventDefault()
          e.dataTransfer.dropEffect = 'move'
          setOver(true)
        },
        onDragLeave: () => setOver(false),
        onDrop: (e: DragEvent<HTMLLIElement>) => {
          setOver(false)
          if (!drop.accepts(e.dataTransfer.types)) return
          e.preventDefault()
          drop.onDrop(e.dataTransfer)
        },
      }
    : {}
  return (
    <li {...dropProps}>
      <NavLink
        to={to}
        end={end}
        className={({ isActive }) =>
          cn(
            'relative flex h-9 items-center gap-3 rounded-md px-3 text-sm transition-colors',
            over && 'ring-2 ring-chrome-active',
            'focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-chrome-active',
            '[&_svg]:size-4 [&_svg]:shrink-0',
            isActive
              ? 'bg-chrome-accent font-medium text-chrome-foreground'
              : 'text-chrome-muted hover:bg-chrome-accent/60 hover:text-chrome-foreground',
          )
        }
      >
        {({ isActive }) => (
          <>
            {isActive ? <Spine tone="chrome" /> : null}
            {icon}
            <span className="min-w-0 flex-1 truncate">{label}</span>
            {trailing}
          </>
        )}
      </NavLink>
    </li>
  )
}

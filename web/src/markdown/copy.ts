import { useEffect, useState } from 'react'

const COPIED_MS = 1500

/** Copies text to the clipboard; `copied` is true for a moment after it worked. */
export function useCopy(): [copied: boolean, copy: (text: string) => Promise<void>] {
  const [copied, setCopied] = useState(false)
  useEffect(() => {
    if (!copied) return
    const timer = setTimeout(() => setCopied(false), COPIED_MS)
    return () => clearTimeout(timer)
  }, [copied])
  const copy = async (text: string) => {
    try {
      await navigator.clipboard.writeText(text)
      setCopied(true)
    } catch {
      // no clipboard access (insecure context or denied): select by hand
    }
  }
  return [copied, copy]
}

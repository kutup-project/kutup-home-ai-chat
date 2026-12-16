import i18n, { locale } from './i18n'
import type {
  FeedbackDetails,
  FeedbackItem,
  FeedbackKind,
  FileSummary,
  FileVersionInfo,
  Project,
  ProjectDetail,
  ProjectFile,
  SearchHit,
  Compaction,
  AdminUser,
  Conversation,
  ConversationDetail,
  Me,
  Message,
  Limits,
  Models,
  ToolStep,
  MyUsage,
  UserLimits,
} from './types'
import type { AppList } from './ui/components/app-switcher'

export class ApiError extends Error {
  constructor(
    readonly status: number,
    message: string,
    /** The server's stable code (`errors.<code>` in the locale files), when it sent one. */
    readonly code: string | undefined,
    /** The server's own English wording. */
    readonly raw: string = message,
  ) {
    super(message)
  }
}

/** A refusal as the server sends it: in responses and in a reply stream's `error` event. */
export interface ServerError {
  error?: string
  code?: string
  params?: Record<string, unknown>
}

/** The server's refusal in the reader's language: by code, else its English text. */
export function serverMessage({ error, code, params }: ServerError, fallback = ''): string {
  const text = error ?? fallback
  if (code === 'limit') return limitMessage(params ?? {})
  const key = `errors.${code}`
  return code && i18n.exists(key) ? i18n.t(key, { ...params, detail: text }) : text
}

async function request<T>(method: string, path: string, body?: unknown): Promise<T> {
  const res = await fetch(`/api${path}`, {
    method,
    credentials: 'same-origin',
    headers: body === undefined ? undefined : { 'Content-Type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
  })
  if (!res.ok) throw await toError(res)
  if (res.status === 204 || res.status === 202) return undefined as T
  return (await res.json()) as T
}

async function toError(res: Response): Promise<ApiError> {
  let data: ServerError = {}
  try {
    data = (await res.json()) as ServerError
  } catch {
    // not JSON
  }
  const text = data.error ?? `HTTP ${res.status}`
  return new ApiError(res.status, serverMessage(data, text), data.code, text)
}

export const api = {
  me: () => request<Me>('GET', '/me'),
  login: (username: string, password: string) =>
    request<void>('POST', '/login', { username, password }),
  /** Ends the session; `redirect` is where to go next to end the sign-in provider's session too. */
  logout: () => request<{ redirect: string | null }>('POST', '/logout'),
  changePassword: (current: string, next: string) =>
    request<void>('POST', '/me/password', { current, new: next }),
  /** Starts linking the signed-in user to their provider account; go to `url` next. */
  /** The app switcher's list; empty without a linked Kutup account. */
  apps: () => request<AppList>('GET', '/apps'),
  startKutupLink: () => request<{ url: string }>('POST', '/me/kutup-link'),
  models: () => request<Models>('GET', '/models'),

  conversations: () => request<Conversation[]>('GET', '/conversations'),
  sendFeedback: (f: { kind: FeedbackKind; message: string; details?: FeedbackDetails }) =>
    request<void>('POST', '/feedback', f),
  search: (q: string) => request<SearchHit[]>('GET', `/search?q=${encodeURIComponent(q)}`),
  conversation: (id: string) => request<ConversationDetail>('GET', `/conversations/${id}`),
  createConversation: (model?: string, project_id?: string) =>
    request<Conversation>('POST', '/conversations', { model, project_id }),
  updateConversation: (
    id: string,
    patch: { title?: string; model?: string; system_prompt?: string | null; project_id?: string | null },
  ) => request<Conversation>('PATCH', `/conversations/${id}`, patch),
  deleteConversation: (id: string) => request<void>('DELETE', `/conversations/${id}`),
  stop: (id: string) => request<void>('POST', `/conversations/${id}/stop`),
  compact: (id: string, focus: string) =>
    request<{ compaction: Compaction | null }>('POST', `/conversations/${id}/compact`, { focus }),
  exportUrl: (id: string) => `/api/conversations/${id}/export`,

  listFiles: (conversationId: string) => request<FileSummary[]>('GET', `/conversations/${conversationId}/files`),
  uploadFiles: async (conversationId: string, files: File[]): Promise<FileSummary[]> => {
    const form = new FormData()
    for (const f of files) form.append('file', f, f.name)
    const res = await fetch(`/api/conversations/${conversationId}/files`, {
      method: 'POST',
      credentials: 'same-origin',
      body: form,
    })
    if (!res.ok) throw await toError(res)
    return (await res.json()) as FileSummary[]
  },
  listFileVersions: (fileId: string) => request<FileVersionInfo[]>('GET', `/files/${fileId}/versions`),
  deleteFile: (fileId: string) => request<void>('DELETE', `/files/${fileId}`),
  fileUrl: (fileId: string, opts?: { version?: number; download?: boolean }) => {
    const params = new URLSearchParams()
    if (opts?.version !== undefined) params.set('version', String(opts.version))
    if (opts?.download) params.set('download', '1')
    const qs = params.toString()
    return `/api/files/${fileId}${qs ? `?${qs}` : ''}`
  },
  fileText: async (fileId: string, version?: number): Promise<string> => {
    const qs = version !== undefined ? `?version=${version}` : ''
    const res = await fetch(`/api/files/${fileId}${qs}`, { credentials: 'same-origin' })
    if (!res.ok) throw await toError(res)
    return await res.text()
  },
  ocrFile: (fileId: string) => request<{ text: string }>('POST', `/files/${fileId}/ocr`),
  transcribeAudio: async (blob: Blob, filename = 'recording.webm'): Promise<{ text: string }> => {
    const form = new FormData()
    form.append('file', blob, filename)
    const res = await fetch('/api/audio/transcriptions', {
      method: 'POST',
      credentials: 'same-origin',
      body: form,
    })
    if (!res.ok) throw await toError(res)
    return (await res.json()) as { text: string }
  },
  speakText: async (text: string): Promise<Blob> => {
    const res = await fetch('/api/audio/speech', {
      method: 'POST',
      credentials: 'same-origin',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ text, format: 'mp3' }),
    })
    if (!res.ok) throw await toError(res)
    return await res.blob()
  },

  projects: () => request<Project[]>('GET', '/projects'),
  project: (id: string) => request<ProjectDetail>('GET', `/projects/${id}`),
  createProject: (body: { name: string; instructions?: string }) =>
    request<Project>('POST', '/projects', body),
  updateProject: (id: string, patch: { name?: string; instructions?: string | null }) =>
    request<Project>('PATCH', `/projects/${id}`, patch),
  deleteProject: (id: string) => request<void>('DELETE', `/projects/${id}`),
  uploadProjectFiles: async (projectId: string, files: File[]): Promise<ProjectFile[]> => {
    const form = new FormData()
    for (const f of files) form.append('file', f, f.name)
    const res = await fetch(`/api/projects/${projectId}/files`, {
      method: 'POST',
      credentials: 'same-origin',
      body: form,
    })
    if (!res.ok) throw await toError(res)
    return (await res.json()) as ProjectFile[]
  },
  deleteProjectFile: (fileId: string) => request<void>('DELETE', `/project-files/${fileId}`),
  projectFileUrl: (fileId: string, download = false) =>
    `/api/project-files/${fileId}${download ? '?download=1' : ''}`,

  myUsage: () => request<MyUsage>('GET', '/me/usage'),

  users: () => request<AdminUser[]>('GET', '/admin/users'),
  defaultLimits: () => request<Limits>('GET', '/admin/limits'),
  setDefaultLimits: (l: Limits) => request<Limits>('PUT', '/admin/limits', l),
  userLimits: (id: number) => request<UserLimits>('GET', `/admin/users/${id}/limits`),
  setUserLimits: (id: number, l: Limits) => request<void>('PUT', `/admin/users/${id}/limits`, l),
  clearUserLimits: (id: number) => request<void>('DELETE', `/admin/users/${id}/limits`),
  createUser: (username: string, password: string, is_admin: boolean) =>
    request<AdminUser>('POST', '/admin/users', { username, password, is_admin }),
  updateUser: (id: number, patch: { is_admin?: boolean; disabled?: boolean; password?: string }) =>
    request<AdminUser>('PATCH', `/admin/users/${id}`, patch),
  deleteUser: (id: number) => request<void>('DELETE', `/admin/users/${id}`),
  /** Links a user to the provider account with this subject (its stable ID). */
  linkUserKutup: (id: number, subject: string) => request<void>('PUT', `/admin/users/${id}/kutup-link`, { subject }),
  unlinkUserKutup: (id: number) => request<void>('DELETE', `/admin/users/${id}/kutup-link`),
  feedback: (status: 'open' | 'resolved') => request<FeedbackItem[]>('GET', `/admin/feedback?status=${status}`),
  resolveFeedback: (id: number, resolution: 'done' | 'dismissed') =>
    request<void>('POST', `/admin/feedback/${id}/resolve`, { resolution }),
  deleteFeedback: (id: number) => request<void>('DELETE', `/admin/feedback/${id}`),
}

export interface StreamHandlers {
  user?: (d: { message: Message; conversation: Conversation }) => void
  delta?: (d: { t: string }) => void
  reasoning?: (d: { t: string }) => void
  queued?: (d: { position: number | null }) => void
  tool_start?: (d: { id: string; name: string; input: string }) => void
  tool_end?: (d: { step: ToolStep }) => void
  files_updated?: (d: Record<string, never>) => void
  done?: (d: { message: Message }) => void
  /** The model's title for a new chat (may arrive before or after `done`). */
  title?: (d: { conversation: Conversation }) => void
  compaction_start?: (d: Record<string, never>) => void
  compaction?: (d: { compaction: Compaction }) => void
  compaction_failed?: (d: { error: string }) => void
  error?: (d: ServerError) => void
}

/** Sends a message and reads the server-sent events of the reply until the stream ends. */
export async function sendMessage(
  conversationId: string,
  body: { content: string; replace_from?: number; tools?: boolean; file_ids?: string[] },
  handlers: StreamHandlers,
): Promise<void> {
  const res = await fetch(`/api/conversations/${conversationId}/messages`, {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
  })
  if (!res.ok || !res.body) throw await toError(res)

  const reader = res.body.pipeThrough(new TextDecoderStream()).getReader()
  let buf = ''
  for (;;) {
    const { value, done } = await reader.read()
    if (done) break
    buf += value.replace(/\r\n/g, '\n')
    let sep: number
    while ((sep = buf.indexOf('\n\n')) >= 0) {
      dispatch(buf.slice(0, sep), handlers)
      buf = buf.slice(sep + 2)
    }
  }
}

function dispatch(raw: string, handlers: StreamHandlers) {
  let name = 'message'
  const data: string[] = []
  for (const line of raw.split('\n')) {
    if (line.startsWith('event:')) name = line.slice(6).trim()
    else if (line.startsWith('data:')) data.push(line.slice(5).replace(/^ /, ''))
  }
  if (!data.length) return // keep-alive comment
  const handler = handlers[name as keyof StreamHandlers] as ((d: unknown) => void) | undefined
  handler?.(JSON.parse(data.join('\n')))
}

/** "You reached your daily token limit (50,000). You can send again after 14:05." */
function limitMessage(params: Record<string, unknown>): string {
  const d = params as { window?: string; kind?: string; limit?: number; retry_at?: number }
  const loc = locale()
  const when = d.retry_at
    ? new Date(d.retry_at * 1000).toLocaleString(loc, { weekday: 'short', hour: '2-digit', minute: '2-digit' })
    : ''
  return i18n.t('errors.limit', {
    what: i18n.t(`usage.limitName.${d.window}.${d.kind}`),
    limit: (d.limit ?? 0).toLocaleString(loc),
    when,
  })
}


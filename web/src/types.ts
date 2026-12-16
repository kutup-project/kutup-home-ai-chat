export interface SessionUser {
  id: number
  username: string
  is_admin: boolean
}

export interface Me {
  user: SessionUser
  /** "Sign in with Kutup", when the server has it: its name, and whether this user is linked. */
  kutup: { label: string; linked: boolean } | null
  default_model: string
  version: string
  /** Web tools (search / fetch) are configured on the server. */
  tools: boolean
  /** File upload and workspace tools are configured on the server. */
  files?: boolean
  /** Speech-to-text (microphone voice input) is configured on the server. */
  stt?: boolean
  /** Text-to-speech (listen to replies) is configured on the server. */
  tts?: boolean
  /** Vision OCR is configured on the server. */
  ocr?: boolean
}

export interface Conversation {
  /** Random public id, used in the chat's address. */
  id: string
  title: string
  model: string
  system_prompt: string | null
  project_id?: string | null
  project_name?: string | null
  created_at: number
  updated_at: number
}

export interface Project {
  id: string
  name: string
  instructions: string | null
  file_count: number
  conversation_count: number
  created_at: number
  updated_at: number
}

export interface ProjectFile {
  id: string
  name: string
  mime_type: string
  size_bytes: number
  is_image: boolean
  is_text: boolean
  created_at: number
  updated_at: number
}

export interface ProjectDetail {
  project: Project
  files: ProjectFile[]
  conversations: Conversation[]
}

export type MessageStatus = 'done' | 'stopped' | 'error'

export interface Message {
  id: number
  role: 'user' | 'assistant'
  content: string
  reasoning: string | null
  model: string | null
  status: MessageStatus
  error: string | null
  prompt_tokens: number | null
  completion_tokens: number | null
  created_at: number
  tools: ToolStep[] | null
  context_tokens: number | null
}

export interface ToolSource {
  title: string
  url: string
}

/** One tool call made while generating a reply. */
export interface ToolStep {
  id: string
  name: 'web_search' | 'web_fetch' | 'pdf_pages' | string
  input: string
  ok: boolean
  summary: string
  sources?: ToolSource[]
}

/** The older part of a chat replaced (for the model) by a summary. */
export interface Compaction {
  id: number
  upto_message_id: number
  summary: string
  tokens_before: number
  tokens_after: number
  auto: boolean
  created_at: number
}

export type ContextPartKey = 'system' | 'tools' | 'summary' | 'user' | 'assistant' | 'files' | 'overhead'

export interface ContextPart {
  key: ContextPartKey
  tokens: number
  count?: number
}

/** What fills the model's context (estimates, calibrated by the last reply's real count). */
export interface ContextInfo {
  parts: ContextPart[]
  used: number
  window: number
  /** Automatic compaction happens above this. */
  threshold: number
  /** Real context size of the newest reply, if known. */
  measured: number | null
}

export interface FileSummary {
  id: string
  name: string
  mime_type: string
  version: number
  size_bytes: number
  source: string
  is_image: boolean
  is_text: boolean
  created_at: number
  updated_at: number
}

export interface FileVersionInfo {
  version: number
  size_bytes: number
  source: string
  created_at: number
}

export interface ConversationDetail {
  conversation: Conversation
  messages: Message[]
  files?: FileSummary[]
  generating: boolean
  compactions: Compaction[]
  context: ContextInfo
}

export interface AdminUser {
  id: number
  username: string
  is_admin: boolean
  disabled: boolean
  created_at: number
  last_login_at: number | null
  conversations: number
  prompt_tokens: number
  completion_tokens: number
  tokens_24h: number
  has_limits: boolean
  /** Linked to an account at the sign-in provider. */
  kutup_linked: boolean
}

export interface Models {
  models: string[]
  default: string
}

export type Window = 'hour' | 'day' | 'week' | 'month'
export const WINDOWS: Window[] = ['hour', 'day', 'week', 'month']

/** A limit profile; null = no limit (defaults) or "use the default" (user override). */
export interface Limits {
  unlimited: boolean
  hour_tokens: number | null
  day_tokens: number | null
  week_tokens: number | null
  month_tokens: number | null
  hour_messages: number | null
  day_messages: number | null
  week_messages: number | null
  month_messages: number | null
  max_output_tokens: number | null
}

export interface WindowUsage {
  tokens: number
  messages: number
}

export type Usage = Record<Window, WindowUsage>

export interface MyUsage {
  unlimited: boolean
  limits: Limits
  usage: Usage
}

export interface UserLimits {
  override: Limits | null
  effective: { unlimited: boolean; limits: Limits }
  usage: Usage
  is_admin: boolean
}

export const emptyLimits = (): Limits => ({
  unlimited: false,
  hour_tokens: null,
  day_tokens: null,
  week_tokens: null,
  month_tokens: null,
  hour_messages: null,
  day_messages: null,
  week_messages: null,
  month_messages: null,
  max_output_tokens: null,
})

/** One full-text search hit (snippet marks: \u0002 … \u0003). */
export interface SearchHit {
  conversation_id: string
  title: string
  message_id: number
  role: 'user' | 'assistant'
  created_at: number
  snippet: string
}

export type FeedbackKind = 'bug' | 'feature' | 'other'

/** What the feedback form may add; each is shown to the sender first. */
export interface FeedbackDetails {
  version?: string
  browser?: string
  language?: string
  screen?: string
}

export interface FeedbackItem {
  id: number
  user_id: number | null
  username: string | null
  kind: FeedbackKind
  message: string
  details: FeedbackDetails | null
  created_at: number
  resolved_at: number | null
  resolution: 'done' | 'dismissed' | null
}

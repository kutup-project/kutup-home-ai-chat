import { useCallback, useEffect, useRef, useState } from 'react'
import { Link, useNavigate, useParams } from 'react-router-dom'
import { ArrowLeft, Download, FileText, FolderKanban, Image as ImageIcon, MessageSquare, Plus, Trash2, Upload } from 'lucide-react'
import { toast } from 'sonner'
import { useTranslation } from 'react-i18next'
import { useConversations, useSession } from '../App'
import { api } from '../api'
import type { Project, ProjectDetail } from '../types'
import { Button } from '../ui/components/button'
import { Input } from '../ui/components/input'
import { Textarea } from '../ui/components/textarea'

export function ProjectsPage() {
  const { id } = useParams<{ id?: string }>()
  if (id) return <ProjectDetailView projectId={id} />
  return <ProjectListView />
}

function ProjectListView() {
  const { t } = useTranslation()
  const navigate = useNavigate()
  const [projects, setProjects] = useState<Project[]>([])
  const [loading, setLoading] = useState(true)
  const [name, setName] = useState('')
  const [creating, setCreating] = useState(false)

  const load = useCallback(async () => {
    try {
      setProjects(await api.projects())
    } catch (e) {
      toast.error(e instanceof Error ? e.message : t('projects.loadFailed'))
    } finally {
      setLoading(false)
    }
  }, [t])

  useEffect(() => {
    void load()
  }, [load])

  const create = async (e: React.FormEvent) => {
    e.preventDefault()
    const trimmed = name.trim()
    if (!trimmed) return
    setCreating(true)
    try {
      const p = await api.createProject({ name: trimmed })
      setName('')
      navigate(`/p/${p.id}`)
    } catch (err) {
      toast.error(err instanceof Error ? err.message : t('projects.createFailed'))
    } finally {
      setCreating(false)
    }
  }

  return (
    <div className="mx-auto max-w-4xl space-y-6 p-4 md:p-6">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="font-display text-2xl font-semibold">{t('projects.title')}</h1>
          <p className="text-sm text-muted-foreground">{t('projects.description')}</p>
        </div>
      </div>

      <form onSubmit={(e) => void create(e)} className="flex gap-2">
        <Input
          value={name}
          onChange={(e) => setName(e.target.value)}
          placeholder={t('projects.newPlaceholder')}
          className="max-w-sm"
        />
        <Button type="submit" disabled={creating || !name.trim()}>
          <Plus className="size-4" />
          {t('projects.create')}
        </Button>
      </form>

      {loading ? (
        <p className="text-sm text-muted-foreground">{t('common.loading')}</p>
      ) : projects.length === 0 ? (
        <div className="rounded-xl border border-dashed border-border p-8 text-center">
          <FolderKanban className="mx-auto mb-2 size-8 text-muted-foreground" />
          <p className="text-sm text-muted-foreground">{t('projects.empty')}</p>
        </div>
      ) : (
        <div className="grid gap-3 sm:grid-cols-2">
          {projects.map((p) => (
            <Link
              key={p.id}
              to={`/p/${p.id}`}
              className="group flex flex-col gap-2 rounded-xl border border-border bg-card p-4 transition-colors hover:border-foreground/25 hover:bg-muted/40"
            >
              <div className="flex items-center gap-2">
                <FolderKanban className="size-4 shrink-0 text-primary" />
                <span className="truncate font-display text-base font-semibold">{p.name}</span>
              </div>
              {p.instructions ? (
                <p className="line-clamp-2 text-xs text-muted-foreground">{p.instructions}</p>
              ) : null}
              <div className="mt-auto flex items-center gap-3 pt-1 text-xs text-muted-foreground">
                <span>{t('projects.fileCount', { count: p.file_count })}</span>
                <span>·</span>
                <span>{t('projects.chatCount', { count: p.conversation_count })}</span>
              </div>
            </Link>
          ))}
        </div>
      )}
    </div>
  )
}

function ProjectDetailView({ projectId }: { projectId: string }) {
  const { t } = useTranslation()
  const me = useSession()
  const { upsert } = useConversations()
  const navigate = useNavigate()
  const [detail, setDetail] = useState<ProjectDetail | null>(null)
  const [loading, setLoading] = useState(true)
  const [name, setName] = useState('')
  const [instructions, setInstructions] = useState('')
  const [saving, setSaving] = useState(false)
  const [uploading, setUploading] = useState(false)
  const fileInput = useRef<HTMLInputElement>(null)

  const load = useCallback(async () => {
    try {
      const d = await api.project(projectId)
      setDetail(d)
      setName(d.project.name)
      setInstructions(d.project.instructions ?? '')
    } catch (e) {
      toast.error(e instanceof Error ? e.message : t('projects.loadFailed'))
      navigate('/projects', { replace: true })
    } finally {
      setLoading(false)
    }
  }, [projectId, navigate, t])

  useEffect(() => {
    void load()
  }, [load])

  const save = async () => {
    if (!detail) return
    setSaving(true)
    try {
      const p = await api.updateProject(detail.project.id, {
        name: name.trim(),
        instructions: instructions.trim() ? instructions : null,
      })
      setDetail((d) => (d ? { ...d, project: p } : d))
      toast.success(t('projects.saved'))
    } catch (e) {
      toast.error(e instanceof Error ? e.message : t('projects.saveFailed'))
    } finally {
      setSaving(false)
    }
  }

  const removeProject = async () => {
    if (!detail || !window.confirm(t('projects.deleteConfirm', { name: detail.project.name }))) return
    try {
      await api.deleteProject(detail.project.id)
      toast.success(t('projects.deleted'))
      navigate('/projects', { replace: true })
    } catch (e) {
      toast.error(e instanceof Error ? e.message : t('projects.deleteFailed'))
    }
  }

  const startChat = async () => {
    if (!detail) return
    try {
      const c = await api.createConversation(undefined, detail.project.id)
      upsert(c)
      navigate(`/c/${c.id}`)
    } catch (e) {
      toast.error(e instanceof Error ? e.message : t('thread.sendFailed'))
    }
  }

  const upload = async (files: File[]) => {
    if (!detail || files.length === 0) return
    setUploading(true)
    try {
      await api.uploadProjectFiles(detail.project.id, files)
      await load()
      toast.success(t('projects.filesUploaded'))
    } catch (e) {
      toast.error(e instanceof Error ? e.message : t('projects.uploadFailed'))
    } finally {
      setUploading(false)
    }
  }

  const removeFile = async (fileId: string) => {
    try {
      await api.deleteProjectFile(fileId)
      setDetail((d) => (d ? { ...d, files: d.files.filter((f) => f.id !== fileId) } : d))
    } catch (e) {
      toast.error(e instanceof Error ? e.message : t('files.deleteFailed'))
    }
  }

  if (loading || !detail) {
    return <p className="p-6 text-sm text-muted-foreground">{t('common.loading')}</p>
  }

  return (
    <div className="mx-auto max-w-4xl space-y-6 p-4 md:p-6">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <Button asChild variant="ghost" size="sm">
          <Link to="/projects">
            <ArrowLeft className="size-4" />
            {t('projects.title')}
          </Link>
        </Button>
        <div className="flex items-center gap-2">
          <Button size="sm" onClick={() => void startChat()}>
            <Plus className="size-4" />
            {t('projects.newChat')}
          </Button>
          <Button size="sm" variant="ghost" className="text-destructive" onClick={() => void removeProject()}>
            <Trash2 className="size-4" />
            {t('common.delete')}
          </Button>
        </div>
      </div>

      <section className="space-y-3 rounded-xl border border-border bg-card p-4">
        <Input
          value={name}
          onChange={(e) => setName(e.target.value)}
          aria-label={t('projects.name')}
          className="font-display text-lg font-semibold"
        />
        <Textarea
          rows={5}
          value={instructions}
          onChange={(e) => setInstructions(e.target.value)}
          placeholder={t('projects.instructionsPlaceholder')}
          aria-label={t('projects.instructions')}
        />
        <div className="flex justify-end">
          <Button size="sm" disabled={saving || !name.trim()} onClick={() => void save()}>
            {t('common.save')}
          </Button>
        </div>
      </section>

      {me.files ? (
        <section className="space-y-3 rounded-xl border border-border bg-card p-4">
          <div className="flex items-center justify-between gap-2">
            <div>
              <h2 className="font-display text-base font-semibold">{t('projects.knowledgeTitle')}</h2>
              <p className="text-xs text-muted-foreground">{t('projects.knowledgeDescription')}</p>
            </div>
            <div>
              <input
                ref={fileInput}
                type="file"
                multiple
                className="hidden"
                onChange={(e) => {
                  const list = Array.from(e.target.files ?? [])
                  if (list.length) void upload(list)
                  e.target.value = ''
                }}
              />
              <Button size="sm" variant="outline" disabled={uploading} onClick={() => fileInput.current?.click()}>
                <Upload className="size-4" />
                {t('projects.uploadFiles')}
              </Button>
            </div>
          </div>

          {detail.files.length === 0 ? (
            <p className="text-xs text-muted-foreground">{t('projects.noFiles')}</p>
          ) : (
            <ul className="divide-y divide-border rounded-lg border border-border">
              {detail.files.map((f) => (
                <li key={f.id} className="flex items-center gap-2.5 px-3 py-2 text-sm">
                  {f.is_image ? (
                    <ImageIcon className="size-4 shrink-0 text-muted-foreground" />
                  ) : (
                    <FileText className="size-4 shrink-0 text-muted-foreground" />
                  )}
                  <span className="min-w-0 flex-1 truncate font-medium">{f.name}</span>
                  <span className="shrink-0 text-xs text-muted-foreground">{formatBytes(f.size_bytes)}</span>
                  <Button asChild size="icon" variant="ghost" className="size-7">
                    <a href={api.projectFileUrl(f.id, true)} download={f.name} aria-label={t('files.download')}>
                      <Download className="size-3.5" />
                    </a>
                  </Button>
                  <Button
                    size="icon"
                    variant="ghost"
                    className="size-7 text-muted-foreground hover:text-destructive"
                    onClick={() => void removeFile(f.id)}
                    aria-label={t('files.delete')}
                  >
                    <Trash2 className="size-3.5" />
                  </Button>
                </li>
              ))}
            </ul>
          )}
        </section>
      ) : null}

      <section className="space-y-3 rounded-xl border border-border bg-card p-4">
        <h2 className="font-display text-base font-semibold">{t('projects.chatsTitle')}</h2>
        {detail.conversations.length === 0 ? (
          <p className="text-xs text-muted-foreground">{t('projects.noChats')}</p>
        ) : (
          <ul className="divide-y divide-border rounded-lg border border-border">
            {detail.conversations.map((c) => (
              <li key={c.id}>
                <Link
                  to={`/c/${c.id}`}
                  className="flex items-center gap-2.5 px-3 py-2.5 text-sm hover:bg-muted/50"
                >
                  <MessageSquare className="size-4 shrink-0 text-muted-foreground" />
                  <span className="min-w-0 flex-1 truncate font-medium">{c.title}</span>
                  <span className="shrink-0 text-xs text-muted-foreground">{c.model}</span>
                </Link>
              </li>
            ))}
          </ul>
        )}
      </section>
    </div>
  )
}

function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`
  return `${(n / (1024 * 1024)).toFixed(1)} MB`
}

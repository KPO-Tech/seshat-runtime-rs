import { useEffect, useMemo, useRef, useState } from 'react'
import { useNavigate, useParams } from 'react-router'
import { Background, MarkerType, ReactFlow, useNodesState, useReactFlow, type Connection, type Edge, type Node } from '@xyflow/react'
import '@xyflow/react/dist/style.css'
import '@renderer/components/workflows/workflows.css'
import { useTranslation } from 'react-i18next'
import { confirmAction } from '@renderer/components/ui/confirm/confirmAction'
import { Dropdown } from '@renderer/components/ui/Dropdown'
import { freeName, roleId, type Role } from '@renderer/lib/roles'
import { layoutTeam, NODE_H, NODE_W } from '@renderer/lib/teamGraph'
import { useProjectsStore } from '@renderer/stores/projects'
import { Delete, Edit, Folder, Plus } from '@renderer/pages/projects/icons'
import { RoleConversation } from './RoleConversation'
import { RoleNode, type RoleNodeData } from './RoleNode'
import { RolePanel } from './RolePanel'
import { TeamDialog } from './TeamDialog'
import { TeamJournal } from './TeamJournal'
import { useRoles } from './useRoles'
import { useTeams } from './useTeams'
import { usePlaybooks } from './usePlaybooks'
import { useTeamWork } from './useTeamWork'

// Outside the component: React Flow compares the map by identity, and a new one at each render redraws every node.
const NODE_TYPES = { role: RoleNode }

// The room the header and the toolbar leave around the tree, and the lowest and highest zoom of the first fit.
const PAD_X = 48
const PAD_TOP = 150
const PAD_BOTTOM = 56
const MIN_ZOOM = 0.4
const MAX_FIT_ZOOM = 1.15

/** Puts the whole tree in view when the canvas is first sized and each time its size or the tree's changes (a panel opens). */
function FitOnResize({ width, height, host }: { width: number; height: number; host: React.RefObject<HTMLDivElement | null> }) {
  const { setViewport } = useReactFlow()
  useEffect(() => {
    const element = host.current
    if (!element || width === 0) return
    const fit = () => {
      const { clientWidth, clientHeight } = element
      if (clientWidth === 0 || clientHeight === 0) return
      const zoom = Math.max(MIN_ZOOM, Math.min(MAX_FIT_ZOOM, (clientWidth - 2 * PAD_X) / width, (clientHeight - PAD_TOP - PAD_BOTTOM) / height))
      const y = PAD_TOP + Math.max(0, (clientHeight - PAD_TOP - PAD_BOTTOM - height * zoom) / 2)
      void setViewport({ x: (clientWidth - width * zoom) / 2, y, zoom }, { duration: 0 })
    }
    fit()
    const observer = new ResizeObserver(fit)
    observer.observe(element)
    return () => observer.disconnect()
  }, [setViewport, host, width, height])
  return null
}

const iconButton = 'flex size-8 cursor-pointer items-center justify-center rounded-lg border-0 bg-transparent text-[var(--text-secondary)] hover:bg-[var(--surface-hover)]'

/** The roles that report to `id`, directly or lower down: a role cannot report to one of them. */
function below(roles: Role[], id: string): Set<string> {
  const found = new Set<string>()
  let grew = true
  while (grew) {
    grew = false
    for (const role of roles) {
      if (role.reports_to && (role.reports_to === id || found.has(role.reports_to)) && !found.has(role.id)) {
        found.add(role.id)
        grew = true
      }
    }
  }
  return found
}

/** One team (29.1) drawn as its members on a tree: who reports to whom, as a workflow draws its steps. */
export function TeamDetailPage() {
  const { t } = useTranslation('shell')
  const key = (name: string) => `pages.teams.${name}`
  const { teamId = '' } = useParams()
  const navigate = useNavigate()
  const { teams, unread, save, remove } = useTeams()
  const projects = useProjectsStore((state) => state.projects)
  const loadProjects = useProjectsStore((state) => state.load)
  const [problem, setProblem] = useState<string | null>(null)
  const [editing, setEditing] = useState(false)
  const [openId, setOpenId] = useState<string | null>(null)
  // The member whose conversation is read; it holds only while that member is the selected one.
  const [readingId, setReadingId] = useState<string | null>(null)
  const canvas = useRef<HTMLDivElement>(null)
  const team = teams?.find((candidate) => candidate.id === teamId)
  const { roles, templates, save: saveRole, fromTemplate, remove: removeRole } = useRoles(teamId, setProblem)
  const [nodes, setNodes, onNodesChange] = useNodesState<Node<RoleNodeData>>([])
  const project = team?.project ? projects.find((candidate) => candidate.id === team.project) : undefined
  const work = useTeamWork(team, project?.path)
  const playbooks = usePlaybooks(team?.id, work.origin)

  useEffect(() => {
    void loadProjects().catch(() => {})
  }, [loadProjects])

  const tree = useMemo(() => layoutTeam(roles ?? []), [roles])
  useEffect(() => {
    const byId = new Map((roles ?? []).map((role) => [role.id, role]))
    setNodes((previous) =>
      tree.placed.map((spot) => ({
        id: spot.id,
        type: 'role',
        position: { x: spot.x, y: spot.y },
        data: { role: byId.get(spot.id) as Role, work: work.states.get(spot.id) },
        selected: spot.id === openId,
        measured: previous.find((old) => old.id === spot.id)?.measured ?? { width: NODE_W, height: NODE_H },
      })),
    )
  }, [tree, roles, openId, work.states, setNodes])
  const edges = useMemo<Edge[]>(
    () =>
      (roles ?? [])
        .filter((role) => role.reports_to)
        .map((role) => ({
          id: `${role.reports_to}->${role.id}`,
          source: role.reports_to as string,
          target: role.id,
          type: 'smoothstep',
          markerEnd: { type: MarkerType.ArrowClosed, color: 'var(--border-strong)' },
          style: { stroke: 'var(--border-strong)', strokeWidth: 1.5 },
        })),
    [roles],
  )

  if (!teams || !team) {
    return (
      <section className="flex min-h-0 min-w-0 flex-1 items-center justify-center">
        <p className="m-0 text-[13px] text-[var(--text-muted)]">{unread ? `${t(key('unread'))} ${unread}` : teams ? t(key('missing')) : t(key('loading'))}</p>
      </section>
    )
  }

  const names = (roles ?? []).map((role) => role.name)
  const ids = (roles ?? []).map((role) => role.id)
  const open = (roles ?? []).find((role) => role.id === openId)
  const chiefs = open ? (roles ?? []).filter((role) => role.id !== open.id && !below(roles ?? [], open.id).has(role.id)) : []

  const add = async (template: string) => {
    const found = templates.find((candidate) => candidate.id === template)
    const name = freeName(found ? found.title : t('pages.projects.detail.team.newName'), names)
    const id = roleId(name, ids)
    let made: Role | undefined
    if (found) {
      made = await fromTemplate(found.id, id, name)
    } else {
      try {
        made = await saveRole({
          id,
          name,
          title: '',
          identity: '',
          disallowed_tools: [],
          skills: [],
          mcp_servers: [],
          mode: 'autonomous',
          place: 'confined',
          enabled: true,
        })
      } catch (err) {
        setProblem(err instanceof Error ? err.message : String(err))
      }
    }
    if (made) setOpenId(made.id)
  }
  const dropRole = async (role: Role) => {
    if (!(await confirmAction(t('pages.projects.detail.team.confirmDelete', { name: role.name })))) return
    await removeRole(role.id)
    setOpenId((held) => (held === role.id ? null : held))
  }
  const dropTeam = async () => {
    if (!(await confirmAction(t(key('confirmDelete'), { name: team.name })))) return
    try {
      await remove(team.id)
      navigate('/teams')
    } catch (err) {
      setProblem(err instanceof Error ? err.message : String(err))
    }
  }
  // A line drawn from a chief to a member makes the member report to it; the host refuses a circle, and the refusal is told.
  const connect = (link: Connection) => {
    const member = (roles ?? []).find((role) => role.id === link.target)
    if (!member || !link.source) return
    saveRole({ ...member, reports_to: link.source }).catch((err) => setProblem(err instanceof Error ? err.message : String(err)))
  }

  return (
    <div className="flex h-full min-h-0 w-full min-w-0 flex-1 overflow-hidden">
      <div ref={canvas} className="seshat-flow relative min-h-0 min-w-0 flex-1">
        <div className="absolute left-4 top-4 z-10 flex max-w-[min(460px,calc(100%-260px))] flex-col gap-1 rounded-xl border border-[var(--border-soft)] bg-[var(--surface-panel)] px-4 py-3 shadow-sm">
          <h1 className="m-0 truncate text-[17px] font-semibold text-[var(--text-primary)]">{team.name}</h1>
          <div className="flex items-center gap-1.5 text-[12.5px] text-[var(--text-muted)]">
            <Folder size={13} />
            {team.project ? (
              <button type="button" onClick={() => navigate(`/projects/${encodeURIComponent(team.project as string)}`)} className="cursor-pointer border-0 bg-transparent p-0 text-[12.5px] text-[var(--text-muted)] underline hover:text-[var(--text-primary)]">
                {project?.name ?? team.project}
              </button>
            ) : (
              <span>{t(key('noProject'))}</span>
            )}
          </div>
          {team.description && <p className="m-0 line-clamp-2 text-[12.5px] leading-[19px] text-[var(--text-secondary)]">{team.description}</p>}
          {problem && <p className="m-0 text-[12px] text-[var(--accent-danger)]">{problem}</p>}
        </div>

        <div className="absolute right-3 top-4 z-10 flex items-center gap-1 rounded-xl border border-[var(--border-soft)] bg-[var(--surface-panel)] p-1 shadow-sm">
          <Dropdown
            label={t(key('addMember'))}
            align="right"
            trigger={({ toggle }) => (
              <button type="button" onClick={toggle} className="flex h-8 cursor-pointer items-center gap-1.5 rounded-lg border-0 bg-[var(--accent-primary)] px-3 text-[13px] font-semibold text-app-on-primary hover:opacity-90">
                <Plus size={13} />
                {t(key('addMember'))}
              </button>
            )}
            items={[
              { id: 'blank', label: t('pages.projects.detail.team.blank'), onSelect: () => void add('') },
              ...templates.map((template) => ({ id: template.id, label: `${template.title}: ${template.summary}`, onSelect: () => void add(template.id) })),
            ]}
          />
          <button type="button" className={iconButton} onClick={() => setEditing(true)} title={t(key('editTeam'))} aria-label={t(key('editTeam'))}>
            <Edit size={15} />
          </button>
          <button type="button" className={iconButton} onClick={() => void dropTeam()} title={t(key('delete'))} aria-label={t(key('delete'))}>
            <Delete size={15} />
          </button>
        </div>

        {roles && roles.length === 0 ? (
          <div className="flex h-full items-center justify-center px-8 text-center text-[13px] text-[var(--text-muted)]">{t(key('noMembersYet'))}</div>
        ) : (
          <ReactFlow
            nodes={nodes}
            edges={edges}
            nodeTypes={NODE_TYPES}
            onNodesChange={onNodesChange}
            onNodeClick={(_, node) => {
              setReadingId(null)
              setOpenId((held) => (held === node.id ? null : node.id))
            }}
            onPaneClick={() => {
              setReadingId(null)
              setOpenId(null)
            }}
            onConnect={connect}
            nodesDraggable={false}
            nodesConnectable
            elementsSelectable
            proOptions={{ hideAttribution: true }}
            minZoom={MIN_ZOOM}
            maxZoom={1.6}
          >
            <Background gap={24} size={1} color="var(--border-soft)" />
            <FitOnResize width={tree.width} height={tree.height} host={canvas} />
          </ReactFlow>
        )}
      </div>
      {/* The side column: the member that is selected (its form, or its conversation), else the team's journal. */}
      {roles && roles.length > 0 && (
        <div className="my-2 mr-2 flex shrink-0">
          {open && readingId === open.id ? (
            <RoleConversation
              key={open.id}
              teamId={team.id}
              projectId={team.project}
              role={open}
              working={work.states.get(open.id)?.state === 'working'}
              onBack={() => setReadingId(null)}
              onClose={() => {
                setReadingId(null)
                setOpenId(null)
              }}
            />
          ) : open ? (
            <RolePanel
              key={open.id}
              role={open}
              chiefs={chiefs}
              onSave={saveRole}
              onDelete={() => void dropRole(open)}
              onClose={() => setOpenId(null)}
              onRead={() => setReadingId(open.id)}
            />
          ) : (
            <TeamJournal key={team.id} roles={roles} messages={work.messages} asks={work.asks} meetings={work.meetings} unread={work.unread} writable={Boolean(project)} onSend={work.send} onAnswer={work.answerAsk} playbooks={playbooks} />
          )}
        </div>
      )}
      {editing && (
        <TeamDialog
          team={team}
          onClose={() => setEditing(false)}
          onSave={async (details) => {
            await save({ ...team, ...details })
          }}
        />
      )}
    </div>
  )
}

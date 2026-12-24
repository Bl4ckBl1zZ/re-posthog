import { ChevronRight, CodeXml, Copy, Download, FolderInput, FolderOutput, Heart, Image, LayoutDashboard, Share2, Trash2 } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { useMutation } from '@/api/mutation'
import type { QueryNode } from '@/api/query'
import { FolderOf, MoveToFolder } from '@/app/folders'
import { useCurrentProject, useTeamId } from '@/app/session'
import { Menu, MenuItem } from '@/components/menu'
import { ScenePanel, ScenePanelAction, ScenePanelSection } from '@/components/scene'
import { Switch } from '@/components/switch'
import { TagEditor } from '@/components/tag-editor'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { SaveAsCohort } from '@/features/cohorts/save-as-cohort'
import { Discussion, History } from '@/features/discussion'

import type { Insight, InsightChanges } from './api'
import { CopyToProject } from './copy-to-project'
import type { ChartFiles } from './export-chart'
import { sourceOf } from './query'

interface InsightPanelProps {
  insight: Insight | null
  title: string
  /** As it is on the page, with changes that are not saved. */
  query: QueryNode
  files: ChartFiles
  /** Columns of the result, to see if it has persons. */
  columns: string[] | null | undefined
  isSourceShown: boolean
  onSource: (shown: boolean) => void
  onChange: (changes: InsightChanges) => Promise<unknown>
  onDuplicate: () => Promise<unknown>
  onDashboards: () => void
  onShare: () => void
  onSql: () => Promise<unknown>
  onDelete: () => void
}

const NOT_SAVED = 'Save the insight first.'

/** The panel at the right: tags, folder and all actions of an insight. */
export function InsightPanel(props: InsightPanelProps) {
  const { insight, title, query, files, columns, isSourceShown, onSource, onChange, onDuplicate, onDashboards, onShare, onSql, onDelete } = props
  const teamId = useTeamId()
  const { organization } = useCurrentProject()
  const [isCopying, setCopying] = useState(false)
  const [isMoving, setMoving] = useState(false)
  const [about, setAbout] = useState<'comments' | 'history' | null>(null)
  const duplicate = useMutation({ mutationFn: onDuplicate, onError: (error) => toast.error('Could not copy the insight', error.message) })
  const asSql = useMutation({ mutationFn: onSql, onError: (error) => toast.error('This cannot be written as SQL', error.message) })
  const source = sourceOf(query)
  const hasPersons = source.kind === 'HogQLQuery' && (columns ?? []).some((column) => column === 'person_id' || column === 'distinct_id')
  const off = insight === null ? { disabledReason: NOT_SAVED } : {}
  return (
    <>
      <ScenePanel>
        {insight && (
          <ScenePanelSection>
            <TagEditor tags={insight.tags} onChange={(tags) => onChange({ tags })} />
            <FolderOf type="insight" ref={insight.short_id} name={title} href={`insights/${insight.short_id}`} />
            <p className="px-1.5 text-xs text-muted">
              Last modified <TimeAgo value={insight.last_modified_at} />
              {insight.last_modified_by && ` by ${insight.last_modified_by.first_name || insight.last_modified_by.email}`}
            </p>
          </ScenePanelSection>
        )}
        <ScenePanelSection>
          <ScenePanelAction icon={<Copy size={14} aria-hidden />} label="Duplicate" onClick={() => !duplicate.isPending && duplicate.mutate()} {...off} />
          {insight && <ScenePanelAction icon={<FolderInput size={14} aria-hidden />} label="Move to another folder" onClick={() => setMoving(true)} />}
          {insight && organization.teams.length > 1 && (
            <ScenePanelAction icon={<FolderOutput size={14} aria-hidden />} label="Copy to another project" onClick={() => setCopying(true)} />
          )}
          <ScenePanelAction icon={<Image size={14} aria-hidden />} label="Copy image" onClick={files.copyImage} />
          <ScenePanelAction
            icon={<Heart size={14} fill={insight?.favorited ? 'currentColor' : 'none'} aria-hidden />}
            label={insight?.favorited ? 'Remove from favourites' : 'Add to favourites'}
            onClick={() => void onChange({ favorited: !insight?.favorited }).catch((error: Error) => toast.error('Could not save', error.message))}
            {...off}
          />
          <ScenePanelAction icon={<LayoutDashboard size={14} aria-hidden />} label="Add to dashboard" onClick={onDashboards} {...off} />
          <ScenePanelAction icon={<Share2 size={14} aria-hidden />} label="Share or embed" onClick={onShare} {...off} />
          <Menu
            side="bottom"
            trigger={
              <PanelButton icon={<Download size={14} aria-hidden />}>
                <span className="flex-1 truncate">Export</span>
                <ChevronRight size={14} aria-hidden className="text-muted" />
              </PanelButton>
            }
          >
            <ExportItems files={files} />
          </Menu>
          {source.kind !== 'HogQLQuery' && (
            <ScenePanelAction icon={<CodeXml size={14} aria-hidden />} label="Edit in SQL editor" onClick={() => !asSql.isPending && asSql.mutate()} />
          )}
          {hasPersons && (
            <div className="px-1.5 py-1">
              <SaveAsCohort teamId={teamId} query={source} name={title} />
            </div>
          )}
        </ScenePanelSection>
        <ScenePanelSection>
          <div className="px-1.5 py-1">
            <Switch label="View source" checked={isSourceShown} onChange={onSource} />
          </div>
        </ScenePanelSection>
        {insight && (
          <ScenePanelSection>
            <ScenePanelAction icon={<Turning open={about === 'comments'} />} label="Comments" onClick={() => setAbout(about === 'comments' ? null : 'comments')} />
            {about === 'comments' && <Discussion scope="Insight" itemId={String(insight.id)} />}
            <ScenePanelAction icon={<Turning open={about === 'history'} />} label="History" onClick={() => setAbout(about === 'history' ? null : 'history')} />
            {about === 'history' && <History scope="Insight" itemId={String(insight.id)} />}
          </ScenePanelSection>
        )}
        {insight && (
          <ScenePanelSection>
            <ScenePanelAction danger icon={<Trash2 size={14} aria-hidden />} label="Delete insight" onClick={onDelete} />
          </ScenePanelSection>
        )}
      </ScenePanel>
      {insight && <MoveToFolder type="insight" ref={insight.short_id} open={isMoving} onClose={() => setMoving(false)} />}
      {isCopying && insight && (
        <CopyToProject insight={{ name: insight.name, description: insight.description, tags: insight.tags, query }} onClose={() => setCopying(false)} />
      )}
    </>
  )
}

const Turning = ({ open }: { open: boolean }) => <ChevronRight size={14} aria-hidden className={open ? 'rotate-90' : undefined} />

/** Looks like the other lines of the panel, but opens a menu. */
function PanelButton({ icon, children, ...props }: { icon: ReactNode; children: ReactNode }) {
  return (
    <button {...props} type="button" className="flex min-h-7.5 w-full items-center gap-2 rounded-md px-1.5 py-1 text-left hover:bg-sunken pointer-coarse:min-h-10">
      <span className="flex w-4 shrink-0 justify-center text-muted">{icon}</span>
      {children}
    </button>
  )
}

/** The formats that a chart can be saved in. */
export function ExportItems({ files }: { files: ChartFiles }) {
  return (
    <>
      <MenuItem onSelect={() => files.save('png')}>PNG</MenuItem>
      <MenuItem onSelect={() => files.save('csv')}>CSV</MenuItem>
      <MenuItem onSelect={() => files.save('xlsx')}>XLSX</MenuItem>
    </>
  )
}

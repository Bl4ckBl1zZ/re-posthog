import { useQueryClient } from '@tanstack/react-query'
import { ChevronDown, Upload, UserPlus } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { ConfirmDialog, Dialog, DialogActions } from '@/components/dialog'
import { Form } from '@/components/form'
import { Menu, MenuItem } from '@/components/menu'
import { toast } from '@/components/toast'
import { plural } from '@/lib/format'

import { addMembers, type Cohort, updateCohort } from './api'
import { CsvField, csvProblem } from './csv-field'
import { type Chosen, PersonPicker } from './person-picker'

/** Adds persons to a static cohort: from a file, or one by one. */
export function AddPersons({ cohort }: { cohort: Cohort }) {
  const [open, setOpen] = useState<'csv' | 'manual' | null>(null)
  const close = () => setOpen(null)
  return (
    <>
      <Menu
        align="end"
        trigger={
          <Button size="sm">
            Add users
            <ChevronDown size={14} aria-hidden />
          </Button>
        }
      >
        <MenuItem icon={<Upload size={14} aria-hidden />} onSelect={() => setOpen('csv')}>
          Upload a CSV
        </MenuItem>
        <MenuItem icon={<UserPlus size={14} aria-hidden />} onSelect={() => setOpen('manual')}>
          Add users manually
        </MenuItem>
      </Menu>
      <Dialog open={open === 'csv'} onOpenChange={(isOpen) => !isOpen && close()} title="Upload a CSV" size="sm">
        <UploadList cohort={cohort} onClose={close} />
      </Dialog>
      <ChoosePersons cohort={cohort} open={open === 'manual'} onClose={close} />
    </>
  )
}

function useRefresh() {
  const teamId = useTeamId()
  const client = useQueryClient()
  return async () => {
    await client.invalidateQueries({ queryKey: ['cohorts', teamId] })
    await client.invalidateQueries({ queryKey: ['persons', teamId, 'list'] })
  }
}

function UploadList({ cohort, onClose }: { cohort: Cohort; onClose: () => void }) {
  const teamId = useTeamId()
  const refresh = useRefresh()
  const [file, setFile] = useState<File | null>(null)
  const upload = useMutation({
    mutationFn: async (list: File) => updateCohort(teamId, cohort.id, { csv: await list.text() }),
    onSuccess: async () => {
      onClose()
      toast.success('The persons of the file were added')
      await refresh()
    },
  })
  const tooLarge = csvProblem(file)
  return (
    <Form error={upload.error} onSubmit={() => file && upload.mutate(file)}>
      <CsvField onChange={setFile} error={tooLarge} required />
      <DialogActions>
        <Button onClick={onClose}>Cancel</Button>
        <Button type="submit" variant="primary" disabled={file === null || tooLarge !== undefined} loading={upload.isPending}>
          Add users
        </Button>
      </DialogActions>
    </Form>
  )
}

function ChoosePersons({ cohort, open, onClose }: { cohort: Cohort; open: boolean; onClose: () => void }) {
  const teamId = useTeamId()
  const refresh = useRefresh()
  const [chosen, setChosen] = useState<Chosen>(new Map())
  const [isLeaving, setLeaving] = useState(false)
  const add = useMutation({
    mutationFn: (persons: string[]) => addMembers(teamId, cohort.id, persons),
    onSuccess: async (_, persons) => {
      toast.success(`${plural(persons.length, 'person')} added`)
      end()
      await refresh()
    },
  })
  const end = () => {
    setChosen(new Map())
    setLeaving(false)
    add.reset()
    onClose()
  }
  const leave = () => {
    if (chosen.size > 0) setLeaving(true)
    else end()
  }
  return (
    <Dialog open={open} onOpenChange={(isOpen) => !isOpen && leave()} title="Add users to cohort">
      <div className="flex flex-col gap-4">
        {add.error && <Banner tone="danger">{add.error.message}</Banner>}
        <PersonPicker cohortId={cohort.id} chosen={chosen} onChange={setChosen} />
        <DialogActions>
          <Button onClick={leave}>Cancel</Button>
          <Button variant="primary" disabled={chosen.size === 0} loading={add.isPending} onClick={() => add.mutate([...chosen.keys()])}>
            Save
          </Button>
        </DialogActions>
      </div>
      {/* Inside of the other one, so that a click in it is not a click outside of that. */}
      <ConfirmDialog
        open={isLeaving}
        onOpenChange={setLeaving}
        title="Discard the selection?"
        cancelLabel="Keep selecting"
        confirmLabel="Discard"
        onConfirm={end}
      >
        {plural(chosen.size, 'person')} {chosen.size === 1 ? 'is' : 'are'} selected and not added yet.
      </ConfirmDialog>
    </Dialog>
  )
}

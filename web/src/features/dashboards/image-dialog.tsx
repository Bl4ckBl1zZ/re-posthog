import { ImageUp } from 'lucide-react'
import { useRef, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { TextField } from '@/components/field'
import { RadioGroup } from '@/components/radio-group'
import { Switch } from '@/components/switch'
import { cx } from '@/lib/cx'

import { MOST_BYTES, PICTURE_TYPES, uploadPicture } from './api'
import { PictureView } from './markdown'
import { type PictureTile, writePicture } from './picture'

/** The bytes of a file as text, without the head of a data address. */
const toBase64 = (file: File): Promise<string> =>
  new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.onload = () => resolve(String(reader.result).replace(/^[^,]*,/, ''))
    reader.onerror = () => reject(new Error('This file could not be read.'))
    reader.readAsDataURL(file)
  })

interface ImageDialogProps {
  /** `null` for a new one. */
  picture: PictureTile | null
  transparent: boolean
  pending: boolean
  error: Error | null
  onSave: (body: string, transparent: boolean) => void
  onClose: () => void
}

/** A tile with one picture, which this server keeps. */
export function ImageDialog({ picture, transparent, pending, error, onSave, onClose }: ImageDialogProps) {
  const teamId = useTeamId()
  const [now, setNow] = useState<PictureTile | null>(picture)
  const [isTransparent, setTransparent] = useState(transparent)
  const [isOver, setOver] = useState(false)
  const file = useRef<HTMLInputElement>(null)
  const upload = useMutation({
    mutationFn: async (chosen: File) => {
      if (!PICTURE_TYPES.includes(chosen.type)) throw new Error('Only PNG, JPEG, GIF and WebP pictures can be shown.')
      if (chosen.size > MOST_BYTES) throw new Error('A picture can have 4 MB.')
      return uploadPicture(teamId, chosen.name, await toBase64(chosen))
    },
    onSuccess: ({ image_location: src, name }) =>
      setNow((before) => ({ layout: 'contain', x: 50, y: 50, ...before, src, alt: before?.alt || name.replace(/\.\w+$/, '') })),
  })
  const take = (files: FileList | null) => {
    const chosen = files?.[0]
    if (chosen) upload.mutate(chosen)
  }
  const change = (next: Partial<PictureTile>) => setNow((before) => before && { ...before, ...next })
  const failed = upload.error ?? error
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()} title={picture ? 'Edit image' : 'Add image'}>
      <div className="flex flex-col gap-4">
        {failed && <Banner tone="danger">{failed.message}</Banner>}
        <div
          onDragOver={(event) => {
            event.preventDefault()
            setOver(true)
          }}
          onDragLeave={() => setOver(false)}
          onDrop={(event) => {
            event.preventDefault()
            setOver(false)
            take(event.dataTransfer.files)
          }}
          className={cx('flex flex-col items-center gap-2 rounded-lg border border-dashed p-4 text-center', isOver ? 'border-accent bg-accent-soft' : 'border-control')}
        >
          <ImageUp size={20} className="text-muted" aria-hidden />
          <p className="text-muted">Drop a picture here. PNG, JPEG, GIF or WebP, at most 4 MB.</p>
          <Button loading={upload.isPending} onClick={() => file.current?.click()}>
            {now ? 'Choose another picture' : 'Choose a picture'}
          </Button>
          <input
            ref={file}
            type="file"
            aria-label="Picture"
            accept={PICTURE_TYPES.join(',')}
            className="sr-only"
            tabIndex={-1}
            onChange={(event) => {
              take(event.target.files)
              // The same file can be chosen again.
              event.target.value = ''
            }}
          />
        </div>
        {now && (
          <>
            <div className="h-56 overflow-hidden rounded-lg border border-line" aria-label="Preview" role="group">
              <PictureView picture={now} />
            </div>
            <RadioGroup
              label="Size"
              name="layout"
              value={now.layout}
              onChange={(layout: PictureTile['layout']) => change({ layout })}
              options={[
                { value: 'contain', label: 'Show the full image' },
                { value: 'cover', label: 'Fill the tile', hint: 'What does not fit is cut off.' },
              ]}
            />
            <div className="grid grid-cols-2 gap-4">
              <Position label="Left to right" value={now.x} onChange={(x) => change({ x })} />
              <Position label="Top to bottom" value={now.y} onChange={(y) => change({ y })} />
            </div>
            <TextField label="Text in place of the picture" value={now.alt} maxLength={300} hint="For screen readers, and if the picture cannot be loaded." onValueChange={(alt) => change({ alt })} />
            <Switch label="Transparent background" checked={isTransparent} onChange={setTransparent} />
          </>
        )}
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" disabled={!now} loading={pending} onClick={() => now && onSave(writePicture(now), isTransparent)}>
            {picture ? 'Save' : 'Add image'}
          </Button>
        </DialogActions>
      </div>
    </Dialog>
  )
}

function Position({ label, value, onChange }: { label: string; value: number; onChange: (value: number) => void }) {
  return (
    <label className="flex flex-col gap-1">
      <span className="font-medium">{label}</span>
      <input type="range" min={0} max={100} step={5} value={value} onChange={(event) => onChange(Number(event.target.value))} className="accent-accent" />
    </label>
  )
}

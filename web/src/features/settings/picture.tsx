import { useQueryClient } from '@tanstack/react-query'
import { Upload, X } from 'lucide-react'
import { type ReactNode, useRef } from 'react'

import { useMutation } from '@/api/mutation'
import { Button, IconButton } from '@/components/button'
import { toast } from '@/components/toast'
import { meQuery } from '@/features/auth/api'
import { cx } from '@/lib/cx'

import { deletePicture, type PictureOf, savePicture } from './api'

const LOGO_SIZES = { sm: 'size-5 text-[0.625rem]', md: 'size-7 text-xs', xl: 'size-16 text-xl' }

/** Two capital letters, to tell things apart at a glance. */
export function lettersOf(name: string) {
  const words = name.split(/[\s@._-]+/).filter(Boolean)
  return ((words[0]?.[0] ?? '?') + (words[1]?.[0] ?? words[0]?.[1] ?? '')).toUpperCase()
}

interface LogoProps {
  kind: 'organization' | 'project'
  id: string | number
  name: string
  picture?: number | null | undefined
  size?: keyof typeof LOGO_SIZES
}

/** The logo of a project or an organisation, or two letters of its name. The name stands next to it. */
export function Logo({ kind, id, name, picture, size = 'md' }: LogoProps) {
  const shape = cx(LOGO_SIZES[size], 'shrink-0 rounded-md')
  if (picture) {
    return <img src={`/api/${kind}s/${id}/picture/?v=${picture}`} alt="" className={cx(shape, 'object-cover')} />
  }
  return (
    <span aria-hidden className={cx(shape, 'inline-flex items-center justify-center bg-accent-soft font-semibold text-accent select-none')}>
      {lettersOf(name)}
    </span>
  )
}

/** Longest side of what is kept. Twice the largest place it is shown in, for sharp screens. */
const SIDE = 256

/** Cuts the middle square out of a picture and makes it small. The original never leaves the browser. */
async function toSquare(file: File): Promise<string> {
  const source = await createImageBitmap(file)
  const side = Math.min(source.width, source.height)
  const target = Math.min(side, SIDE)
  const canvas = document.createElement('canvas')
  canvas.width = target
  canvas.height = target
  const context = canvas.getContext('2d')
  if (!context || side === 0) throw new Error('This browser cannot read the picture.')
  context.imageSmoothingQuality = 'high'
  context.drawImage(source, (source.width - side) / 2, (source.height - side) / 2, side, side, 0, 0, target, target)
  source.close()
  // Browsers without WebP answer with PNG.
  return canvas.toDataURL('image/webp', 0.9).split(',')[1] ?? ''
}

interface PicturePickerProps {
  of: PictureOf
  /** What it looks like now. */
  shown: ReactNode
  hasPicture: boolean
  /** Such as `logo`. */
  noun: string
  disabled?: boolean
}

/** Shows the picture, with a button below it to choose another one. Saves at once. */
export function PicturePicker({ of, shown, hasPicture, noun, disabled = false }: PicturePickerProps) {
  const client = useQueryClient()
  const input = useRef<HTMLInputElement>(null)
  const refresh = () => client.invalidateQueries({ queryKey: meQuery.queryKey })
  const save = useMutation({
    mutationFn: async (file: File) =>
      savePicture(
        of,
        await toSquare(file).catch(() => {
          throw new Error('This file is no picture that the browser can read.')
        }),
      ),
    onSuccess: async () => {
      await refresh()
      toast.success(`New ${noun} saved`)
    },
    onError: (error) => void toast.error(`The ${noun} was not saved`, error.message),
  })
  const remove = useMutation({
    mutationFn: () => deletePicture(of),
    onSuccess: async () => {
      await refresh()
      toast.success(`The ${noun} is removed`)
    },
    onError: (error) => void toast.error(`The ${noun} was not removed`, error.message),
  })
  const take = (file: File | undefined) => {
    if (file && !disabled) save.mutate(file)
  }
  return (
    <div
      className="flex w-fit flex-col items-center gap-1"
      onDragOver={(event) => {
        if (!disabled) event.preventDefault()
      }}
      onDrop={(event) => {
        event.preventDefault()
        take(event.dataTransfer.files[0])
      }}
    >
      <div className="group relative">
        {shown}
        {hasPicture && !disabled && (
          <span className="absolute -top-2 -right-2 rounded-md border border-line bg-surface opacity-0 group-hover:opacity-100 focus-within:opacity-100 pointer-coarse:opacity-100">
            <IconButton
              size="sm"
              label={`Remove ${noun}`}
              icon={<X size={12} aria-hidden />}
              loading={remove.isPending}
              onClick={() => remove.mutate()}
            />
          </span>
        )}
      </div>
      {!disabled && (
        <>
          <input
            ref={input}
            type="file"
            accept="image/*"
            aria-label={`Choose a ${noun}`}
            className="hidden"
            onChange={({ target }) => {
              take(target.files?.[0])
              // The same file can be chosen again.
              target.value = ''
            }}
          />
          <Button variant="ghost" size="sm" icon={<Upload size={14} aria-hidden />} loading={save.isPending} onClick={() => input.current?.click()}>
            Upload
          </Button>
        </>
      )}
    </div>
  )
}

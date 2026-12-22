import { Check, Copy } from 'lucide-react'
import { useEffect, useState } from 'react'

import { copyText } from '@/lib/clipboard'

import { IconButton } from './button'
import { toast } from './toast'

/** Copies text and says so. */
export function CopyButton({ text, label = 'Copy' }: { text: string; label?: string }) {
  const [copied, setCopied] = useState(false)
  useEffect(() => {
    if (!copied) return
    const timer = setTimeout(() => setCopied(false), 2000)
    return () => clearTimeout(timer)
  }, [copied])
  return (
    <>
      <IconButton
        label={label}
        size="sm"
        icon={copied ? <Check size={14} className="text-success" aria-hidden /> : <Copy size={14} aria-hidden />}
        onClick={() => {
          copyText(text).then(
            () => setCopied(true),
            () => toast.error('Could not copy', 'Select the text and copy it by hand.'),
          )
        }}
      />
      <span role="status" className="sr-only">
        {copied ? 'Copied' : ''}
      </span>
    </>
  )
}

/** Code to read and copy. For typing code, use `CodeEditor`. */
export function CodeBlock({ code, label = 'Code' }: { code: string; label?: string }) {
  return (
    <div className="relative rounded-md border border-line bg-page">
      <pre
        tabIndex={0}
        aria-label={label}
        role="region"
        className="overflow-x-auto p-3 pr-11 font-mono text-xs leading-5"
      >
        <code>{code}</code>
      </pre>
      <div className="absolute top-1.5 right-1.5 rounded-md bg-page">
        <CopyButton text={code} label={`Copy ${label.toLowerCase()}`} />
      </div>
    </div>
  )
}

/** One value on one line, such as a token or a link. */
export function CopyField({ value, label }: { value: string; label: string }) {
  return (
    <div className="flex min-w-0 items-center gap-1 rounded-md border border-line bg-page pr-0.5 pl-2.5">
      <code className="min-w-0 flex-1 truncate py-1.5 font-mono text-xs select-all" title={value}>
        {value}
      </code>
      <CopyButton text={value} label={`Copy ${label}`} />
    </div>
  )
}

/** Also works on plain HTTP, where browsers have no clipboard API. */
export async function copyText(text: string): Promise<void> {
  if (window.isSecureContext) return navigator.clipboard.writeText(text)
  const area = document.createElement('textarea')
  area.value = text
  area.style.position = 'fixed'
  // Inside an open dialog, focus may not leave it.
  const focused = document.activeElement
  const parent = focused?.closest('[role=dialog],[role=alertdialog]') ?? document.body
  parent.append(area)
  let done = false
  try {
    area.select()
    done = document.execCommand('copy')
  } finally {
    area.remove()
    if (focused instanceof HTMLElement) focused.focus()
  }
  if (!done) throw new Error('The browser did not allow copying.')
}

/** Lets the browser save something that was made here. */
export function saveFile(name: string, content: Blob) {
  const url = URL.createObjectURL(content)
  const link = document.createElement('a')
  link.href = url
  link.download = name
  link.click()
  // The browser has begun by then.
  setTimeout(() => URL.revokeObjectURL(url), 60_000)
}

/**
 * The recorded page as it stands now, as text. Styles that scripts have made are only in the rules and
 * not in the elements, and what people typed is only in the fields, so both are written into the copy.
 */
function pageAsText(page: Document): string {
  const copy = page.documentElement.cloneNode(true) as HTMLElement
  const rules = [...page.styleSheets].flatMap((sheet) => {
    try {
      return [...sheet.cssRules].map(({ cssText }) => cssText)
    } catch {
      return []
    }
  })
  for (const element of copy.querySelectorAll('style, link, script, noscript, meta, base, title')) element.remove()
  const pairs = (selector: string) => {
    const copies = copy.querySelectorAll(selector)
    return [...page.querySelectorAll(selector)].map((element, index) => [element, copies[index]] as const)
  }
  for (const [field, target] of pairs('input')) {
    const { value, checked } = field as HTMLInputElement
    target?.setAttribute('value', value)
    target?.toggleAttribute('checked', checked)
  }
  for (const [field, target] of pairs('textarea')) if (target) target.textContent = (field as HTMLTextAreaElement).value
  for (const [canvas, target] of pairs('canvas')) {
    if (!target) continue
    const picture = copy.ownerDocument.createElement('img')
    try {
      picture.src = (canvas as HTMLCanvasElement).toDataURL()
    } catch {
      continue
    }
    picture.setAttribute('style', `${target.getAttribute('style') ?? ''};width:${canvas.clientWidth}px;height:${canvas.clientHeight}px`)
    target.replaceWith(picture)
  }
  // A picture that was not loaded here can not be in the image either.
  for (const picture of copy.querySelectorAll('img')) if (!picture.src.startsWith('data:')) picture.removeAttribute('src')
  for (const picture of copy.querySelectorAll('[srcset]')) picture.removeAttribute('srcset')
  const style = copy.ownerDocument.createElement('style')
  // The same for backgrounds and fonts.
  style.textContent = rules.join('\n').replace(/url\((?!["']?data:)[^)]*\)/g, 'none')
  copy.querySelector('head')?.append(style)
  return new XMLSerializer().serializeToString(copy)
}

/**
 * A PNG of what the player shows. It is drawn from a copy of the page in an SVG, in which browsers
 * run no scripts and load nothing from anywhere. So pictures of other servers are missing in it.
 */
export async function takePicture(frame: HTMLIFrameElement): Promise<Blob> {
  const page = frame.contentDocument
  if (!page?.documentElement) throw new Error('There is nothing to see yet.')
  const [width, height] = [frame.clientWidth || 1280, frame.clientHeight || 720]
  const { scrollX: x = 0, scrollY: y = 0 } = frame.contentWindow ?? {}
  const background = frame.contentWindow?.getComputedStyle(page.documentElement).backgroundColor
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="${height}"><foreignObject x="${-x}" y="${-y}" width="${width}" height="${
    page.documentElement.scrollHeight + y
  }">${pageAsText(page)}</foreignObject></svg>`
  const image = new Image()
  image.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`
  await image.decode().catch(() => {
    throw new Error('The browser could not draw this page.')
  })
  const ratio = Math.min(window.devicePixelRatio || 1, 2)
  const canvas = document.createElement('canvas')
  canvas.width = width * ratio
  canvas.height = height * ratio
  const context = canvas.getContext('2d')
  if (!context) throw new Error('The browser could not draw this page.')
  context.scale(ratio, ratio)
  context.fillStyle = background && background !== 'rgba(0, 0, 0, 0)' ? background : '#fff'
  context.fillRect(0, 0, width, height)
  context.drawImage(image, 0, 0)
  return new Promise((resolve, reject) => {
    canvas.toBlob((blob) => (blob ? resolve(blob) : reject(new Error('The browser could not draw this page.'))), 'image/png')
  })
}

/** Everything that was recorded, with the windows by their ids. The lines are those of the server. */
export function toExport(id: string, lines: string): Blob {
  const events = lines
    .split('\n')
    .filter((line) => line !== '')
    .map((line) => {
      const [windowId, event] = JSON.parse(line) as [string, object]
      return { windowId, ...event }
    })
  return new Blob([JSON.stringify({ version: 1, data: { id, snapshots: events } })], { type: 'application/json' })
}

/** Lets the browser save a file from the server, without holding it in the page. */
export function download(url: string) {
  const link = document.createElement('a')
  link.href = url
  link.download = ''
  link.click()
}

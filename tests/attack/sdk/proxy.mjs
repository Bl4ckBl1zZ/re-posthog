// Gives requests the public address of one backend, and tells what was answered. Arguments: app, port, address.
import http from 'node:http'

const [app, port, address] = process.argv.slice(2)
const statuses = {}
const count = (status) => {
  statuses[status] = (statuses[status] ?? 0) + 1
  process.send(statuses)
}
http
  .createServer((request, response) => {
    const start = Date.now()
    const target = http.request(`${app}${request.url}`, { method: request.method, headers: { ...request.headers, 'x-forwarded-for': address } }, (answer) => {
      const after = answer.headers['retry-after']
      count(after ? `${answer.statusCode}, again after ${after} s` : answer.statusCode)
      response.writeHead(answer.statusCode, answer.headers)
      answer.pipe(response)
    })
    target.on('error', (error) => {
      // An idle connection that the app closed at that moment is cut at once, one that makes room for others later.
      const ms = Date.now() - start
      const when = ms < 100 ? 'at once' : ms < 5000 ? 'within 5 s' : ms < 30_000 ? 'within 30 s' : 'later'
      count(`cut ${when}, ${error.code}${target.reusedSocket ? ', used before' : ''}`)
      response.destroy()
    })
    request.pipe(target)
  })
  .listen(Number(port), '127.0.0.1', () => process.send('ready'))

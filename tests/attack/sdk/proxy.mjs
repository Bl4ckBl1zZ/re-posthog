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
    const target = http.request(`${app}${request.url}`, { method: request.method, headers: { ...request.headers, 'x-forwarded-for': address } }, (answer) => {
      count(answer.statusCode)
      response.writeHead(answer.statusCode, answer.headers)
      answer.pipe(response)
    })
    target.on('error', () => {
      count('cut')
      response.destroy()
    })
    request.pipe(target)
  })
  .listen(Number(port), '127.0.0.1', () => process.send('ready'))

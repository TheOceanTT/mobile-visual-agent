import { createServer } from 'node:http'
import { randomBytes } from 'node:crypto'
import { readFile } from 'node:fs/promises'
import { createInterface } from 'node:readline'

// 启动时拼成单页，客户端只需请求页面和带会话密钥的控制接口。
const asset = path => readFile(new URL(path, import.meta.url), 'utf8')
const [template, base, styles, mark, script] = await Promise.all([
  'index.html', '../ui/base.css', 'companion.css', '../ui/mark.svg', 'companion.mjs'
].map(asset))
const html = template.replace('<!--STYLE-->', () => base + styles)
  .replace('<!--MARK-->', () => mark)
  .replace('<!--SCRIPT-->', () => script)
const token = randomBytes(32).toString('hex')
const clients = new Map()
const viewers = new Set()
function subscription(active) {
  process.stdout.write(JSON.stringify({action:'viewers', active}) + '\n')
}
let seq = 0
const server = createServer(async (req, res) => {
  const host = '127.0.0.1:' + server.address().port
  res.setHeader('Cache-Control', 'no-store')
  res.setHeader('Referrer-Policy', 'no-referrer')
  res.setHeader('X-Content-Type-Options', 'nosniff')
  res.setHeader('Content-Security-Policy', "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; img-src data:; frame-ancestors 'none'; base-uri 'none'; form-action 'none'")
  if (req.headers.host !== host || (req.headers.origin && req.headers.origin !== 'http://' + host)) {
    return res.writeHead(403).end()
  }
  if (req.method === 'GET' && req.url === '/') {
    return res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' }).end(html)
  }
  if (req.method !== 'POST' || !['/control','/stream'].includes(req.url) || req.headers.authorization !== 'Bearer ' + token) {
    return res.writeHead(403).end()
  }
  if (req.url === '/stream') {
    if (viewers.size >= 4) return res.writeHead(429).end()
    res.writeHead(200, {'Content-Type':'application/x-ndjson'})
    res.flushHeaders()
    viewers.add(res)
    subscription(true)
    res.on('drain', () => {
      if (res.latest) {
        const latest = res.latest
        res.latest = null
        res.write(latest)
      }
    })
    res.on('close', () => {
      viewers.delete(res)
      if (!viewers.size) subscription(false)
    })
    return
  }
  if (clients.size >= 8) return res.writeHead(429).end()
  let message
  try {
    let body = ''
    req.setEncoding('utf8')
    for await (const part of req) {
      body += part
      if (body.length > 4096) return res.writeHead(413).end()
    }
    message = JSON.parse(body)
    if (typeof message?.action !== 'string' || ['viewers','stopFlushed'].includes(message.action)) throw Error()
  } catch {
    return res.writeHead(400).end()
  }
  const request = ++seq
  clients.set(request, res)
  res.on('close', () => clients.delete(request))
  process.stdout.write(JSON.stringify({ ...message, request }) + '\n')
})
const input = createInterface({ input: process.stdin })
input.on('line', line => {
  const { request, ...data } = JSON.parse(line)
  if (request === undefined) {
    // 慢客户端最多积压一个画面；状态更新不能挤掉尚未发出的图像。
    const packet = line + '\n'
    for (const res of viewers) {
      if (!res.writableNeedDrain) res.write(packet)
      else if (!data.image && res.latest) {
        res.latest = JSON.stringify({...data, image:JSON.parse(res.latest).image}) + '\n'
      } else res.latest = packet
    }
    return
  }
  const res = clients.get(request)
  clients.delete(request)
  if (data.stopping) {
    const flushed = () => process.stdout.write('{"action":"stopFlushed"}\n')
    if (!res || res.destroyed) flushed()
    else res.once('close', flushed)
    delete data.stopping
  }
  res?.writeHead(200, { 'Content-Type': 'application/json' }).end(JSON.stringify(data))
})
input.on('close', () => process.exit(0))
server.listen(0, '127.0.0.1', () => console.log('http://127.0.0.1:' + server.address().port + '/#' + token))

// 借用 codex_app_server_probe.rs 的回环 Responses 做法。不复制账号目录，也不继承宿主的令牌或注册钩子。
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { mkdirSync, readdirSync, writeFileSync } from 'node:fs'
import { createServer } from 'node:http'
import { join } from 'node:path'
import { createInterface } from 'node:readline'
import { randomUUID } from 'node:crypto'

function environment(root, base) {
  const env = {}
  for (const key of ['PATH', 'SystemRoot', 'ComSpec', 'PATHEXT', 'WINDIR', 'ProgramFiles']) {
    if (process.env[key]) env[key] = process.env[key]
  }
  const home = join(root, 'home')
  const tmp = join(root, 'tmp')
  mkdirSync(tmp)
  const proxy = 'http://127.0.0.1:1'
  return Object.assign(env, {
    HOME: home, USERPROFILE: home, CODEX_HOME: join(home, '.codex'),
    LOCALAPPDATA: join(home, 'local'), APPDATA: join(home, 'roaming'),
    XDG_CONFIG_HOME: join(home, '.config'), TMP: tmp, TEMP: tmp, TMPDIR: tmp,
    FLOW_KEY: 'loopback-only', OPENAI_BASE_URL: base, CODEX_DISABLE_UPDATE_NOTIFIER: '1',
    HTTP_PROXY: proxy, HTTPS_PROXY: proxy, ALL_PROXY: proxy, NO_PROXY: '127.0.0.1,localhost',
    GIT_CONFIG_NOSYSTEM: '1', GIT_CONFIG_GLOBAL: join(home, '.gitconfig')
  })
}

function model(onRequest, fail) {
  return createServer(async (req, res) => {
    if (req.method !== 'POST' || req.url !== '/v1/responses') return res.writeHead(404).end()
    try {
      const chunks = []
      for await (const chunk of req) chunks.push(chunk)
      const raw = Buffer.concat(chunks)
      const item = await onRequest(JSON.parse(raw.toString()), raw.length)
      const id = 'response-' + randomUUID()
      const events = [
        { type: 'response.created', response: { id } },
        { type: 'response.output_item.done', item },
        { type: 'response.completed', response: { id, usage: {
          input_tokens: 1, output_tokens: 1, total_tokens: 2,
          input_tokens_details: null, output_tokens_details: null
        } } }
      ]
      res.writeHead(200, { 'Content-Type': 'text/event-stream' })
      res.end(events.map(e => 'event: ' + e.type + '\ndata: ' + JSON.stringify(e) + '\n\n').join(''))
    } catch (error) {
      fail(error)
      res.writeHead(400).end()
    }
  })
}

function startPeer(cwd, env, fail, onTool) {
  const child = spawn('codex', ['app-server'], { cwd, env, windowsHide: true })
  const pending = new Map()
  const turns = new Map()
  const owned = new Set()
  let seq = 0
  let stderr = ''
  let stopped = false
  const exited = new Promise(resolve => child.once('close', resolve))
  child.stderr.on('data', chunk => { stderr = (stderr + chunk).slice(-1600) })
  function stop(error) {
    stopped = true
    for (const rpc of pending.values()) rpc.reject(error)
    for (const turn of turns.values()) turn.reject(error)
    pending.clear()
    turns.clear()
  }
  child.once('error', stop)
  child.stdin.on('error', stop)
  child.once('close', () => stop(Error('codex closed: ' + stderr)))
  const send = v => child.stdin.write(JSON.stringify(v) + '\n')
  async function read(line) {
    const { id, method, params, error, result } = JSON.parse(line)
    if (method && id !== undefined) {
      if (method === 'item/tool/call' && onTool && owned.has(params?.threadId) && turns.has(params.threadId)) {
        send({ id, result: await onTool(params) })
      } else {
        send({ id, error: { code: -32601, message: 'unsupported in probe' } })
      }
    } else if (id !== undefined) {
      const rpc = pending.get(id)
      pending.delete(id)
      if (error) rpc?.reject(Error(error.message))
      else rpc?.resolve(result)
    } else {
      const turn = turns.get(params?.threadId)
      if (!turn) return
      if (method === 'item/completed') turn.items.push(params.item)
      if (method === 'turn/completed') {
        turns.delete(params.threadId)
        if (params.turn?.status !== 'completed') {
          turn.reject(Error(params.turn?.error?.message ?? 'turn did not complete'))
        } else {
          const text = turn.items.findLast(i => i.type === 'agentMessage')?.text
          turn.resolve({ text, items: turn.items, turnId: params.turn.id })
        }
      }
    }
  }
  createInterface({ input: child.stdout }).on('line', line => read(line).catch(fail))

  function waitFor(map, key, label, sendNow) {
    if (stopped) return Promise.reject(Error('app-server closed'))
    if (map.has(key)) return Promise.reject(Error('duplicate ' + label))
    let timer
    return new Promise((resolve, reject) => {
      timer = setTimeout(() => reject(Error(label + ' timeout: ' + stderr)), 25_000)
      map.set(key, { resolve, reject, items: [] })
      sendNow(reject)
    }).finally(() => { clearTimeout(timer); map.delete(key) })
  }

  function request(method, params) {
    const id = ++seq
    return waitFor(pending, id, method, () => send({ id, method, params }))
  }
  async function thread({ resume, config, dynamicTools } = {}) {
    if (resume !== undefined && !owned.has(resume)) throw Error('unknown probe thread')
    const reply = await request(resume ? 'thread/resume' : 'thread/start', {
      cwd, modelProvider: 'flow', approvalPolicy: 'never', sandbox: 'read-only', config,
      ...(resume ? { threadId: resume } : { dynamicTools })
    })
    if (reply.modelProvider !== 'flow' || !reply.thread?.id) throw Error('unexpected thread/provider')
    if (resume && reply.thread.id !== resume) throw Error('wrong resume id')
    owned.add(reply.thread.id)
    return reply.thread.id
  }
  async function turn(threadId, text) {
    if (!owned.has(threadId)) throw Error('unknown probe thread')
    return waitFor(turns, threadId, 'turn', reject => {
      request('turn/start', { threadId, input: [{ type: 'text', text }] }).catch(reject)
    })
  }
  async function unsubscribe(method, { threadId }) {
    if (method !== 'thread/unsubscribe' || !owned.has(threadId)) throw Error('unknown probe thread')
    return request(method, { threadId })
  }
  async function close() {
    child.stdin.end()
    const timer = setTimeout(() => child.kill(), 1500)
    await exited
    clearTimeout(timer)
  }
  return { request, unsubscribe, thread, turn, close, stop, send }
}

export async function startCodex({ root, config = '', onRequest, onTool }) {
  if (readdirSync(root).length) throw Error('expected an empty, isolated root')
  const cwd = join(root, 'repo')
  mkdirSync(cwd)
  let peer
  const fail = error => peer?.stop(error)
  const server = model(onRequest, fail)
  async function close() {
    server.close()
    server.closeAllConnections()
    await peer?.close()
  }
  try {
    server.listen(0, '127.0.0.1')
    await once(server, 'listening')
    const base = 'http://127.0.0.1:' + server.address().port + '/v1'
    const env = environment(root, base)
    mkdirSync(env.CODEX_HOME, { recursive: true })
    writeFileSync(join(env.CODEX_HOME, 'config.toml'), [
      'model = "gpt-5.4"', 'model_provider = "flow"', 'check_for_update_on_startup = false',
      'web_search = "disabled"', 'analytics.enabled = false', 'feedback.enabled = false',
      'cli_auth_credentials_store = "file"', 'features.shell_snapshot = false',
      '[projects.' + JSON.stringify(cwd) + ']', 'trust_level = "trusted"',
      '[model_providers.flow]', 'name = "flow"', 'base_url = "' + base + '"',
      'wire_api = "responses"', 'env_key = "FLOW_KEY"', 'request_max_retries = 0',
      'stream_max_retries = 0', config
    ].join('\n'))
    peer = startPeer(cwd, env, fail, onTool)
    const { userAgent } = await peer.request('initialize', {
      clientInfo: { name: 'lead_flow_probe', title: 'Meowo probe', version: '0.1.0' },
      capabilities: { experimentalApi: true }
    })
    peer.send({ method: 'initialized', params: {} })
    return { cwd, thread: peer.thread, request: peer.unsubscribe, turn: peer.turn, close,
      version: userAgent?.match(/\d+\.\d+\.\d+[\w.-]*/)?.[0] ?? 'unknown' }
  } catch (error) {
    await close()
    throw error
  }
}

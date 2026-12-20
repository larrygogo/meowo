// 独立运行 node scripts/lead-p0/flow.mjs。模型只读合成样本，两个真实 CLI 的请求经回环交给固定剧本。
import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { LeadEngine } from './engine.mjs'
import { runClaude } from './capabilities/claude.mjs'
import { startCodex } from './flow-codex.mjs'

const ticket = 'partial-review'
const request = '请修改样本 review.json，保留旧标题，允许单独回答一题。'
const question = '只回答一题时，其他题应继续待处理吗？'
const update = '补充要求，未答题保留 pending。'
const answer = '允许单项作答，未答题保留 pending。'
const summary = '已更新 review.json 并复测，未答题保留 pending。'
const task = { taskId: ticket, version: 1, body: request }
const dispatchPayload = JSON.stringify(task)
const before = { title: '验收', allowPartial: false, unanswered: 'skipped' }
const after = { title: '验收', allowPartial: true, unanswered: 'pending' }
const digest = value => createHash('sha256').update(value).digest('hex').slice(0, 16)
const bytes = value => Buffer.byteLength(value)
const order = [
  'recorded', 'dispatch', 'worker-ready', 'dispatch-ack', 'worker-question', 'user-queued', 'busy-deferred',
  'parent-idle', 'user-picked', 'user-processed', 'question-picked', 'answer-posted',
  'answer-received', 'worker-busy', 'parent-replied', 'parent-closed', 'worker-saved',
  'worker-verified', 'result-posted', 'delivery-deferred', 'parent-reopened', 'result-received'
]
const workerEvents = new Set(['worker-ready', 'worker-question', 'answer-received', 'worker-busy',
  'worker-saved', 'worker-verified', 'result-posted'])

export function checkTimeline(trace) {
  assert.notEqual(trace.parent, trace.worker)
  assert.deepEqual(trace.events.map(e => e.name), order, 'event order')
  let t = 0
  for (const e of trace.events) {
    assert.equal(e.session, workerEvents.has(e.name) ? trace.worker : trace.parent)
    assert.ok(e.ms >= t)
    t = e.ms
  }
  assert.deepEqual(trace.artifact, after)
  assert.deepEqual(trace.mcpCalls, ['dispatch', 'reply', 'status'])
  assert.deepEqual(trace.workerCalls, ['ask_lead', 'set_partial_review', 'check_partial_review', 'submit_review'])
  assert.deepEqual(trace.messages.map(e => e.kind), ['request', 'user', 'question', 'answer', 'user', 'result'])
  for (const item of trace.messages) {
    const toWorker = ['request', 'answer'].includes(item.kind)
    assert.equal(item.sender, item.kind === 'user' ? 'user' : toWorker ? trace.parent : trace.worker)
    assert.equal(item.target, toWorker ? trace.worker : trace.parent)
    assert.ok(item.bodyBytes > 0)
    if (item.kind !== 'user') {
      assert.equal(item.dispatch, trace.events.find(e => e.name === 'dispatch').dispatch)
      assert.equal(item.version, task.version)
    }
  }
  assert.equal(trace.state, 'submitted')
  assert.ok(trace.requests.every(r => r.bodyBytes > 0))
  assert.ok(trace.requests.some(r => r.agent === 'codex'))
  assert.ok(trace.requests.some(r => r.agent === 'claude'))
}

async function exercise(root, db) {
  const started = performance.now()
  const now = () => Math.round((performance.now() - started) * 10) / 10
  const events = [], requests = [], mcpCalls = [], messages = [], workerCalls = []
  const mark = (name, id, extra) => events.push({ ms: now(), name, session: digest(id), ...extra })
  const childHome = join(root, 'child'), parentHome = join(root, 'parent')
  mkdirSync(childHome)
  mkdirSync(parentHome)
  let parent, worker, version, modelCalls = 0, job, firstTurn
  const dispatched = Promise.withResolvers()
  const blocked = Promise.withResolvers()
  const release = Promise.withResolvers()
  let saving
  const claim = (target, kind, expected) => {
    const item = db.current.next(target)
    assert.equal(item?.kind, kind)
    assert.equal(item.target, target)
    assert.equal(item.body, expected)
    assert.equal(item.senderId, kind === 'user' ? null : target === parent ? worker : parent)
    messages.push({ ms: now(), kind, sender: item.senderId ? digest(item.senderId) : 'user',
      target: digest(item.target), bodyBytes: bytes(item.body),
      dispatch: item.dispatchId ? digest(item.dispatchId) : null, version: item.version })
    return item
  }
  const post = (source, kind, body) => {
    const { dispatchId, version } = job
    assert.ok(db.current.post(source, { id: kind, dispatchId, version, kind, body }))
  }
  // 只有子会话可以调用下面两个专用于样本的工具。参数不可指定文件路径或系统命令。
  const client = await startCodex({
    root: childHome,
    async onRequest(body, bodyBytes) {
      requests.push({ agent: 'codex', ms: now(), bodyBytes })
      const text = body.input.findLast(i => i.role === 'user').content.at(-1).text
      function message(text) {
        return { id: 'm' + modelCalls, type: 'message', role: 'assistant', content: [{ type: 'output_text', text }] }
      }
      function tool(name, args) {
        assert.ok(body.tools.some(t => t.name === name))
        return { id: 'fc' + modelCalls, type: 'function_call', call_id: 'call_' + modelCalls, name, arguments: JSON.stringify(args) }
      }
      if (++modelCalls === 1) {
        assert.equal(text, request)
        await dispatched.promise
        return tool('ask_lead', { question })
      }
      if (modelCalls === 2) {
        assert.ok(body.input.at(-1).output.includes('queued'))
        return message(question)
      }
      assert.equal(text, answer)
      if (modelCalls === 3) {
        mark('worker-busy', worker)
        blocked.resolve()
        await release.promise
        return tool('set_partial_review', { allowPartial: true, unanswered: 'pending' })
      }
      const result = body.input.at(-1)
      assert.equal(result.type, 'function_call_output')
      if (modelCalls === 4) {
        assert.ok(result.output.includes('saved'))
        return tool('check_partial_review', {})
      }
      if (modelCalls === 5) {
        assert.ok(result.output.includes('verified'))
        return tool('submit_review', { summary })
      }
      assert.equal(modelCalls, 6)
      assert.ok(result.output.includes('submitted'))
      return message(summary)
    },
    async onTool(p) {
      assert.equal(p.threadId, worker)
      workerCalls.push(p.tool)
      const data = JSON.parse(readFileSync(file, 'utf8'))
      const receipt = text => ({ success: true, contentItems: [{ type: 'inputText', text }] })
      if (p.tool === 'ask_lead') {
        assert.deepEqual(p.arguments, { question })
        post(p.threadId, 'question', p.arguments.question)
        mark('worker-question', p.threadId, { bodyBytes: bytes(p.arguments.question) })
        assert.ok(db.current.user(parent, { id: 'change', body: update }))
        mark('user-queued', parent, { bodyBytes: bytes(update) })
        assert.equal(db.current.next(parent), null)
        mark('busy-deferred', parent)
        return receipt('queued')
      }
      if (p.tool === 'set_partial_review') {
        assert.deepEqual(p.arguments, { allowPartial: true, unanswered: 'pending' })
        assert.deepEqual(data, before)
        writeFileSync(file, JSON.stringify({ ...data, ...p.arguments }))
        mark('worker-saved', p.threadId)
        return receipt('saved')
      }
      if (p.tool === 'check_partial_review') {
        assert.deepEqual(data, after)
        mark('worker-verified', p.threadId)
        return receipt('verified')
      }
      assert.equal(p.tool, 'submit_review')
      assert.deepEqual(p.arguments, { summary })
      assert.deepEqual(data, after)
      post(p.threadId, 'result', p.arguments.summary)
      mark('result-posted', p.threadId, { bodyBytes: bytes(p.arguments.summary) })
      return receipt('submitted')
    }
  })
  const appServerReadyMs = now()
  const file = join(client.cwd, 'review.json')
  async function startWorker(payload) {
    const received = JSON.parse(payload)
    assert.deepEqual(received, task)
    job = db.current.reserve(parent, { taskId: received.taskId, version: received.version })
    assert.ok(job.launch)
    mark('dispatch', parent, { dispatch: digest(job.dispatchId) })
    worker = await client.thread({
      dynamicTools: [
        { name: 'ask_lead', description: '向负责人提问', inputSchema: {
          type: 'object', properties: { question: { type: 'string' } }, required: ['question'], additionalProperties: false
        } },
        { name: 'submit_review', description: '提交样本与验证结果', inputSchema: {
          type: 'object', properties: { summary: { type: 'string' } }, required: ['summary'], additionalProperties: false
        } },
        { name: 'set_partial_review', description: '修改验收样本', inputSchema: {
          type: 'object', properties: { allowPartial: { type: 'boolean' }, unanswered: { type: 'string' } },
          required: ['allowPartial', 'unanswered'], additionalProperties: false
        } },
        { name: 'check_partial_review', description: '核对未答题状态和旧标题', inputSchema: {
          type: 'object', properties: {}, additionalProperties: false
        } }
      ]
    })
    db.current.bind(parent, job.dispatchId, worker)
    mark('worker-ready', worker)
    post(parent, 'request', received.body)
    const first = claim(worker, 'request', request)
    firstTurn = client.turn(worker, first.body).then(result => {
      db.current.ack(worker, first.id, first.claimId)
      assert.equal(result.text, question)
      assert.ok(result.items.some(i => i.type === 'dynamicToolCall' && i.status === 'completed'))
    })
    firstTurn.catch(() => {}) // 先向主会话确认已派发，回合结果由下方屏障核实。
    return 'dispatched'
  }

  async function coordinate(prompt, response, action, onTool) {
    if (parent) db.current.setState(parent, 'busy')
    let sent = false, receipt
    const expected = action === 'reply' ? answer : action === 'dispatch' ? dispatchPayload : ticket
    const result = await runClaude({
      root: parentHome, cwd: client.cwd, session: parent, prompt,
      async onRequest(body, bodyBytes) {
        requests.push({ agent: 'claude', ms: now(), bodyBytes })
        const latest = JSON.stringify(body.messages.at(-1))
        if (!sent) {
          assert.ok(latest.includes(prompt))
          if (action === 'reply') assert.ok(JSON.stringify(body.messages).includes(update))
          if (action) {
            sent = true
            return { type: 'tool_use', id: 'toolu_' + action, name: 'mcp__lead__' + action,
              input: { ticket: expected } }
          }
        } else {
          assert.ok(receipt && latest.includes(receipt))
          if (action === 'dispatch') {
            // 模拟模型刻意延后最后一个字，确保问题和插话到达时父回合仍未退出。
            mark('dispatch-ack', parent)
            dispatched.resolve()
            await firstTurn
          }
        }
        return { type: 'text', text: response }
      },
      async onTool(name, input) {
        assert.equal(name, action)
        assert.equal(input.ticket, expected)
        mcpCalls.push(name)
        receipt = await onTool(input.ticket)
        return receipt
      }
    })
    assert.equal(result.calls.length, action ? 1 : 0)
    assert.equal(result.text, response)
    if (parent) assert.equal(result.session, parent)
    parent = result.session
    version = result.version
    db.current.setState(parent, 'idle')
  }

  try {
    writeFileSync(file, JSON.stringify(before))
    const parentPrompt = performance.now()
    await coordinate('记录改造想法，暂不实施。', '已记录')
    const parentLaunchAndFirstTurn = Math.round((performance.now() - parentPrompt) * 10) / 10
    mark('recorded', parent)
    await coordinate(request, '已委派', 'dispatch', startWorker)
    mark('parent-idle', parent)
    const change = claim(parent, 'user', update)
    mark('user-picked', parent)
    await coordinate(change.body, '已记录待处理规则')
    db.current.ack(parent, change.id, change.claimId)
    mark('user-processed', parent)
    const inquiry = claim(parent, 'question', question)
    mark('question-picked', parent)
    await coordinate(inquiry.body, '已回复', 'reply', text => {
      post(parent, 'answer', text)
      mark('answer-posted', parent, { bodyBytes: bytes(text) })
      return 'replied'
    })
    db.current.ack(parent, inquiry.id, inquiry.claimId)
    const reply = claim(worker, 'answer', answer)
    mark('answer-received', worker)
    db.current.setState(worker, 'busy')
    saving = client.turn(worker, reply.body)
    // 通过真实请求建立屏障。父会话在工作者尚未交付时必须能处理另一条用户消息。
    await Promise.race([blocked.promise, saving.then(() => { throw Error('worker did not pause') })])
    const query = '当前进度如何？'
    db.current.user(parent, { id: 'status', body: query })
    const status = claim(parent, 'user', query)
    await coordinate(status.body, '子任务仍在执行', 'status', () => db.current.status(parent, ticket).state)
    db.current.ack(parent, status.id, status.claimId)
    assert.equal(db.current.status(parent, ticket).state, 'running')
    mark('parent-replied', parent)
    db.current.setState(parent, 'closed')
    mark('parent-closed', parent)
    release.resolve()
    const result = await saving
    assert.equal(result.text, summary)
    const operations = result.items.filter(i => i.type === 'dynamicToolCall')
    assert.deepEqual(operations.map(i => i.status), ['completed', 'completed', 'completed'])
    db.current.ack(worker, reply.id, reply.claimId)
    db.current.close()
    db.current = new LeadEngine(db.path)
    assert.equal(db.current.next(parent), null)
    mark('delivery-deferred', parent)
    db.current.setState(parent, 'idle')
    mark('parent-reopened', parent)
    const item = claim(parent, 'result', summary)
    await coordinate(item.body, '已收到，等待验收')
    db.current.ack(parent, item.id, item.claimId)
    assert.equal(db.current.next(parent), null)
    mark('result-received', parent)
    const ms = name => events.find(e => e.name === name).ms
    const delta = (from, to) => Math.round((ms(to) - ms(from)) * 10) / 10
    const skill = new URL('../../app/src-tauri/crates/meowo-agent/src/lead_assets/SKILL.md', import.meta.url)
    const trace = {
      scope: 'CLI + local scripted models + Node SQLite probe, not Tauri or live model',
      parent: digest(parent), worker: digest(worker), node: process.version, claude: version, codex: client.version,
      state: db.current.status(parent, ticket).state, mcpCalls, workerCalls, messages,
      artifact: JSON.parse(readFileSync(file, 'utf8')),
      timingMs: { appServerReadyMs, parentLaunchAndFirstTurn,
        workerThreadStart: delta('dispatch', 'worker-ready'), interruptionWait: delta('user-queued', 'user-picked'),
        interruptionRoundTrip: delta('user-queued', 'user-processed'),
        statusDuringWork: delta('worker-busy', 'parent-replied'), resumedDelivery: delta('parent-reopened', 'result-received') },
      sourceSkillBytes: readFileSync(skill).length, events, requests
    }
    checkTimeline(trace)
    return trace
  } finally {
    dispatched.resolve()
    release.resolve()
    await firstTurn?.catch(() => {})
    await saving?.catch(() => {})
    await client.close()
  }
}

export async function runFlow() {
  const root = mkdtempSync(join(tmpdir(), 'lead-p0-flow-'))
  const db = { path: join(root, 'test.db') }
  try {
    db.current = new LeadEngine(db.path)
    return await exercise(root, db)
  } finally {
    db.current?.close()
    rmSync(root, { recursive: true, force: true, maxRetries: 5 })
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    console.log(JSON.stringify(await runFlow(), null, 2))
  } catch {
    // 隔离环境的路径、CLI 原始错误保留给本地测试，避免混入可分享的时间线。
    console.error('探针未完成。设置 LEAD_P0_CLI=1 并运行 node --test scripts/lead-p0/flow.test.mjs 排查。')
    process.exitCode = 1
  }
}

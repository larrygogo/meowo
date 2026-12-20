import test from 'node:test'
import assert from 'node:assert/strict'
import { runFlow, checkTimeline } from './flow.mjs'

test('时间线不能缺少真实执行结果', () => {
  assert.throws(() => checkTimeline({ events: [], parent: 'p', worker: 'w' }), /event order/)
})

test('真实主子会话并发、插话、恢复后只送达一次成果', { skip: process.env.LEAD_P0_CLI !== '1' }, async () => {
  const trace = await runFlow()
  checkTimeline(trace)
  assert.deepEqual(trace.workerCalls, ['ask_lead', 'set_partial_review', 'check_partial_review', 'submit_review'])
  assert.equal(trace.messages.filter(e => e.kind === 'request' && e.bodyBytes > 10).length, 1)
  assert.equal(trace.messages.filter(e => e.kind === 'result' && e.sender === trace.worker).length, 1)
  const noClose = trace.events.filter(e => e.name !== 'delivery-deferred')
  const last = trace.events.at(-1)
  assert.throws(() => checkTimeline({ ...trace, events: noClose }), /event order/)
  assert.throws(() => checkTimeline({ ...trace, events: [...trace.events, last] }), /event order/)
  assert.throws(() => checkTimeline({ ...trace, worker: trace.parent }))
  assert.throws(() => checkTimeline({ ...trace, artifact: { ...trace.artifact, allowPartial: false } }))
  const stale = structuredClone(trace)
  stale.events.find(e => e.name === 'worker-saved').session = trace.parent
  assert.throws(() => checkTimeline(stale))
  const wrongSender = structuredClone(trace)
  wrongSender.messages.find(e => e.kind === 'question').sender = trace.parent
  assert.throws(() => checkTimeline(wrongSender))
})

import test from 'node:test'
import assert from 'node:assert/strict'
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { startCodex } from './flow-codex.mjs'

test('探针拒绝复用非空目录', async t => {
  const root = mkdtempSync(join(tmpdir(), 'meowo-flow-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  writeFileSync(join(root, 'existing'), 'keep')
  await assert.rejects(startCodex({ root, onRequest() {} }), /empty/)
})

test('本机 Codex 从隔离模型取得对应回执', { skip: process.env.LEAD_P0_CLI !== '1' }, async t => {
  const root = mkdtempSync(join(tmpdir(), 'meowo-flow-'))
  t.after(() => rmSync(root, { recursive: true, force: true, maxRetries: 5 }))
  const received = []
  const client = await startCodex({ root, onRequest(body) {
    const last = body.input.findLast(i => i.role === 'user')
    const prompt = last.content[0].text
    received.push(prompt)
    return { type: 'message', role: 'assistant', id: 'probe', content: [{ type: 'output_text', text: 'ACK ' + prompt }] }
  } })
  try {
    const other = '00000000-0000-0000-0000-000000000000'
    await assert.rejects(client.thread({ resume: other }), /unknown probe thread/)
    await assert.rejects(client.turn(other, 'foreign-prompt'), /unknown probe thread/)
    await assert.rejects(client.request('thread/unsubscribe', { threadId: other }), /unknown probe thread/)
    const id = await client.thread()
    const { text } = await client.turn(id, 'probe-input')
    assert.deepEqual(received, ['probe-input'])
    assert.equal(text, 'ACK probe-input')
  } finally {
    await client.close()
  }
})

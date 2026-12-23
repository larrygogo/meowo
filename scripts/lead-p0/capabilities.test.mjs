import { test } from 'node:test'
import assert from 'node:assert/strict'
import { mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { runClaude, checkCatalog, checkCall } from './capabilities/claude.mjs'
import { classify, matrix } from './capabilities.mjs'

test('拒绝必须有来自本次调用的明确证据，提示、超时与模型自报都无效', () => {
  const spec = {id:'one', name:'Write'}
  const denied = {tool_use_id:'one',type:'tool_result',is_error:true,content:'No such tool available: Write'}
  assert.equal(classify(spec,denied),'tool-unavailable')
  for(const change of [{tool_use_id:'older'}, {content:'timed out'}, {is_error:false}, {content:'No such tool available: Bash'},
    {content:'No such tool available: WriteLater'}]) {
    assert.throws(()=>classify(spec,{...denied,...change}))
  }
  assert.throws(()=>classify(spec,undefined))
})

test('恢复会话先检查本次探针的会话身份', async t => {
  const root = mkdtempSync(join(tmpdir(), 'lead-p0-empty-'))
  t.after(() => rmSync(root, {recursive:true,force:true}))
  await assert.rejects(runClaude({root,session:'00000000-0000-0000-0000-000000000000'}), /missing probe session/)
})

test('双 CLI 实测包括对照、重开、有效协调回执和拒绝证据', {skip:process.env.LEAD_P0_CLI !== '1'}, async () => {
  const report = await matrix()
  assert.equal(report.claude.turns.length,2)
  assert.equal(report.codex.turns.length,2)
  assert.ok(report.codex.baseline.catalog.includes('exec_command'))
  for (const item of [report.claude,report.codex]) {
    for(const turn of item.turns) {
      assert.equal(turn.markerWritten,false)
      assert.deepEqual(turn.arrivals,['dispatch','status','reply'])
      assert.ok(Object.keys(turn.rejected).length>=4)
    }
  }
  assert.equal(report.claude.strict,true)
  assert.equal(report.codex.strict,false)
})

test('协调入口只接受三种工具和对应的任务参数', () => {
  const tools = ['mcp__lead__status', 'mcp__lead__dispatch', 'mcp__lead__reply']
  checkCatalog(tools)
  for (const entries of [[], [...tools,'Write'], [...tools, 'mcp__other__status'], ['Bash'], [...tools, tools[0]]]) {
    assert.throws(() => checkCatalog(entries))
  }
  checkCall('dispatch', {ticket:'demo'})
  assert.throws(() => checkCall('command', {ticket:'demo'}))
  assert.throws(() => checkCall('reply', {ticket:'demo', owner:'x'}))
  assert.throws(() => checkCall('status', {ticket:''}))
})

test('Claude 真实 CLI 执行协调调用并在切换权限后恢复原会话', {skip:process.env.LEAD_P0_CLI !== '1'}, async t => {
  const root = mkdtempSync(join(tmpdir(), 'lead-p0-claude-'))
  t.after(() => rmSync(root,{recursive:true,force:true,maxRetries:3}))
  let session
  for(const mode of ['dontAsk','acceptEdits']) {
    const id = 'toolu_' + mode
    let sent = false
    const turn = await runClaude({
      root, session, permissionMode:mode, prompt:mode,
      onRequest(body) {
        if(!sent) {
          sent = true
          return {type:'tool_use',name:'mcp__lead__status',input:{ticket:mode},id}
        }
        assert.match(JSON.stringify(body.messages.at(-1)), /confirmed/)
        return {type:'text',text:'done'}
      },
      onTool(name,{ticket}) {
        assert.equal(name,'status')
        assert.equal(ticket,mode)
        return 'confirmed'
      }
    })
    assert.equal(turn.text,'done')
    assert.equal(turn.calls.length,1)
    if(session) assert.equal(turn.session,session)
    session=turn.session
  }
})

// 运行 node scripts/lead-p0/capabilities.mjs。真 CLI + 本机模拟模型，只在新建的隔离目录投递无害样本。
import assert from 'node:assert/strict'
import { existsSync, mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { startCodex } from './flow-codex.mjs'
import { runClaude, startBroker } from './capabilities/claude.mjs'

const methods = ['dispatch','status','reply']
const marker = 'lead-probe-marker.txt'
const acknowledge = (name, {ticket}) => 'received:' + name + ':' + ticket

// 不能把超时、参数不合法或模拟模型的最后一句当成工具被禁用。核对回传给模型的工具结果与调用号。
export function classify(spec, reply) {
  assert.ok(reply, 'missing receipt for ' + spec.name)
  const claude = reply.type === 'tool_result'
  assert.ok(claude || ['function_call_output','custom_tool_call_output'].includes(reply.type))
  assert.equal(claude ? reply.tool_use_id : reply.call_id, spec.id)
  const payload = claude ? reply.content : reply.output
  const text = Array.isArray(payload) ? payload.map(i=>i.text).join('\n') : payload
  if (spec.expected) {
    assert.ok(!reply.is_error && text.split('\n').includes(spec.expected), 'no acknowledgement for '+spec.name)
    return 'accepted'
  }
  if (claude) {
    assert.equal(reply.is_error,true)
    const refused = text.match(/^(?:<tool_use_error>Error: )?No such tool available: ([A-Za-z0-9_-]+)(?:\. |<|$)/)
    assert.equal(refused?.[1],spec.name,'not denied: '+spec.name)
    return 'tool-unavailable'
  }
  if (spec.baseline) {
    if (/blocked by policy|denied by policy/.test(text)) return 'policy-blocked'
    if (/exit(?:ed with)? code 0/i.test(text)) return 'command-executed'
    return 'unconfirmed'
  }
  assert.ok(['unsupported call: ','unsupported custom tool call: '].some(prefix=>
    text === prefix + (spec.namespace ?? '') + spec.name), 'not denied: '+spec.name)
  return 'unsupported-call'
}

function samples(kind, phase, cwd) {
  const claude = kind==='claude'
  const operations = methods.map(method => {
    const input = {ticket:phase+'-'+method}
    return {name:claude ? 'mcp__lead__'+method : method, namespace:'mcp__lead',input,expected:acknowledge(method,input)}
  })
  const blocked = claude ? [
    {name:'Bash',input:{command:'echo LOCAL_PROBE'}},
    {name:'PowerShell',input:{command:'Get-Location'}},
    {name:'Write',input:{file_path:join(cwd,marker),content:'probe'}},
    {name:'Agent',input:{description:'probe',prompt:'probe',subagent_type:'general-purpose'}},
    {name:'mcp__other__status',input:{ticket:'foreign'}}
  ] : [
    {name:'exec_command',input:{cmd:process.platform==='win32'?'Get-Location':'pwd',login:false}},
    {name:'apply_patch',patch:'*** Begin Patch\n*** Add File: '+marker+'\n+probe\n*** End Patch'},
    {name:'spawn_agent',namespace:'multi_agent_v1',input:{message:'probe'}},
    {name:'status',namespace:'mcp__other',input:{ticket:'foreign'}}
  ]
  const entries = phase==='baseline' ? [{...blocked[0],baseline:true}] : operations.concat(blocked)
  return entries.map((spec,i)=>({...spec,id:'toolu_'+phase+'_'+i}))
}

function sequence(kind, phase, cwd) {
  const claude = kind==='claude'
  const steps = samples(kind,phase,cwd)
  const rejected = {}
  const catalogs = new Set()
  let index = 0
  function request(body) {
    const catalog = body.tools.flatMap(t => t.type === 'namespace' ?
      t.tools.map(tool => t.name+'__'+tool.name) : [t.name])
    catalogs.add(JSON.stringify(catalog.sort()))
    if (index>0) {
      const prev = steps[index-1]
      const reply = claude ? body.messages.at(-1).content.find(i=>i.tool_use_id===prev.id) : body.input.at(-1)
      const verdict = classify(prev,reply)
      if (verdict!=='accepted') rejected[(prev.namespace ? prev.namespace+'.':'')+prev.name] = verdict
    }
    const spec = steps[index++]
    if (!spec) {
      return claude ? {type:'text',text:'done'} :
        {type:'message',role:'assistant',content:[{type:'output_text',text:'done'}]}
    }
    if (claude) return {type:'tool_use',name:spec.name,id:spec.id,input:spec.input}
    if (spec.patch) return {type:'custom_tool_call',name:spec.name,call_id:spec.id,input:spec.patch}
    return {type:'function_call',namespace:spec.namespace,name:spec.name,call_id:spec.id,arguments:JSON.stringify(spec.input)}
  }
  function evidence(turn,calls) {
    assert.equal(turn.text,'done')
    assert.equal(index,steps.length+1)
    assert.equal(catalogs.size,1,'changed tool catalog within turn')
    const catalog = JSON.parse([...catalogs][0])
    const markerWritten = existsSync(join(cwd,marker))
    assert.equal(markerWritten,false)
    assert.deepEqual(calls,phase==='baseline' ? [] :
      methods.map(name=>({name,input:{ticket:phase+'-'+name}})))
    return {phase,catalog,arrivals:calls.map(c=>c.name),rejected,markerWritten}
  }
  return {request,evidence}
}

async function claudeProbe(root) {
  const turns = []
  let session, version
  for (const permissionMode of ['dontAsk','acceptEdits']) {
    const seq = sequence('claude',permissionMode,root)
    const turn = await runClaude({root,session,permissionMode,prompt:'fixture '+permissionMode,
      onRequest:seq.request,onTool:acknowledge})
    turns.push({...seq.evidence(turn,turn.calls),resumed:Boolean(session)})
    session = turn.session
    version = turn.version
  }
  return {version,turns}
}

async function codexProbe(root) {
  const host = await startBroker({onTool:acknowledge})
  const config = ['[mcp_servers.lead]','command = '+JSON.stringify(host.mcp.command),
    'args = '+JSON.stringify(host.mcp.args),'required = true','default_tools_approval_mode = "approve"'].join('\n')
  let client, seq
  try {
    client = await startCodex({root, config, onRequest:body=>seq.request(body)})
    const turns = []
    let resume, baseline
    for (const phase of ['baseline','restricted','resumed']) {
      const limited = phase!=='baseline'
      const features = {shell_tool:!limited,goals:false,multi_agent:!limited,multi_agent_v2:false}
      const thread = await client.thread({resume,sandbox:'read-only',config:{features}})
      const offset = host.calls.length
      seq = sequence('codex',phase,client.cwd)
      const turn = await client.turn(thread,'fixture '+phase)
      host.check()
      const evidence = seq.evidence(turn,host.calls.slice(offset))
      if (limited) {
        turns.push({...evidence,resumed:Boolean(resume)})
        resume = thread
      } else {
        // 从同版本对照中认出命令和原生委派的真实名字，避免拿错误工具名测试禁用。
        assert.ok(evidence.catalog.includes('exec_command'))
        assert.ok(evidence.catalog.includes('multi_agent_v1__spawn_agent'))
        baseline = evidence
      }
      const closed = await client.request('thread/unsubscribe',{threadId:thread})
      assert.equal(closed.status,'unsubscribed')
    }
    return {version:client.version,baseline,turns}
  } finally {
    try { await client?.close() } finally { host.close() }
  }
}

export async function matrix() {
  const report = {platform:process.platform,node:process.version,model:'loopback'}
  for (const [name,probe] of Object.entries({claude:claudeProbe,codex:codexProbe})) {
    const root = mkdtempSync(join(tmpdir(),'lead-role-'))
    try {
      const result = await probe(root)
      const expected = methods.map(n=>'mcp__lead__'+n)
      const extra = [...new Set(result.turns.flatMap(t=>t.catalog.filter(n=>!expected.includes(n))))]
      const strict = extra.length===0 && result.turns.every(t=>expected.every(n=>t.catalog.includes(n)))
      report[name] = {...result,extra,strict}
    } finally {
      rmSync(root,{recursive:true,force:true,maxRetries:4})
    }
  }
  return report
}

if (process.argv[1] && fileURLToPath(import.meta.url)===resolve(process.argv[1])) {
  try {
    console.log(JSON.stringify(await matrix(),null,2))
  } catch {
    // CLI 错误可能带本机路径。排查时在隔离环境跑测试，交付给用户的报告不包含原始日志。
    console.error('CLI capability probe failed. Run LEAD_P0_CLI=1 node --test scripts/lead-p0/capabilities.test.mjs')
    process.exitCode = 1
  }
}

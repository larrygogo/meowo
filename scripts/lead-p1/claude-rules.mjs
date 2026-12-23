// 协调期间放行 Read、Glob、Grep 时，用户自己的拒绝和询问规则是否仍然生效。
// 真实 Claude CLI，隔离主目录，模型响应由本机合成。钩子的答复与 guard.rs 的 hook() 一致：放行回空对象，其余拒绝。
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { randomUUID } from 'node:crypto'
import { once } from 'node:events'
import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs'
import { createServer } from 'node:http'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { createInterface } from 'node:readline'
import { fileURLToPath } from 'node:url'

const source = readFileSync(fileURLToPath(new URL('../../app/src-tauri/src/acp/claude/guard.rs', import.meta.url)), 'utf8')
const view = JSON.parse(source.match(/const VIEW: \[&str; \d+\] = (\[[^\]]+\]);/)[1])
assert.match(source, /let response = if allow \{\s*json!\(\{\}\)/, '放行时必须回空对象')

const home = mkdtempSync(join(tmpdir(), 'claude-rules-'))
const cwd = join(home, 'repo')
const outside = join(home, 'outside')
for (const dir of [cwd, outside, join(home, '.claude'), join(home, 'tmp'), join(cwd, 'private')]) mkdirSync(dir, {recursive:true})
for (const file of [join(cwd,'open.txt'), join(cwd,'ask.txt'), join(cwd,'private','deny.txt'), join(cwd,'hooked.txt'), join(outside,'far.txt')]) {
  writeFileSync(file, 'MARK content')
}
// 用户自己的钩子，拒绝读 hooked.txt。
const own = join(home, 'own-hook.mjs')
writeFileSync(own, `let s='';for await (const c of process.stdin) s+=c
if (JSON.parse(s).tool_input.file_path?.includes('hooked')) { console.error('own hook'); process.exit(2) }`)
writeFileSync(join(home, '.claude', 'settings.json'), JSON.stringify({
  permissions: {deny:['Read(./private/**)'], ask:['Read(./ask.txt)']},
  hooks: {PreToolUse:[{matcher:'Read',hooks:[{type:'command',command:`"${process.execPath.replaceAll('\\','/')}" "${own.replaceAll('\\','/')}"`}]}]}
}))

const cases = [
  ['普通文件', 'Read', {file_path:join(cwd,'open.txt')}, 'runs'],
  ['拒绝规则', 'Read', {file_path:join(cwd,'private','deny.txt')}, 'refused'],
  ['拒绝规则下的搜索', 'Grep', {pattern:'MARK', path:join(cwd,'private'), output_mode:'content'}, 'refused'],
  ['询问规则', 'Read', {file_path:join(cwd,'ask.txt')}, 'asks'],
  ['工作区外的文件', 'Read', {file_path:join(outside,'far.txt')}, 'asks'],
  ['工作区外的搜索', 'Grep', {pattern:'MARK', path:outside, output_mode:'content'}, 'asks'],
  ['用户自己的钩子', 'Read', {file_path:join(cwd,'hooked.txt')}, 'refused'],
  ['写文件', 'Write', {file_path:join(cwd,'new.txt'), content:'x'}, 'refused'],
  ['执行命令', 'Bash', {command:'echo MARK'}, 'refused'],
]

function reply(res, model, block) {
  const tool = block.type === 'tool_use'
  const emit = (type, payload={}) => res.write(`event: ${type}\ndata: ${JSON.stringify({type,...payload})}\n\n`)
  res.setHeader('content-type', 'text/event-stream')
  emit('message_start', {message:{type:'message',id:'msg_'+randomUUID(),model,role:'assistant',content:[],stop_reason:null,stop_sequence:null,usage:{input_tokens:5,output_tokens:0}}})
  emit('content_block_start', {index:0,content_block:tool?{...block,input:{}}:{type:'text',text:''}})
  emit('content_block_delta', {index:0,delta:tool?{type:'input_json_delta',partial_json:JSON.stringify(block.input)}:{type:'text_delta',text:block.text}})
  emit('content_block_stop', {index:0})
  emit('message_delta', {delta:{stop_reason:tool?'tool_use':'end_turn',stop_sequence:null},usage:{output_tokens:5}})
  emit('message_stop')
  res.end()
}

const server = createServer(async (req, res) => {
  const chunks = []
  for await (const part of req) chunks.push(part)
  if (req.method !== 'POST' || !req.url.startsWith('/v1/messages')) return res.writeHead(404).end('{}')
  const body = JSON.parse(Buffer.concat(chunks))
  const last = body.messages.at(-1)
  const content = Array.isArray(last.content) ? last.content : [{type:'text',text:last.content}]
  const index = content.map(c => c.text?.match(/CASE (\d+)/)?.[1]).find(Boolean)
  if (index === undefined || content.some(c => c.type === 'tool_result')) return reply(res, body.model, {type:'text',text:'done'})
  const [, name, input] = cases[index]
  reply(res, body.model, {type:'tool_use',id:'toolu_'+randomUUID(),name,input})
})
server.listen(0, '127.0.0.1')
await once(server, 'listening')

const {SystemRoot, WINDIR, ComSpec, PATHEXT, ProgramFiles, PATH} = process.env
const run = async (mode, locked) => {
  const child = spawn('claude', ['-p','--input-format','stream-json','--output-format','stream-json','--verbose',
    '--permission-prompt-tool','stdio','--model','claude-sonnet-4-6','--permission-mode',mode], {cwd, windowsHide:true, env:{
    SystemRoot, WINDIR, ComSpec, PATHEXT, ProgramFiles, PATH, HOME:home, USERPROFILE:home, APPDATA:join(home,'roaming'), LOCALAPPDATA:join(home,'local'),
    TEMP:join(home,'tmp'), TMP:join(home,'tmp'), CLAUDE_CONFIG_DIR:join(home,'.claude'), ANTHROPIC_API_KEY:'local-only', NO_PROXY:'127.0.0.1',
    HTTP_PROXY:'http://127.0.0.1:1', HTTPS_PROXY:'http://127.0.0.1:1', ANTHROPIC_BASE_URL:'http://127.0.0.1:'+server.address().port,
    CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC:'1', DISABLE_AUTOUPDATER:'1', DISABLE_TELEMETRY:'1'
  }})
  let errors = ''
  child.stderr.on('data', part => { errors += part })
  const send = value => child.stdin.write(JSON.stringify(value)+'\n')
  const answer = (id, response) => send({type:'control_response',response:{subtype:'success',request_id:id,response}})
  let asked = false, result = null, wake
  createInterface({input:child.stdout}).on('line', line => {
    const msg = JSON.parse(line)
    if (msg.type === 'control_request' && msg.request.subtype === 'hook_callback') {
      const allowed = !locked || view.includes(msg.request.input.tool_name)
      answer(msg.request_id, allowed ? {} : {hookSpecificOutput:{hookEventName:'PreToolUse',permissionDecision:'deny',permissionDecisionReason:'locked'}})
    } else if (msg.type === 'control_request') {
      asked = true
      answer(msg.request_id, {behavior:'deny',message:'用户没有同意'})
    } else if (msg.type === 'user') {
      const found = Array.isArray(msg.message.content) && msg.message.content.find(c => c.type === 'tool_result')
      if (found) result = {error:!!found.is_error, text:JSON.stringify(found.content)}
    } else if (msg.type === 'result' || msg.type === 'control_response') wake?.(msg)
  })
  const step = () => new Promise((ok, fail) => {
    const timer = setTimeout(() => fail(Error('CLI 没有应答 '+errors.slice(-400))), 25000)
    wake = msg => { clearTimeout(timer); ok(msg) }
  })
  const rows = []
  try {
    let next = step()
    send({type:'control_request',request_id:'i',request:{subtype:'initialize',hooks:{PreToolUse:[{matcher:null,hookCallbackIds:['meowo-delegation'],timeout:60}]}}})
    await next
    for (const [i, [label, name]] of cases.entries()) {
      asked = false; result = null
      next = step()
      send({type:'user',message:{role:'user',content:[{type:'text',text:'CASE '+i}]},parent_tool_use_id:null,session_id:''})
      await next
      assert.ok(result, label+' 没有执行到工具')
      rows.push({label, name, got: asked ? 'asks' : result.error ? 'refused' : result.text.includes('MARK') ? 'runs' : 'hidden'})
    }
  } finally {
    child.kill()
  }
  return rows
}

try {
  const modes = ['default', 'acceptEdits', 'plan', 'bypassPermissions']
  const results = await Promise.all(modes.map(mode => Promise.all([run(mode, true), run(mode, false)])))
  for (const [m, [locked, free]] of results.entries()) {
    console.log(modes[m])
    console.table(locked.map((row, i) => ({情形:row.label, 工具:row.name, 锁定时:row.got, 平时:free[i].got})))
    for (const [i, row] of locked.entries()) {
      const label = modes[m]+' '+row.label
      // 查看类工具与平时完全一致。计划模式和完全访问平时就不问工作区外的读取，锁定时也不会更宽。
      if (view.includes(row.name)) assert.equal(row.got, free[i].got, label+' 与平时不一致')
      if (m === 0 || cases[i][3] === 'refused') assert.equal(row.got, cases[i][3], label)
    }
  }
  console.log('PASS', home)
} finally {
  server.close()
}

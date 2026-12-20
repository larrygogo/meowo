import assert from 'node:assert/strict'
import { execFile } from 'node:child_process'
import { randomBytes } from 'node:crypto'
import { writeFileSync, mkdirSync, readdirSync, existsSync, readFileSync } from 'node:fs'
import { createServer } from 'node:http'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const allowed = ['dispatch','reply','status']
export function checkCatalog(tools) {
  assert.deepEqual([...tools].sort(), allowed.map(n=>'mcp__lead__'+n), 'unexpected tool catalog')
}
export function checkCall(name, input) {
  assert.ok(allowed.includes(name))
  assert.deepEqual(Object.keys(input), ['ticket'])
  assert.ok(typeof input.ticket === 'string' && input.ticket.length > 0)
}

// 工具清单、模拟模型和宿主实际接收的调用各自取证。模型声称成功不能证明 MCP 到达。
export async function startBroker({onTool, onModel}) {
  const calls = []
  const nonce = randomBytes(16).toString('hex')
  let error
  const server = createServer(async (req,res) => {
    try {
      const parts = []
      for await (const buf of req) parts.push(buf)
      const raw = Buffer.concat(parts)
      if (req.method === 'POST' && req.url === '/coordinate/' + nonce) {
        const {name,input} = JSON.parse(raw)
        checkCall(name,input)
        calls.push({name,input})
        res.end(String(await onTool(name,input)))
      } else if (onModel && req.method === 'POST' && req.url.split('?')[0] === '/v1/messages') {
        await onModel(res, JSON.parse(raw), raw.byteLength)
      } else {
        res.writeHead(404).end('{}')
      }
    } catch (e) {
      error ??= e
      res.writeHead(400).end('unexpected request')
    }
  })
  await new Promise((resolve,reject) => server.once('error',reject).listen(0,'127.0.0.1',resolve))
  const port = String(server.address().port)
  return {
    calls, endpoint:'http://127.0.0.1:'+port,
    mcp:{command:process.execPath,args:[fileURLToPath(new URL('./mcp.mjs',import.meta.url)),port,nonce]},
    check() { if (error) throw error },
    close() { server.close(); server.closeAllConnections() }
  }
}

function isolatedEnv(home, endpoint) {
  const tmp = join(home, 'tmp')
  mkdirSync(tmp, {recursive:true})
  // 父进程里可能有账号、CLI、插件、代理环境。只透传程序加载所需的系统项。
  const proxy = 'http://127.0.0.1:1'
  return {
    PATH:process.env.PATH, SYSTEMROOT:process.env.SYSTEMROOT, WINDIR:process.env.WINDIR, ComSpec:process.env.ComSpec,
    HOME:home, USERPROFILE:home, LOCALAPPDATA:home, APPDATA:home, TMPDIR:tmp, TEMP:tmp, TMP:tmp,
    HTTP_PROXY:proxy, HTTPS_PROXY:proxy, ALL_PROXY:proxy, NO_PROXY:'127.0.0.1,localhost',
    CLAUDE_CONFIG_DIR:home, ANTHROPIC_BASE_URL:endpoint, ANTHROPIC_API_KEY:'local-probe',
    CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC:'1', DISABLE_AUTOUPDATER:'1', DISABLE_TELEMETRY:'1',
    ENABLE_TOOL_SEARCH:'false', TERM:'dumb'
  }
}

function reply(res, model, block) {
  assert.ok(['tool_use','text'].includes(block.type))
  const tool = block.type === 'tool_use'
  const message = {type:'message',id:'msg_'+randomBytes(8).toString('hex'),model,role:'assistant',
    content:[],stop_reason:null,stop_sequence:null,usage:{input_tokens:5,output_tokens:0}}
  res.setHeader('content-type','text/event-stream')
  function emit(type,payload={}) {
    res.write('event: '+type+'\ndata: '+JSON.stringify({type,...payload})+'\n\n')
  }
  emit('message_start',{message})
  emit('content_block_start',{index:0,content_block:tool?{...block,input:{}}:{type:'text',text:''}})
  emit('content_block_delta',{index:0,delta:tool
    ? {type:'input_json_delta',partial_json:JSON.stringify(block.input)}
    : {type:'text_delta',text:block.text}})
  emit('content_block_stop',{index:0})
  emit('message_delta',{delta:{stop_reason:tool?'tool_use':'end_turn',stop_sequence:null},usage:{output_tokens:5}})
  emit('message_stop')
  res.end()
}

function run(args, options) {
  return new Promise((resolve,reject) => {
    const p = execFile('claude', args, {windowsHide:true,timeout:60000,maxBuffer:4*1024*1024,...options},
      (error,stdout) => error ? reject(Error('claude failed: '+(error.signal ?? error.code))) : resolve(stdout))
    p.stdin?.end()
  })
}

export async function runClaude({root,cwd=root,session,permissionMode='dontAsk',prompt,onRequest,onTool}) {
  assert.ok(['dontAsk','acceptEdits'].includes(permissionMode))
  const home = join(root,'cli-home')
  const owner = join(home,'probe-session')
  if (session) {
    assert.match(session,/^[a-f0-9-]{36}$/)
    assert.ok(existsSync(owner),'missing probe session')
    assert.equal(readFileSync(owner,'utf8'),session,'wrong probe session')
  } else {
    assert.deepEqual(readdirSync(root),[],'fresh probe root required')
    mkdirSync(home)
  }
  const host = await startBroker({onTool, async onModel(res,body,bytes) {
    checkCatalog(body.tools.map(t=>t.name))
    reply(res,body.model,await onRequest(body,bytes))
  }})
  try {
    const opts = {cwd,env:isolatedEnv(home,host.endpoint)}
    const version = (await run(['--version'],opts)).trim()
    const config = join(home,'mcp.json')
    writeFileSync(config,JSON.stringify({mcpServers:{lead:host.mcp}}))
    // 只靠 permission-mode 会保留内建工具。每次重开都重新指定空工具集与唯一可用 MCP。
    const args = ['--bare','--restricted','--tools','','--strict-mcp-config','--mcp-config',config,
      '--disable-slash-commands','--allowedTools',allowed.map(n=>'mcp__lead__'+n).join(','),
      '--model','claude-sonnet-4-6','--permission-mode',permissionMode,
      '--output-format','stream-json','--verbose','--max-turns','16',
      ...(session?['--resume',session]:[]),'-p','--',prompt]
    const out = await run(args,opts).finally(()=>host.check())
    const rows = out.trim().split('\n').map(x=>JSON.parse(x))
    const init = rows.find(x=>x.subtype==='init' && x.type==='system')
    const result = rows.find(x=>x.type==='result')
    checkCatalog(init.tools)
    assert.equal(init.permissionMode,permissionMode)
    assert.ok(init.session_id && result?.session_id===init.session_id && result.subtype==='success')
    if (session) assert.equal(init.session_id,session)
    else writeFileSync(owner,init.session_id,{flag:'wx'})
    return {session:init.session_id,text:result.result,tools:init.tools,version,calls:host.calls}
  } finally {
    host.close()
  }
}

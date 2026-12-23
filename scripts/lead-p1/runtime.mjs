import assert from 'node:assert/strict'
import { spawn, execFileSync } from 'node:child_process'
import { createInterface } from 'node:readline'
import { createHash, randomUUID } from 'node:crypto'
import { once } from 'node:events'
import { createServer } from 'node:http'
import { createWriteStream, existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs'
import { dirname, extname, join, resolve, sep } from 'node:path'
import { setTimeout as sleep } from 'node:timers/promises'
import { verify } from './build.mjs'

const mime = {'.html':'text/html','.js':'text/javascript','.css':'text/css','.svg':'image/svg+xml','.png':'image/png','.woff2':'font/woff2'}
const json = (file, value) => writeFileSync(file, JSON.stringify(value, null, 2), {flag:'wx'})

function environment(home, site, credentials) {
  const proxy = 'http://127.0.0.1:1'
  const {SystemRoot, WINDIR, ComSpec, PATHEXT, ProgramFiles} = process.env
  // Kimi 只有切换模型的场景用到，没装时不影响其余场景。
  const paths = ['claude.exe','codex.exe','kimi.exe'].flatMap(name => {
    let exe
    try { exe = execFileSync('where.exe',[name],{encoding:'utf8',windowsHide:true,stdio:['ignore','pipe','ignore']}).split(/\r?\n/)[0] } catch {}
    if (name==='kimi.exe' && !exe) return []
    assert.ok(exe && existsSync(exe), name)
    return [dirname(exe)]
  })
  const root = join(home,'.meowo')
  const profile = agent => join(root, 'profiles', agent, 'probe')
  const env = {
    SystemRoot, WINDIR, ComSpec, PATHEXT, ProgramFiles,
    PATH:[...paths,join(SystemRoot,'System32'),join(SystemRoot,'System32/WindowsPowerShell/v1.0'),SystemRoot,dirname(process.execPath)].join(';'),
    HOME:home, USERPROFILE:home, P1_HOME:home, P1_SITE:site, MEOWO_DB:join(root, 'board.db'),
    LOCALAPPDATA:join(home,'local'), APPDATA:join(home,'roaming'), XDG_CONFIG_HOME:join(home,'.config'),
    TEMP:join(home,'tmp'), TMP:join(home,'tmp'), TMPDIR:join(home,'tmp'),
    WEBVIEW2_USER_DATA_FOLDER:join(home,'webview'),
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS:'--disable-background-networking --disable-component-update --disable-background-timer-throttling --disable-renderer-backgrounding --proxy-server='+proxy,
    HTTP_PROXY:proxy, HTTPS_PROXY:proxy, ALL_PROXY:proxy, NO_PROXY:'localhost,127.0.0.1',
    GIT_CONFIG_NOSYSTEM:'1', GIT_CONFIG_GLOBAL:join(home,'.gitconfig'),
    CLAUDE_CONFIG_DIR:join(home,'.claude'), CODEX_HOME:join(home,'.codex'),
    ANTHROPIC_BASE_URL:site,
    CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC:'1', DISABLE_AUTOUPDATER:'1', DISABLE_TELEMETRY:'1',
    FLOW_DEFAULT:credentials.default, FLOW_PROBE:credentials.probe, OPENAI_BASE_URL:site+'/v1', CODEX_DISABLE_UPDATE_NOTIFIER:'1', TERM:'dumb',
    KIMI_CODE_HOME:join(home,'.kimi-code'), KIMI_DISABLE_TELEMETRY:'1', KIMI_CODE_NO_AUTO_UPDATE:'1'
  }
  for (const dir of [env.TMP,env.LOCALAPPDATA,env.APPDATA,env.CODEX_HOME,env.CLAUDE_CONFIG_DIR,
    profile('claude'),profile('codex'),profile('kimi'),env.KIMI_CODE_HOME,env.XDG_CONFIG_HOME,env.WEBVIEW2_USER_DATA_FOLDER, join(home,'repo')]) mkdirSync(dir,{recursive:true})
  writeFileSync(join(home,'probe-only'),'isolated')
  // 每次现场生成批次号，桌面实改验收必须带着本轮批次和文件摘要返回。
  const batch = randomUUID()
  const sample = ['A01,2026-12-19','B02,2026-12-20','A01,','B02,2026-12-20']
  writeFileSync(join(home,'repo','sample.csv'),['编号,日期,批次',...sample.map(row=>row+','+batch),''].join('\n'),{flag:'wx'})
  const demo = [{id:'probe',name:'P1 回环测试'}]
  json(join(root,'settings.json'),{
    language:'zh',theme:'light',notifications_enabled:false,attention_flash_enabled:false,
    agent_default_ui:'chat',default_agent:'claude',onboarding_seen:true,session_open_in:'chat',
    profiles:{claude:demo,codex:demo,kimi:demo},active_profile:{claude:'probe',codex:'probe',kimi:'probe'}
  })
  // 两个账号使用不同的假凭据。只在本机 HTTP 接收端匹配会话实际使用的账号。
  for (const [dir,key] of [[env.CLAUDE_CONFIG_DIR,credentials.default],[profile('claude'),credentials.probe]]) {
    json(join(dir,'.credentials.json'),{claudeAiOauth:{
      accessToken:key,expiresAt:Date.now()+86400000,scopes:['user:inference','user:profile'],
      subscriptionType:'pro',rateLimitTier:'default_claude_ai'
    }})
  }
  const config = key=>[
    'model = "gpt-5.4"', 'model_provider = "'+key+'"', 'check_for_update_on_startup = false',
    'web_search = "disabled"', 'analytics.enabled = false', 'feedback.enabled = false',
    'cli_auth_credentials_store = "file"', 'features.shell_snapshot = false',
    '[windows]','sandbox = "unelevated"',
    ...['FLOW_DEFAULT','FLOW_PROBE'].flatMap(name=>[
      '[model_providers.'+name+']','name = "'+name+'"','base_url = "'+site+'/v1"',
      'wire_api = "responses"', 'env_key = "'+name+'"', 'request_max_retries = 0', 'stream_max_retries = 0'
    ])
  ].join('\n')
  for (const [dir,key] of [[env.CODEX_HOME,'FLOW_DEFAULT'],[profile('codex'),'FLOW_PROBE']]) {
    mkdirSync(dir,{recursive:true})
    writeFileSync(join(dir,'config.toml'),config(key))
  }
  const kimi = key=>[
    'default_model = "k-one"','[providers.local]','type = "openai"','base_url = "'+site+'/v1"','api_key = "'+key+'"',
    ...['k-one','k-two'].flatMap(id=>['[models.'+id+']','provider = "local"','model = "'+id+'"','max_context_size = 131072'])
  ].join('\n')
  writeFileSync(join(env.KIMI_CODE_HOME,'config.toml'),kimi(credentials.default))
  writeFileSync(join(profile('kimi'),'config.toml'),kimi(credentials.probe))
  return env
}

export async function poll(fn, description, duration = 18000) {
  const end = Date.now() + duration
  do {
    const result = await fn()
    if (result) return result
    await sleep(100)
  } while (Date.now() < end)
  throw Error('timeout '+description)
}

export async function desktop(build,output,onModel,run,{accounts={},prepare}={}) {
  const root = verify(build)
  const exe = join(root,'probe.exe')
  const fingerprint = JSON.parse(readFileSync(join(root,'fingerprint.json')))
  assert.equal(createHash('sha256').update(readFileSync(exe)).digest('hex'),fingerprint.exe)
  const dist = join(root,'app/dist')
  assert.equal(createHash('sha256').update(readFileSync(join(dist,'index.html'))).digest('hex'),fingerprint.index)
  const home = mkdtempSync(join(root,'h-'))
  const cwd = join(home,'repo')
  const out = mkdtempSync(join(resolve(output),'run-'))
  console.log({home,out})
  const log = createWriteStream(join(out,'host.log'))
  const credentials = {default:randomUUID(),probe:randomUUID(),...accounts}
  let modelError
  const server = createServer(async(req,res)=>{
    const path = req.url.split('?')[0]
    if (req.method === 'GET') log.write(req.method+' '+path+'\n')
    if (req.method === 'POST' && ['/v1/responses','/v1/messages','/v1/chat/completions'].includes(path)) {
      try {
        const token = req.headers['x-api-key'] ?? req.headers.authorization?.replace(/^Bearer /,'')
        const account = Object.keys(credentials).find(alias=>credentials[alias]===token)
        assert.ok(account==='probe' || account in accounts,'unexpected loopback account')
        const chunks = []
        for await (const part of req) chunks.push(part)
        return await onModel(path,JSON.parse(Buffer.concat(chunks)),res,cwd,account)
      } catch (e) {
        modelError ??= e
        console.error(e)
        return res.writeHead(400).end('{}')
      }
    }
    const file = resolve(dist,'.'+(path==='/'?'/index.html':path))
    if (req.method !== 'GET' || !file.startsWith(dist+sep) || !existsSync(file) || !mime[extname(file)]) {
      return res.writeHead(404).end('{}')
    }
    res.setHeader('Content-Type',mime[extname(file)])
    res.end(readFileSync(file))
  })
  let child, page, closed
  const shot = async name => {
    const text = await page.eval(()=>document.body.innerText)
    writeFileSync(join(out,name+'.txt'),text)
    const {data} = await page.cdp('Page.captureScreenshot',{format:'png'})
    writeFileSync(join(out,name+'.png'),Buffer.from(data,'base64'))
    if (name==='failure') console.error(text.slice(-440))
  }
  try {
    server.listen(0,'127.0.0.1')
    await once(server,'listening')
    const site = 'http://127.0.0.1:'+server.address().port
    const env = environment(home, site, credentials)
    prepare?.({env,home,site,credentials})
    const version = cli => execFileSync(cli,['--version'],{cwd,env,windowsHide:true,timeout:12000,encoding:'utf8'}).trim()
    const cli = {claude:version('claude.exe'),codex:version('codex.exe')}
    const ipc = (command,args={})=>page.eval(([cmd,data])=>window.__TAURI_INTERNALS__.invoke(cmd,data),[command,args])
    const launch = async ()=>{
      child = spawn(exe,[],{cwd,env,windowsHide:true})
      closed = once(child,'exit')
      child.stdin.on('error',()=>{})
      child.stderr.pipe(log,{end:false})
      // 重启后截图和断言都必须连接新 WebView。保留调用方持有的引用。
      page = Object.assign(page ?? {},connect(child,log))
      await poll(()=>page.eval(()=>Boolean(window.__TAURI_INTERNALS__?.invoke && document.body && document.querySelector('#root'))).catch(()=>false),'chat')
      assert.equal(await ipc('host_os'),'windows')
    }
    await launch()
    json(join(out,'desktop.json'),{fingerprint,cli,pid:child.pid,home,site,webview:await page.eval(()=>navigator.userAgent)})
    // 仅模拟测试宿主自身崩溃。等待 Job 回收 CLI 后，复用原合成账号和数据库。
    const reboot = async beforeLaunch=>{
      const first = child.pid
      assert.ok(child.kill())
      await closed
      await sleep(1300)
      if (beforeLaunch) beforeLaunch(env.MEOWO_DB)
      await launch()
      return {first,second:child.pid}
    }
    await run({ipc,page,shot,home,out,cwd,reboot,site})
    if (modelError) throw modelError
  } catch(e) {
    if (page) await shot('failure').catch(console.error)
    throw modelError ?? e
  } finally {
    if (child?.exitCode === null && !child.signalCode) {
      child.stdin.end('quit\n')
      const timer = setTimeout(()=>child.kill(),7000)
      await closed.finally(()=>clearTimeout(timer))
    }
    server.close()
    server.closeAllConnections()
    log.end()
    if (child) {
      json(join(out,'shutdown.json'),{pid:child.pid,exitCode:child.exitCode,signal:child.signalCode})
      console.log('isolated host exit',child.pid,child.exitCode)
    }
  }
  assert.equal(child.exitCode,0,'isolated desktop did not exit cleanly')
}

// 直接驱动属于本进程的 WebView2。所有点击都经浏览器命中检测，隐藏的元素无法被点击。
function connect(child, log) {
  const pending = new Map()
  let count = 0
  child.once('exit',()=>{
    for (const request of pending.values()) request.reject(Error('desktop exited'))
  })
  createInterface({input:child.stdout}).on('line',line=>{
    if (!line.startsWith('P1')) return log.write(line+'\n')
    const [id,error,data] = JSON.parse(line.slice(2))
    if (error) pending.get(id)?.reject(Error(error+': '+data))
    else pending.get(id)?.resolve(JSON.parse(data || '{}'))
  })
  const cdp = (method,params)=>{
    const id = ++count
    let timer
    return new Promise((resolve,reject)=>{
      timer = setTimeout(()=>reject(Error('no reply '+method)),18000)
      pending.set(id,{resolve,reject})
      child.stdin.write(JSON.stringify([id,method,params])+'\n')
    }).finally(()=>{clearTimeout(timer); pending.delete(id)})
  }
  const evaluate = async (fn,arg)=>{
    const {result,exceptionDetails} = await cdp('Runtime.evaluate',{
      expression:'('+fn.toString()+')('+JSON.stringify(arg)+')',
      returnByValue:true,awaitPromise:true,userGesture:true
    })
    if (exceptionDetails) throw Error(exceptionDetails.exception?.description ?? exceptionDetails.exception?.value ?? exceptionDetails.text)
    return result.value
  }
  const click = async (name,selector='button,[role=button]',duration=12000)=>{
    const pos = await poll(()=>evaluate(([selector,name])=>{
      const el = Array.from(document.querySelectorAll(selector)).find(el=>{
        return (!name || [el.innerText,el.getAttribute('aria-label'),el.title].some(s=>s?.trim()===name))
          && el.getClientRects().length && !el.disabled
      })
      if (!el) return
      el.scrollIntoView({block:'nearest',inline:'nearest'})
      const b = el.getBoundingClientRect()
      const x = b.x+b.width/2, y = b.y+b.height/2
      if (el.contains(document.elementFromPoint(x,y))) return {x,y}
    },[selector,name]),'click '+(name||selector),duration)
    for (const type of ['mouseMoved','mousePressed','mouseReleased']) {
      await cdp('Input.dispatchMouseEvent',{type,...pos,button:'left',clickCount:1})
    }
  }
  const type = async (name,text,selector='textarea,input,[contenteditable=true]')=>{
    await click(name,selector)
    await cdp('Input.insertText',{text})
  }
  const dump = ()=>evaluate(()=>Array.from(document.querySelectorAll('button,input,textarea,[contenteditable=true],[role=button],[role=switch]')).filter(e=>e.getClientRects().length).map(e=>[
    e.tagName,e.getAttribute('data-testid'),e.getAttribute('aria-label'),e.title,e.innerText?.slice(0,60),e.placeholder,e.disabled?'disabled':''
  ].filter(Boolean).join(' / ')))
  return {eval:evaluate,cdp,click,type,dump}
}

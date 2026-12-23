// 对话里换账号：官方登录与 API 账号互切。真实产品窗口与真实 CLI，按请求里的凭据判断消息发给了谁。
import assert from 'node:assert/strict'
import { randomUUID } from 'node:crypto'
import { appendFileSync, readFileSync, writeFileSync } from 'node:fs'
import { DatabaseSync } from 'node:sqlite'
import { join } from 'node:path'
import { setTimeout as sleep } from 'node:timers/promises'
import { reply } from './plain-reply.mjs'
import { desktop, poll } from './runtime.mjs'

const [root,output,...selected] = process.argv.slice(2)
const BOX = 'textarea[aria-label="发送消息给 Agent"]'
const agents = {
  claude: {label:'Claude Code', model:'claude-sonnet-4-6', auth:'bearer', base:site=>site},
  // 换到压缩方式不同的模型时，Codex 会先请求服务端压缩历史，模拟接口不支持，所以两边用同一个模型。
  // broken：写坏它能让进程起不来，用来验证失败退回。Claude、Kimi 会忽略坏配置照常启动，只有 Codex 能这样造失败。
  codex: {label:'Codex', model:'gpt-5.5', back:'gpt-5.5', broken:'config.toml', auth:'', base:site=>site+'/v1'},
  kimi: {label:'Kimi Code', model:'k-api', auth:'bearer', protocol:'openai', base:site=>site+'/v1'},
}

for (const name of selected.length?selected:Object.keys(agents)) {
  const agent = agents[name]
  assert.ok(agent,name)
  console.log('scenario',name)
  const rows = [], keys = {api:'sk-'+randomUUID(),bad:'sk-'+randomUUID()}
  let dir
  const log = e=>{ console.log(JSON.stringify(e).slice(0,400)); if (dir) appendFileSync(join(dir,'events.jsonl'),JSON.stringify(e)+'\n') }
  const onModel = async (path,body,res,cwd,account)=>{
    const row = {account,model:body.model,marks:[...new Set(JSON.stringify(body.messages ?? body.input).match(/QX-\d/g) ?? [])]}
    rows.push(row); log({step:'request',...row,...(process.env.TRACE_BODY && {items:(body.input ?? []).map(i=>[i.type,i.role,JSON.stringify(i).length]),keys:Object.keys(body)})})
    // 两条会话的内容出现在同一个请求里：记下是哪条消息带来的。
    if (row.marks.includes('QX-8') && row.marks.includes('QX-1')) log({step:'mixed',from:(body.messages ?? body.input).map((m,i)=>[i,m.role,JSON.stringify(m)]).filter(([,,t])=>t.includes('QX-8')).map(([i,role,t])=>[i,role,t.slice(Math.max(0,t.indexOf('QX-8')-500),t.indexOf('QX-8')+120)])})
    reply(path,body,res)
  }
  const prepare = ({env,home,site,credentials})=>{
    // API 账号的请求经宿主转发，宿主会用系统代理，而隔离环境的代理是死端口。只让宿主直连，CLI 和网页仍走死端口。
    const file = join(home,'.meowo/settings.json')
    writeFileSync(file,JSON.stringify({...JSON.parse(readFileSync(file)),proxy:{mode:'off'}}))
    if (name!=='codex') return
    // Codex 的官方账号要走内置的 openai 服务商，才会触发跨服务商分叉。地址写进默认账号，启动时会同步到各账号。
    const config = ['model = "gpt-5.4"','openai_base_url = "'+site+'/v1"','check_for_update_on_startup = false',
      'web_search = "disabled"','analytics.enabled = false','feedback.enabled = false','cli_auth_credentials_store = "file"',
      'features.shell_snapshot = false','[windows]','sandbox = "unelevated"'].join('\n')
    for (const [dir,key] of [[env.CODEX_HOME,credentials.default],[join(home,'.meowo/profiles/codex/probe'),credentials.probe]]) {
      writeFileSync(join(dir,'config.toml'),config)
      writeFileSync(join(dir,'auth.json'),JSON.stringify({auth_mode:'apikey',OPENAI_API_KEY:key}))
    }
  }
  await desktop(root,output,onModel,async ({ipc,page,shot,home,out,cwd,site,reboot})=>{
    dir = out
    let db = new DatabaseSync(join(home,'.meowo/board.db'),{readOnly:true,timeout:2000})
    const sessions = ()=>db.prepare('SELECT id,provider,profile,status,cc_session_id,launch_args FROM sessions ORDER BY id').all()
    const row = sid=>sessions().find(s=>s.id===sid)
    const got = mark=>rows.filter(r=>r.marks.includes(mark))
    const idle = sid=>poll(()=>row(sid)?.status==='waiting','idle',25000)
    const users = async sid=>(await ipc('chat_journal_snapshot',{sessionId:sid})).items.filter(i=>i.body.kind==='message' && i.body.role==='user').map(i=>i.body.text)
    const say = async (sid,text,mark)=>{
      await ipc('send_acp_prompt',{sessionId:sid,text,attachments:null})
      await poll(()=>got(mark).length,mark,25000); await idle(sid); await sleep(500)
      return got(mark)[0]
    }
    const start = async ()=>{
      const before = sessions().length
      await ipc('new_session',{cwd,provider:name,options:{'meowo.ui':'chat'}})
      return (await poll(()=>sessions().length>before && sessions().at(-1).status==='waiting' && sessions().at(-1),'session',40000)).id
    }
    const other = await start(), sid = await start()
    const native = row(sid).cc_session_id
    assert.equal((await say(other,'另一条会话 QX-8','QX-8')).account,'probe')
    assert.equal((await say(sid,'第一句 QX-1','QX-1')).account,'probe')
    const api = {base_url:agent.base(site),model:agent.model,auth:agent.auth,...(agent.protocol && {protocol:agent.protocol})}
    const id = await ipc('create_api_profile',{provider:name,name:'团队',api,secret:keys.api})
    const official = {id:'probe',relay:false}, team = {id,relay:true}
    const listed = await ipc('model_sources',{provider:name,sessionId:sid,cwd})
    log({step:'sources',listed:listed.map(s=>({...s,models:s.models.length}))})
    assert.ok(listed.some(s=>s.id===id && s.relay && s.models.some(m=>m.id===agent.model)),'api account not listed')
    assert.ok(listed.some(s=>s.id==='probe' && s.current))

    // 界面上能看到账号分组，选中后要确认。
    await poll(()=>page.eval(sel=>!!document.querySelector(sel)?.getClientRects().length,BOX),'composer')
    await sleep(900)
    await page.click('切换模型'); await sleep(900)
    await page.click('切换账号'); await sleep(400)
    await shot('01-menu')
    assert.match(await page.eval(()=>Array.from(document.querySelectorAll('[role=option]'),e=>e.innerText).join()),/API · 团队/)
    await page.cdp('Input.dispatchKeyEvent',{type:'keyDown',key:'Escape',code:'Escape',windowsVirtualKeyCode:27})

    // 官方 → API：同一条会话，历史带过去，凭据换成 API 账号的。
    await ipc('switch_session_source',{sessionId:sid,provider:name,from:official,source:team,model:agent.model})
    const second = await say(sid,'第二句 QX-2','QX-2')
    log({step:'to-api',native,now:row(sid).cc_session_id,second})
    assert.equal(second.account,'api')
    assert.equal(second.model,agent.model)
    assert.ok(second.marks.includes('QX-1'),'history lost')
    assert.equal(row(sid).profile,id)
    // 另一条会话还在原账号，也没有断开。
    assert.equal((await say(other,'另一条会话继续 QX-9','QX-9')).account,'probe')
    assert.equal(row(other).profile,'probe')

    // 目标账号不存在时什么都不动。
    await assert.rejects(ipc('switch_session_source',{sessionId:sid,provider:name,from:team,source:{id:'gone',relay:true},model:agent.model}),/model_source_unavailable/)
    // 旧菜单：来源已经不是当前账号，拒绝执行。
    await assert.rejects(ipc('switch_session_source',{sessionId:sid,provider:name,from:official,source:team,model:agent.model}),/session_gone/)
    assert.equal((await say(sid,'第三句 QX-3','QX-3')).account,'api')

    // 目标账号起不来：退回原账号，同一条会话接着能用，原生会话 id 不变。
    if (agent.broken) {
      const bad = await ipc('create_api_profile',{provider:name,name:'坏配置',api,secret:keys.bad})
      writeFileSync(join(home,'.meowo/profiles',name,bad,agent.broken),'这不是合法配置 = = [')
      const before = row(sid)
      await assert.rejects(ipc('switch_session_source',{sessionId:sid,provider:name,from:team,source:{id:bad,relay:true},model:agent.model}),/source_restored/)
      const after = row(sid)
      log({step:'recovered',before,after})
      assert.deepEqual([after.profile,after.cc_session_id,after.launch_args],[before.profile,before.cc_session_id,before.launch_args])
      const kept = await say(sid,'退回后 QX-5','QX-5')
      assert.equal(kept.account,'api')
      assert.ok(kept.marks.includes('QX-3'),'history lost after recovery')
    }

    // 应用中途退出再打开，仍用这条会话自己选的账号，全局账号没变。
    db.close()
    await reboot()
    db = new DatabaseSync(join(home,'.meowo/board.db'),{readOnly:true,timeout:2000})
    await ipc('reopen_chat_session',{sessionId:sid})
    const reopened = await say(sid,'重启后 QX-6','QX-6')
    log({step:'reopened',reopened})
    assert.equal(reopened.account,'api')
    assert.ok(reopened.marks.includes('QX-1'),'history lost after restart')

    // 换回官方，前面几轮都还在。
    const officialModel = agent.back ?? (await ipc('model_sources',{provider:name,sessionId:sid,cwd})).find(s=>s.id==='probe').models[0].id
    await ipc('switch_session_source',{sessionId:sid,provider:name,from:team,source:official,model:officialModel})
    const back = await say(sid,'第四句 QX-4','QX-4')
    log({step:'back',native,now:row(sid).cc_session_id,back})
    assert.equal(back.account,'probe')
    for (const mark of ['QX-1','QX-2','QX-3']) assert.ok(back.marks.includes(mark),mark+' lost')
    assert.equal(sessions().length,2,'extra session')
    assert.deepEqual(await users(sid),['第一句 QX-1','第二句 QX-2','第三句 QX-3',...(agent.broken?['退回后 QX-5']:[]),'重启后 QX-6','第四句 QX-4'])
    assert.ok(!rows.some(r=>r.marks.includes('QX-8') && r.marks.includes('QX-1')),'sessions mixed')
    await shot('02-done')
    log({step:'PASS'})
    db.close()
  },{accounts:keys,prepare})
  console.log('PASS',name)
}

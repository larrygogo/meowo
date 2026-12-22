// 在原对话里换引擎：Codex → Claude Code → Kimi Code → Codex。真实产品窗口与真实 CLI，模型接口由本机合成。
import assert from 'node:assert/strict'
import { appendFileSync, writeFileSync } from 'node:fs'
import { DatabaseSync } from 'node:sqlite'
import { join } from 'node:path'
import { setTimeout as sleep } from 'node:timers/promises'
import { reply } from './plain-reply.mjs'
import { desktop, poll } from './runtime.mjs'

const [root,output] = process.argv.slice(2)
const BOX = 'textarea[aria-label="发送消息给 Agent"]'
const engineOf = {'/v1/responses':'codex','/v1/messages':'claude','/v1/chat/completions':'kimi'}
const rows = []
let dir, refuse
const log = e=>{ console.log(JSON.stringify(e).slice(0,420)); if (dir) appendFileSync(join(dir,'events.jsonl'),JSON.stringify(e)+'\n') }
const onModel = async (path,body,res)=>{
  const text = JSON.stringify(body.messages ?? body.input)
  const count = {}
  for (const mark of text.match(/QX\d/g) ?? []) count[mark] = (count[mark] ?? 0)+1
  const row = {engine:engineOf[path],model:body.model,count,carried:text.includes('[Meowo: earlier messages in this chat'),
    // 起标题的请求也会引用用户的话，分开记：Claude、Kimi 的不带工具，Codex 的不带执行命令的工具。
    turn:path==='/v1/responses' ? !!body.tools?.some(t=>t.name==='exec_command') : (body.tools?.length ?? 0)>0}
  rows.push(row); log({step:'request',...row})
  if (refuse?.(row)) { res.writeHead(400,{'Content-Type':'application/json'}); return res.end('{"type":"error","error":{"type":"invalid_request_error","message":"fixture failure"}}') }
  // 各家起的标题不同，才看得出标题有没有被新引擎改掉。
  reply(path,body,res,row.turn?'收到':'标题 '+row.engine)
}
await desktop(root,output,onModel,async ({ipc,page,shot,home,out,cwd,reboot})=>{
  dir = out
  const open = ()=>new DatabaseSync(join(home,'.meowo/board.db'),{readOnly:true,timeout:2000})
  let db = open()
  const sessions = ()=>db.prepare('SELECT id,provider,profile,status,cc_session_id,launch_args FROM sessions ORDER BY id').all()
  const row = ()=>sessions()[0]
  const args = ()=>JSON.parse(row().launch_args)
  const got = mark=>rows.filter(r=>r.turn && r.count[mark])
  const idle = ()=>poll(()=>row()?.status==='waiting','idle',25000)
  const items = async()=>(await ipc('chat_journal_snapshot',{sessionId:row().id})).items
  const users = async()=>(await items()).filter(i=>i.body.kind==='message' && i.body.role==='user').map(i=>i.body.text)
  const say = async (text,mark)=>{
    await ipc('send_acp_prompt',{sessionId:row().id,text,attachments:null})
    await poll(()=>got(mark).length,mark,25000); await idle(); await sleep(700)
    return got(mark)[0]
  }
  const move = async (from,to)=>{
    await ipc('switch_session_engine',{sessionId:row().id,from,provider:to,source:null,model:null})
    assert.equal(sessions().length,1,'extra session')
    assert.equal(row().provider,to)
    log({step:'moved',to,native:row().cc_session_id,launch:args()})
  }

  // 从 Codex 完全访问开始。
  await ipc('new_session',{cwd,provider:'codex',options:{'meowo.ui':'chat',approval:'yolo'}})
  await poll(()=>row()?.status==='waiting','session',40000)
  const codex = row().cc_session_id
  assert.equal((await say('第一句：把登录按钮改成绿色 QX1','QX1')).engine,'codex')
  const title = ()=>db.prepare('SELECT title FROM tasks WHERE session_id=?').get(row().id)?.title
  await poll(()=>title()==='标题 codex','codex title')

  await move('codex','claude')
  assert.equal(args().permission,'default','完全访问被带过去了')
  const claude = row().cc_session_id
  const second = await say('第二句 QX2','QX2')
  assert.equal(second.engine,'claude')
  assert.ok(second.carried && second.count.QX1,'新引擎没收到前文')
  const third = await say('第三句 QX3','QX3')
  assert.equal(third.count.QX1,second.count.QX1,'前文被重复带上')
  assert.ok(!('__meowo_handoff' in args()),'前文标记没有清掉')

  // 换到 Kimi，第一句被服务端拒绝：下一句还要带前文。
  await move('claude','kimi')
  assert.equal(args().permission,'manual')
  refuse = r=>r.engine==='kimi' && !r.count.QX5
  await ipc('send_acp_prompt',{sessionId:row().id,text:'第四句 QX4',attachments:null})
  await poll(()=>got('QX4').length,'refused',25000); await sleep(2500)
  refuse = undefined
  await idle()
  const fifth = await say('第五句 QX5','QX5')
  assert.equal(fifth.engine,'kimi')
  for (const mark of ['QX1','QX2','QX3']) assert.ok(fifth.count[mark],mark+' 没有交给 Kimi')

  // 界面：气泡只有用户的话，一行切换记录，没有前文和交接文件。
  await page.eval(id=>{ location.search = '?sessionId='+id },row().id).catch(()=>{})
  await poll(()=>page.eval(sel=>!!document.querySelector(sel)?.getClientRects().length,BOX).catch(()=>false),'composer',20000)
  await sleep(1500)
  const visible = await page.eval(()=>document.body.innerText)
  await shot('01-timeline')
  assert.match(visible,/已从 Codex 切换到 Claude Code/)
  assert.match(visible,/已从 Claude Code 切换到 Kimi Code/)
  assert.doesNotMatch(visible,/Meowo: earlier|\[user\]|\[assistant\]|handoff/)

  // 应用重启后仍是 Kimi，再切回 Codex：原来的线程，只补中间缺的。
  db.close(); await reboot(); db = open()
  await ipc('reopen_chat_session',{sessionId:row().id})
  assert.equal((await say('重启后 QX6','QX6')).engine,'kimi')
  await move('kimi','codex')
  assert.equal(row().cc_session_id,codex,'没有接回原来的 Codex 线程')
  assert.equal(args().approval,'readOnly','完全访问自动恢复了')
  const back = await say('回到 Codex QX7','QX7')
  log({step:'back',back})
  assert.equal(back.engine,'codex')
  assert.equal(back.count.QX1,1,'已经看过的内容又带了一遍')
  for (const mark of ['QX2','QX3','QX5','QX6']) assert.ok(back.count[mark],mark+' 没有补给 Codex')

  // 目标起不来：退回 Codex 原线程，照常能用。
  writeFileSync(join(home,'.meowo/profiles/claude/probe/settings.json'),'{}')
  const before = row()
  await assert.rejects(ipc('switch_session_engine',{sessionId:row().id,from:'claude',provider:'kimi',source:null,model:null}),/session_gone/)
  await assert.rejects(ipc('switch_session_engine',{sessionId:row().id,from:'codex',provider:'claude',source:{id:'gone',relay:true},model:'x'}),/model_source_unavailable/)
  assert.deepEqual(row(),before)

  // 旧引擎迟到的上报由单元测试覆盖，这里只确认全程没有多出会话。
  assert.equal(sessions().length,1)
  assert.deepEqual(await users(),['第一句：把登录按钮改成绿色 QX1','第二句 QX2','第三句 QX3','第四句 QX4','第五句 QX5','重启后 QX6','回到 Codex QX7'])
  assert.equal(title(),'标题 codex','标题被新引擎改掉了')
  assert.deepEqual(db.prepare('SELECT provider,native_id FROM session_bindings ORDER BY provider').all().map(b=>b.provider),['claude','kimi'])
  assert.ok(claude)
  await sleep(600); await shot('02-back')
  log({step:'PASS'})
  db.close()
})
console.log('PASS engine-switch')

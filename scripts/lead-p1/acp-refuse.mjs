// 通用 ACP（以 Qwen Code 为例）：回合进行中又发了两句，期间改选了用不了的模型。回合结束后这两句都不能
// 交给原来的模型，要退回排队并暂停；换成可用的模型后按原来的先后发出。
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { appendFileSync, mkdirSync, writeFileSync } from 'node:fs'
import { DatabaseSync } from 'node:sqlite'
import { dirname, join } from 'node:path'
import { setTimeout as sleep } from 'node:timers/promises'
import { reply } from './plain-reply.mjs'
import { desktop, poll } from './runtime.mjs'

const [root,output] = process.argv.slice(2)
const rows = [], held = Promise.withResolvers()
let dir
const log = e=>{ console.log(JSON.stringify(e).slice(0,500)); if (dir) appendFileSync(join(dir,'events.jsonl'),JSON.stringify(e)+'\n') }
const onModel = async (path,body,res)=>{
  const row = {model:body.model,marks:[...new Set(JSON.stringify(body.messages).match(/QX-\d/g) ?? [])]}
  rows.push(row); log({step:'request',...row})
  if (row.marks.includes('QX-1') && !row.marks.includes('QX-4') && rows.filter(r=>r.marks.includes('QX-1')).length===1) await held.promise
  reply(path,body,res)
}
const prepare = ({env,home,site,credentials})=>{
  env.PATH += ';'+dirname(execFileSync('where.exe',['qwen.cmd'],{encoding:'utf8',windowsHide:true}).split(/\r?\n/)[0])
  env.QWEN_HOME = join(home,'.qwen'); env.LOCAL_QWEN_KEY = credentials.probe
  mkdirSync(env.QWEN_HOME,{recursive:true})
  const model = id=>({id,name:id,baseUrl:site+'/v1',envKey:'LOCAL_QWEN_KEY'})
  writeFileSync(join(env.QWEN_HOME,'settings.json'),JSON.stringify({$version:4,general:{enableAutoUpdate:false},privacy:{usageStatisticsEnabled:false},
    security:{auth:{selectedType:'openai'}},model:{name:'q-one'},modelProviders:{openai:[model('q-one'),model('q-two'),{...model('q-broken'),envKey:'NO_SUCH_KEY'}]}}))
}
await desktop(root,output,onModel,async ({ipc,home,out,cwd})=>{
  dir = out
  const db = new DatabaseSync(join(home,'.meowo/board.db'),{readOnly:true,timeout:2000})
  const row = ()=>db.prepare('SELECT id,provider,status,launch_args FROM sessions').get()
  const got = mark=>rows.filter(r=>r.marks.includes(mark))
  const send = text=>ipc('send_acp_prompt',{sessionId:row().id,text,attachments:null})
  await ipc('new_session',{cwd,provider:'qwen-code',options:{'meowo.ui':'chat'}})
  await poll(()=>row()?.status==='waiting','session',60000)
  const history = ()=>ipc('get_chat_history',{sessionId:row().id,offset:0,mtimeMs:null})
  const offered = (await history()).acpOptions?.models?.map(m=>m.id) ?? []
  log({step:'offered',offered})
  const id = name=>offered.find(m=>m.startsWith(name))
  await send('第一句 QX-1')
  await poll(()=>got('QX-1').length,'first',40000)
  await send('第二句 QX-2'); await send('第三句 QX-3')
  await ipc('set_session_launch_selection',{sessionId:row().id,option:'model',choice:process.argv[4]==='missing'?'q-removed(openai)':id('q-broken')})
  held.resolve()
  const queue = ()=>ipc('prompt_queue_list',{sessionId:row().id})
  await poll(async()=>(await queue()).length===2 && row().status==='waiting','held back',40000)
  await sleep(1500)
  const failure = (await history()).acpFailure
  log({step:'held',queue:await queue(),failure})
  assert.equal(got('QX-2').length+got('QX-3').length,0,'message reached the old model')
  assert.deepEqual((await queue()).map(q=>[q.state,q.draft.prompt]),[['paused','第二句 QX-2'],['paused','第三句 QX-3']])
  assert.match(failure.message,/^settings\/model_not_applied/)
  const users = async()=>(await ipc('chat_journal_snapshot',{sessionId:row().id})).items.filter(i=>i.body.kind==='message' && i.body.role==='user').map(i=>i.body.text)
  assert.deepEqual(await users(),['第一句 QX-1'])
  // 换成可用的：接着发，按原来的先后。
  await ipc('set_session_launch_selection',{sessionId:row().id,option:'model',choice:id('q-two')})
  await ipc('prompt_queue_release',{sessionId:row().id})
  for (const mark of ['QX-2','QX-3']) {
    const next = (await queue()).find(q=>q.draft.prompt.includes(mark))
    if (next) await ipc('prompt_queue_dispatch_chat',{sessionId:row().id,id:next.id,afterInterrupt:false})
    await poll(()=>got(mark).length,mark,40000)
    await poll(()=>row().status==='waiting','idle',40000); await sleep(500)
  }
  assert.equal(got('QX-2')[0].model,'q-two')
  assert.deepEqual(await users(),['第一句 QX-1','第二句 QX-2','第三句 QX-3'])
  log({step:'PASS'}); db.close()
},{prepare})
console.log('PASS acp-refuse')

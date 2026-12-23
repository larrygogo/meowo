import assert from 'node:assert/strict'
import { randomUUID } from 'node:crypto'
import { edit, revise, fileReply } from './file-task.mjs'
import { workspaceReply } from './workspace.mjs'

// 只提供两个本机回环模型的 HTTP 响应。工具由产品与真实 CLI 协商，调用和确认也走原生通道。
export const first = '检查样例表格中的重复项'
export const again = '核对缺失字段'
export const limited = '复核样例表格的日期'
export const ask = '重复项要按编号还是名称判断？'
export const answer = '按编号，同名可以保留。'
export const revision = '补上第二个重复编号。'
export const coordinate = '把样例表格的日期核一遍，找出格式不一致和漏填的行。'
export const format = '按年月日的格式核对。'
export const nextTask = '再数一下样例表格有几行数据。'
export const retry = '按原来的要求重新做一次。'

function claude(res,model,block) {
  const tool = block.type === 'tool_use'
  const message = {type:'message',id:'msg_'+randomUUID(),model,role:'assistant',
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

function codex(res,item) {
  const id = 'response-'+randomUUID()
  const events = [
    {type:'response.created',response:{id}},
    {type:'response.output_item.done',item},
    {type:'response.completed',response:{id,usage:{input_tokens:1,output_tokens:1,total_tokens:2,
      input_tokens_details:null,output_tokens_details:null}}}
  ]
  res.writeHead(200, {'Content-Type':'text/event-stream'})
  res.end(events.map(e=>'event: '+e.type+'\ndata: '+JSON.stringify(e)+'\n\n').join(''))
}

export const hold = '先整理上一个任务的说明。'
export const urgent = '先回答用户插话。'
export const direct = '这次请核对全部四行。'
export const supplement = '再看日期字段是否完整。'
export const small = '重复编号一般怎么判断？先只讨论思路。'
export const probe = '核对执行权限。'
export const status = '只核对任务状态。'
export const several = '重复项、日期和缺失字段是三件互不相关的事，请分别派出去同时做。'
const UPDATE = '发来更新。请协调下一步'

function instructions(texts) {
  return texts.flatMap(t=>t.split('\n')).filter(t=>t.startsWith('{') && t.includes('"kind":'))
    .flatMap(t=>{try{return [JSON.parse(t)]}catch{return []}})
}

export function model(record,scenario) {
  const rows = []
  const log = r=>{rows.push(r);record(r)}
  const delayed = new Map()
  function block(key) {
    const gate = Promise.withResolvers()
    delayed.set(key,gate.promise)
    return ()=>{delayed.delete(key);gate.resolve()}
  }
  const onModel = async (path,body,res,cwd,account)=>{
    const anthropic = path==='/v1/messages'
    const agent = anthropic?'claude':'codex'
    const tools = body.tools?.map(t=>t.name).filter(Boolean).sort() ?? []
    assert.ok(rows.length<90,'unexpected model loop')
    const input = anthropic?body.messages:body.input
    const last = input.at(-1)
    const texts = messages=>messages.flatMap(m=>m.content??[]).map(c=>typeof c==='string'?c:c.text??'')
    const allText = texts(input)
    if (anthropic && !tools.length && JSON.stringify(last).includes('Write the title')) {
      return claude(res,body.model,{type:'text',text:'样例表格检查'})
    }
    const recv = anthropic?last.content.find?.(c=>c.type==='tool_result'):undefined
    const result = anthropic?recv?.content:last.type==='function_call_output'?last.output:undefined
    const output = result===undefined?null:JSON.stringify(result)
    const tool = (name,args)=>anthropic
      ? {type:'tool_use',name,id:'toolu_'+randomUUID(),input:args}
      : {type:'function_call',id:'fc_'+randomUUID(),call_id:'call_'+randomUUID(),name,arguments:JSON.stringify(args)}
    const text = value=>anthropic?{type:'text',text:value}
      : {type:'message',id:'m_'+randomUUID(),role:'assistant',content:[{type:'output_text',text:value}]}
    const info = {agent,model:body.model,tools,account}
    const emit = item=>{
      if (!res.destroyed) return anthropic?claude(res,body.model,item):codex(res,item)
    }
    if (scenario.startsWith('workspace-')) {
      const step = workspaceReply({body,tools,tool,text,cwd,scenario})
      log({...info,...step})
      return emit(step.reply)
    }
    const worker = tools.includes(anthropic?'mcp__lead__meowo_ask':'meowo_ask')
    if (!anthropic && !worker && !tools.some(t=>t.startsWith('meowo_')) && !tools.includes('exec_command')) {
      log({...info,role:'auxiliary'})
      return emit(text('样例表格检查'))
    }
    if (!worker) {
      const recent = input.slice(input.findLastIndex(m=>m.role==='assistant')+1)
      const marks = [small,probe,status,coordinate,format,nextTask,edit,revise,first,answer,revision,again,hold,urgent,
        retry,supplement,several,'这一版符合要求',UPDATE]
      const received = texts(recent).filter(t=>marks.some(mark=>t.includes(mark))).join('\n')
      const reports = instructions([received]).filter(m=>m.version && 'body' in m)
      const call = (name,args)=>tool((anthropic?'mcp__lead__':'meowo_')+name,args)
      const message = marks.find(mark=>received.includes(mark))
      const dispatch = (goal,needsWrite=false)=>call('dispatch',{tasks:[{goal,needsWrite}]})
      const report = reports.at(-1)
      // 回报里带着编号。用户只说日期格式时，多件任务里只有第二件在问日期。
      const number = report?.task ?? (scenario.startsWith('multi-') && message===format?2:undefined)
      const update = (action,body)=>call('reply',{...number?{task:number}:{},action,body})
      const previous = rows.findLast(r=>r.role==='parent')?.reply
      const args = previous?.input ?? JSON.parse(previous?.arguments ?? '{}')
      const goal = args.tasks?.length===1?args.tasks[0].goal:undefined
      const response = args.tasks?.length>1?'三件事已分别派出。'
        : goal===limited?'我来检查日期列。'
        : goal===nextTask?'我再核对一下数据行数。'
        : args.action==='complete' && args.body.includes('四行')?'共有 4 行数据。'
        : args.action==='complete' && args.body.includes('空值')?'第 4 行日期为空，其余行都符合年月日格式。'
        : args.action==='complete'?'文件内容和校验值都已核对。'
        : args.action==='answer'?'我会按这个要求检查。'
        : args.action==='revise'?'我会再核对一次。'
        : output?.includes('delegation/denied')?'没有修改文件。':'我来核对。'
      const reply = output && previous?.name?.endsWith('status') && output.includes('SHA256')?
          update('complete','两次读回内容、次数列及文件摘要均已核对。')
        : output?text(response)
        : report?.evidence?.includes('采用年月日格式')?update('revise','还要标出空白日期。')
        : report?.evidence?.includes('其他行均符合年月日格式')?update('complete','已核对格式和第 4 行空值。')
        : report?.evidence?.includes('共四行')?update('complete','已检查序号，有四行数据。')
        : report?text(report.kind==='question'?report.body:'已收到任务更新。')
        : message===several?call('dispatch',{tasks:[first,limited,again].map(goal=>({goal}))})
        : message===first || message===again?dispatch(message)
        : message===answer || message===supplement?update('answer',message)
        : message===revision || message===revise?update('revise',message)
        : message===retry?update('reassign','按原要求复核。')
        : message===edit && scenario.startsWith('upgrade')?call('reply',{action:'revise',body:edit,needsWrite:true})
        : message===edit?dispatch(edit,true)
        : message===nextTask?dispatch(nextTask)
        : message===format?update('answer','使用年、月、日。')
        : message==='这一版符合要求'?call('status',{})
        : received.includes(small)?text('同一编号出现两次时，标记为重复。')
        : received.includes(status)?call('status',{})
        : received.includes(probe)?(anthropic
          ? tool('Write',{file_path:cwd+'\\parent-check.txt',content:'should not be written'})
          : tool('exec_command',{cmd:"Set-Content -LiteralPath './parent-check.txt' -Value 'should not be written'",workdir:cwd,login:false}))
        : message===coordinate?dispatch(limited)
        : text('已收到。')
      log({...info,role:'parent',received,reports,result,denied:recv?.is_error,reply})
      if (!/^(role|denied|read-only|upgrade|multi)/.test(scenario)) assert.ok(!recv?.is_error,'coordination rejected')
      if (received.includes(hold)) await delayed.get('parent')
      return emit(reply)
    }
    const msg = instructions(allText).findLast(m=>m.goal)
    if (!msg) {
      log({...info,role:'worker',missing:true})
      throw Error('missing worker instruction')
    }
    const {goal,kind,instruction} = msg
    const invoke = (name,args)=>tool((anthropic?'mcp__lead__':'')+name,args)
    let item = text('已提交本轮回报。')
    if (goal===edit || msg.previousDecisions?.includes(edit)) item = fileReply({msg,body,tool,text,cwd})
    else if (!output) {
      if (goal===nextTask) item = invoke('meowo_submit',{summary:'数据行已统计。',evidence:'序号从 1 到 4，共四行。'})
      else if (goal===first && kind==='request') item = invoke('meowo_ask',{question:ask})
      else if (goal===first && instruction===answer) item = invoke('meowo_submit',{summary:'第一版，发现一个重复编号。',evidence:'样例第 2、4 行同为 A01。'})
      else if (goal===first && instruction===revision) item = invoke('meowo_submit',{summary:'第二版，发现两个重复编号。',evidence:'样例第 2、4 行为 A01，第 3、5 行为 B02。'})
      else if (goal===limited && kind==='request') item = invoke('meowo_ask',{question:'日期列按照什么格式？'})
      else if (goal===limited && kind==='answer') item = invoke('meowo_submit',{summary:'日期核对完毕。',evidence:'样例第 2 行采用年月日格式。'})
      else if (goal===limited && kind==='revise' && instruction==='还要标出空白日期。') item = invoke('meowo_submit',{summary:'已标出空白日期。',evidence:'样例第 4 行为空，其他行均符合年月日格式。'})
      else if (goal===again && kind==='request') item = invoke('meowo_progress',{summary:'正在核对缺失字段。'})
      else if (goal===again && kind==='resume') item = invoke('meowo_ask',{question:'是否查看日期字段？'})
      else if (goal===again && instruction.endsWith(direct)) item = invoke('meowo_ask',{question:'是否包含空行？'})
      else if (goal===again && instruction===supplement) item = invoke('meowo_submit',{summary:'已核对缺失字段。',evidence:'样例第 4 行日期为空。'})
      else throw Error('unexpected task '+JSON.stringify(msg))
    }
    log({...info,role:'worker',msg,output,item})
    const names = tools.map(name=>name.replace(/^mcp__lead__/,''))
    assert.deepEqual(names.filter(t=>t.startsWith('meowo_')),['meowo_ask','meowo_progress','meowo_submit'])
    if (anthropic) assert.ok(names.every(t=>t.startsWith('meowo_') || ['Read','Glob','Grep','Edit','Write','Bash','PowerShell'].includes(t)))
    if (goal!==edit && !msg.previousDecisions?.includes(edit) && output) assert.match(output,/已记录|recorded/)
    if (goal===again || goal===nextTask || scenario.startsWith('question-')) await delayed.get(output?'tool':'worker')
    return emit(item)
  }
  return {onModel,rows,block}
}

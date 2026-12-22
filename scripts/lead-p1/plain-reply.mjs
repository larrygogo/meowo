// 三种模型接口的最小回复，只回一句「收到」。
import { randomUUID } from 'node:crypto'

export function reply(path,body,res) {
  const text = '收到'
  const sse = rows=>{ res.writeHead(200,{'Content-Type':'text/event-stream'}); res.end(rows.join('')) }
  if (path==='/v1/responses') {
    const id = 'resp_'+randomUUID()
    const item = {type:'message',id:'msg_'+randomUUID(),role:'assistant',content:[{type:'output_text',text}]}
    return sse([{type:'response.created',response:{id}},{type:'response.output_item.done',item},
      {type:'response.completed',response:{id,usage:{input_tokens:1,output_tokens:1,total_tokens:2,input_tokens_details:null,output_tokens_details:null}}}]
      .map(e=>'event: '+e.type+'\ndata: '+JSON.stringify(e)+'\n\n'))
  }
  if (path==='/v1/chat/completions') {
    const chunk = (delta,finish_reason=null)=>'data: '+JSON.stringify({id:'c1',object:'chat.completion.chunk',created:1,model:body.model,choices:[{index:0,delta,finish_reason}]})+'\n\n'
    return sse([chunk({role:'assistant',content:text}),chunk({},'stop'),'data: [DONE]\n\n'])
  }
  const message = {type:'message',id:'msg_'+randomUUID(),model:body.model,role:'assistant',content:[],stop_reason:null,stop_sequence:null,usage:{input_tokens:5,output_tokens:0}}
  if (!body.stream) {
    res.writeHead(200,{'Content-Type':'application/json'})
    return res.end(JSON.stringify({...message,content:[{type:'text',text}],stop_reason:'end_turn'}))
  }
  const emit = (type,data={})=>'event: '+type+'\ndata: '+JSON.stringify({type,...data})+'\n\n'
  sse([emit('message_start',{message}),emit('content_block_start',{index:0,content_block:{type:'text',text:''}}),
    emit('content_block_delta',{index:0,delta:{type:'text_delta',text}}),emit('content_block_stop',{index:0}),
    emit('message_delta',{delta:{stop_reason:'end_turn',stop_sequence:null},usage:{output_tokens:2}}),emit('message_stop')])
}

// A single authenticated step. No secret appears on the command line.
import {parley} from './parley.mjs'
import {createInterface} from 'node:readline/promises'
import {Writable} from 'node:stream'

const [step,buyer,seller,id,value,reason] = process.argv.slice(2)
async function main(){
  let key=process.env.PARLEY_KEY
  if(!key){
    if(!process.stdin.isTTY) throw Error('Use an interactive terminal or supply PARLEY_KEY')
    const output=new Writable({write(_c,_e,done){done()}})
    const rl=createInterface({input:process.stdin,output,terminal:true,historySize:0})
    try {
      process.stdout.write('Role key (hidden) ')
      key=(await rl.question('')).trim()
    } finally {rl.close();process.stdin.pause();console.log()}
  }
  const client=parley(key), order=client.trade(buyer,seller,id)
  const me=await client.identity()
  if(me.sandbox!==true)throw Error('Expected a simulated GBP workspace')
  const print=data=>console.log(JSON.stringify(data,null,2))
  if(step==='open'){
    if(!value)throw Error('Give a short reason for opening the dispute')
    const record=await order.dispute(value)
    return print({order:id,state:record.history.at(-1)})
  }
  if(step==='case')return print(await order.caseFile())
  if(step==='review')return print(await order.review())
  if(step==='nominate')return print(await order.nominate(value))
  if(step==='arbitration')return print(await order.arbitration())
  if(['approve','decline','withdraw'].includes(step)){
    if(!/^[1-9][0-9]*$/.test(value))throw Error('Inspect review first and use its exact seq')
    const vote=await order.sign(Number(value),step)
    return print({order:id,seq:vote.seq,status:vote.status})
  }
  if(['vote','award'].includes(step)){
    if(!['refund','release'].includes(value)||!reason)throw Error('Supply refund or release and a quoted reason')
    if(step==='award'){
      const file=await order.arbitration()
      if(file.arbitrator_workspace!==key.split('.')[1])throw Error('Unexpected arbitrator')
      return print(await order.award(value,reason))
    }
    const record=await order.vote(value,reason)
    return print({order:id,state:record.history.at(-1),votes:record.votes})
  }
  throw Error('See DISPUTES.md for the list of commands')
}
main().catch(e=>{
  if(e.code==='owner_required')console.error('Review required. Inspect the pending request, sign with each required reviewer, then repeat this exact step.')
  else console.error(e.message)
  process.exitCode=1
})

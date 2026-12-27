// One command and one credential per process. No key travels to the other developer.
import {parley} from './parley.mjs'
import {createInterface} from 'node:readline/promises'
import {Writable} from 'node:stream'
import {isDeepStrictEqual as equal} from 'node:util'

async function credential(role) {
  if (process.env.PARLEY_KEY) return process.env.PARLEY_KEY
  if (!process.stdin.isTTY) throw Error('Run in a terminal or inject PARLEY_KEY')
  const output = new Writable({write(_chunk,_enc,done) {done()}})
  const rl = createInterface({input:process.stdin,output,terminal:true,historySize:0})
  try {
    process.stdout.write(role + ' key (hidden) ')
    return (await rl.question('')).trim()
  } finally {rl.close();process.stdin.pause();console.log()}
}
const [step,buyer,seller,id,judge] = process.argv.slice(2)
const roles = new Map([['propose','buyer'],['accept','seller'],['fund','buyer'],
  ['deliver','seller'],['verify','buyer reviewer'],['release','buyer'],
  ['refund','seller'],['receipt','seller'],['inspect','buyer']])
const role = roles.get(step)
const terms = {
  category:'general', amount_pence:500,
  condition:'Return the sum of 17 and 25 as digits.',
  verification:{verifier:'buyer',rules:[{op:'equals',field:'correct',value:true}]}
}
function check(ok,message) { if (!ok) throw Error(message) }
async function main() {
  check(role && id, 'Use a step, buyer workspace ID, seller workspace ID and net- order ID')
  const key = await credential(role)
  check(key.split('.')[1] === (role==='seller'?seller:buyer), 'Wrong workspace for this step')
  const client = parley(key)
  const order = client.trade(buyer,seller,id)
  const me = await client.identity()
  check(me.sandbox && me.id===({'buyer':'cake-buyer','seller':'rose-bakery','buyer reviewer':'buyer'})[role], 'Wrong role key')
  if (judge !== undefined) {
    check(/^[0-9a-f]{32}$/.test(judge) && judge!==buyer && judge!==seller, 'Choose a distinct arbitrator workspace')
  }
  if (step==='propose') {
    const q=await client.quote(500)
    check(q.buyer_total_pence===500 && q.seller_net_pence===497,'Use default seller-paid pricing')
    await order.propose({...terms,arbitrator_workspace:judge})
  }
  const a=await order.read()
  check(a.buyer_workspace===buyer && a.seller_workspace===seller && a.terms.buyer==='cake-buyer'
    && a.terms.seller==='peer-'+seller && a.terms.fee_pence===3 && !a.terms.deadline
    && Object.entries(terms).every(([k,v])=>equal(v,a.terms[k])), 'Unexpected terms. Stop and inspect.')
  if (['accept','fund'].includes(step))
    check((a.arbitrator_workspace??undefined)===judge,'Confirm the agreed arbitrator ID as the last argument')
  const state=a.history.at(-1)
  console.log(id, state, a.terms.condition)
  if (step==='propose') return
  if (step==='inspect'||step==='receipt') {
    const r=await order.receipt()
    check(r.sandbox && r.real_money===false && r.order===id && r.currency==='GBP'
      && r.funded_pence===r.seller_pence+r.held_pence+r.refunded_pence+r.fee_pence,'Receipt mismatch')
    console.log('GBP pence',JSON.stringify({held:r.held_pence,seller:r.seller_pence,
      fee:r.fee_pence,refunded:r.refunded_pence,statement:r.seller_statement}))
    return
  }
  if (step==='verify') {
    check(state==='submitted','Wait for submission')
    const note=a.events.at(-1).note
    const result=await order.verify(note,{correct:note==='42'})
    check(result.failures.length===0,'Incorrect result. Do not release.')
    console.log('Verified. Buyer can now request release.')
    return
  }
  const action={accept:'accepted',fund:'funded',deliver:'submitted',release:'released',refund:'refunded'}[step]
  if (a.history.includes(action)) return
  if (step==='deliver') check((await order.receipt()).held_pence===500,'Missing hold')
  const d=await order.check(action)
  check(d.decision==='allow'||d.decision==='approval', 'Stopped by policy / '+d.reason)
  if (step==='release') check(a.decision?.failures?.length===0 && a.events.at(-1).note==='42','Inspect evidence')
  const result=step==='accept'?await order.accept(judge):await order.act(action,step==='deliver'?String(17+25):undefined)
  console.log(result.history.at(-1))
}
main().catch(e=>{console.error(e.message);process.exitCode=1})

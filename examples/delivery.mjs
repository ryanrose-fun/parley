// Offline input data. Only the sandbox API is contacted. Never give a model the reviewer key.
import {createInterface} from 'node:readline/promises'
import {Writable} from 'node:stream'
import {parley} from './parley.mjs'
import {randomBytes} from 'node:crypto'
import {isDeepStrictEqual as equal} from 'node:util'

function requireThat(ok, message) { if (!ok) throw Error(message) }
const id = process.argv[2] ?? 'proof-' + randomBytes(8).toString('hex')
requireThat(/^proof-[a-f0-9]{16}$/.test(id), 'Use the original proof order ID')
console.log('Resume with node examples/delivery.mjs ' + id)

async function credentials() {
  const roles = ['BUYER','SELLER','REVIEWER']
  const keys = roles.map(role => process.env['PARLEY_' + role])
  if (keys.some(Boolean)) return keys
  requireThat(process.stdin.isTTY && process.stdout.isTTY, 'Run in an interactive terminal or supply all three role secrets')
  const silent = new Writable({write(_chunk,_encoding,done) { done() }})
  const rl = createInterface({input:process.stdin, output:silent, terminal:true, historySize:0})
  try {
    for (const [i,role] of roles.entries()) {
      process.stdout.write(role + ' sandbox key (hidden) ')
      keys[i] = (await rl.question('')).trim()
      console.log()
    }
    return keys
  } finally { rl.close() }
}

async function run() {
  const keys = await credentials()
  const [buyer,seller,reviewer] = keys.map(parley)
  requireThat(new Set(keys.map(k => k.split('.')[1])).size === 1, 'Use a single workspace')
  for (const [client,expected] of [[buyer,'cake-buyer'],[seller,'rose-bakery'],[reviewer,'buyer']]) {
    const me = await client.identity()
    requireThat(me.sandbox === true && me.id === expected, 'Expected ' + expected)
  }
  const b = buyer.order(id), s = seller.order(id), v = reviewer.order(id)
  const terms = {
    buyer:'cake-buyer', seller:'rose-bakery', category:'general', amount_pence:500,
    condition:'Return a sorted list of unique tags from blue, red, blue, gold.',
    verification:{verifier:'buyer',rules:[
      {field:'sorted',op:'equals',value:true},
      {field:'complete',op:'equals',value:true}
    ]}
  }
  if (!process.argv[2]) {
    const q = await buyer.quote(500)
    requireThat(q.buyer_total_pence === 500 && q.seller_net_pence === 497, 'Use default seller-paid pricing')
    await b.propose(terms)
  }
  let a = await b.read()
  requireThat(Object.entries(terms).every(([k,val]) => equal(a.terms[k],val))
    && a.terms.fee_pence === 3 && a.terms.deadline == null, 'Unexpected order terms')
  const state = () => a.history.at(-1)
  async function advance(client,action,note) {
    const d = await client.check(action)
    requireThat(['allow','approval'].includes(d.decision), 'Stopped at ' + action + ' / ' + d.reason)
    await client.act(action,note)
    a = await b.read()
    requireThat(state() === action, 'Inspect the same order before continuing')
    console.log(action)
  }
  if (state() === 'proposed') await advance(s,'accepted')
  if (state() === 'accepted') await advance(b,'funded')
  if (state() === 'funded') {
    requireThat((await s.receipt()).held_pence === 500, 'Seller could not confirm hold')
    const result = [...new Set(['blue','red','blue','gold'])].sort()
    await advance(s,'submitted',JSON.stringify(result))
  }
  if (state() === 'submitted') {
    const note = a.events.at(-1).note
    const tags = JSON.parse(note)
    requireThat(Array.isArray(tags) && tags.every(x => typeof x === 'string'), 'Invalid tags')
    const facts = {sorted:equal(tags,[...tags].sort()), complete:equal([...tags].sort(),['blue','gold','red'])}
    if (!a.decision) {
      const gate = await b.check('released')
      requireThat(gate.reason === 'verification_required', 'Expected evidence gate')
      console.log('Release blocked until evidence is verified')
      await v.verify(note,facts)
      a = await b.read()
    }
    requireThat(facts.sorted && facts.complete && a.decision?.failures?.length === 0
      && a.decision.evidence.submission === note && equal(a.decision.evidence.facts,facts),
      'Delivery failed. Keep the hold and investigate.')
    console.log('Both checks passed')
    await advance(b,'released')
  }
  const r = await b.receipt()
  requireThat(r.sandbox === true && r.real_money === false && r.order === id && r.currency === 'GBP'
    && r.state === 'released' && r.funded_pence === 500 && r.seller_pence === 497
    && r.fee_pence === 3 && r.refunded_pence === 0 && r.held_pence === 0, 'Check settlement')
  console.log('Sandbox receipt verified. Seller 497p, fee 3p, held 0p.')
}
run().catch(e => {
  console.error(e.code === 'owner_required' ? 'Reviewer approval needed. See API.md before resuming.' : e.message)
  process.exitCode = 1
})

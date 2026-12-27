'use strict';
const $=s=>document.querySelector(s), panel=$('#panel'), dialog=$('dialog'), detail=$('#detail')
let space='',token='',data,tab='Agreements',generation=0
const money=p=>new Intl.NumberFormat('en-GB',{style:'currency',currency:'GBP'}).format(p/100)
const date=t=>new Date(t*1000).toLocaleString('en-GB',{dateStyle:'short',timeStyle:'short'})
function el(tag,text,cls){let x=document.createElement(tag);if(text!==undefined)x.textContent=text;if(cls)x.className=cls;return x}
function error(e){(dialog.open?$('#issue'):$('#error')).textContent=e.message}
function button(text,fn,cls){let b=el('button',text,cls);b.onclick=async()=>{b.disabled=true;try{await fn()}catch(e){error(e)}finally{b.disabled=false}};return b}
async function api(path,method='GET',body){
 const response=await fetch(path,{method,headers:{...(space?{'X-Parley-Org':space}:{}),Authorization:'Bearer '+token,'Content-Type':'application/json'},body:JSON.stringify(body),redirect:'error'})
 if(!response.ok){let msg=await response.text();try{msg=JSON.parse(msg).error}catch{}throw Error(response.status+' · '+msg.replaceAll('_',' '))}
 return response.json()
}
function modal(title){detail.replaceChildren(el('h2',title));$('#issue').textContent='';dialog.showModal()}
function table(names,rows){
 const table=el('table'),head=el('tr')
 for(const text of names)head.append(el('th',text))
 table.append(head)
 for(const row of rows){let tr=el('tr');for(const [index,cell] of row.entries()){let td=el('td');td.dataset.label=names[index];td.append(cell);tr.append(td)}table.append(tr)}
 return rows.length?table:el('p','No matching records.')
}
function pill(s){return el('span',s.replaceAll('_',' '),'tag '+(['released','active','balanced'].includes(s)?'good':['disputed','escalated','expired','revoked'].includes(s)?'warn':''))}
function form(fields,cta,fn){
 const f=el('form')
 for(const [name,label,options] of fields){
 const l=el('label',label),input=el(Array.isArray(options)?'select':options==='long'?'textarea':'input')
 if(Array.isArray(options))for(const val of options)input.append(el('option',val))
 input.name=name;input.required=true;l.append(input);f.append(l)
 }
 const b=el('button',cta,'primary');f.append(b)
 f.onsubmit=async e=>{e.preventDefault();b.disabled=true;try{const keep=await fn(Object.fromEntries(new FormData(f)));if(keep===true)return;dialog.close();await refresh()}catch(err){error(err)}finally{b.disabled=false}}
 detail.append(f)
}
async function view(id){
 const url='/agreements/'+id, rec=await api(url),a=rec.terms,state=rec.history.at(-1)
 modal(id);detail.append(el('p',rec.buyer_owner+' → '+rec.seller_owner+' · '+money(a.amount_pence)),pill(state),el('p',a.condition))
 if(data.access==='owner'&&data.id===rec.buyer_owner){
 const trust=await api('/trust/'+id)
 detail.append(trustCard(trust.history,trust.snapshot))
 }
 const history=await api(url+'/timeline')
 const lane=el('div',undefined,'timeline')
 for(const [i,e] of history.entries()){
 const step=el('details')
 const summary=el('summary',e.action.replaceAll('_',' ')+(e.pence?' · '+money(e.pence):''))
 step.append(summary,el('small',e.actor+' · '+date(e.at)+' · Event '+e.seq))
 if(e.note)step.append(el('p',e.note))
 step.open=i===history.length-1
 lane.append(step)
 }
 detail.append(lane)
 if(a.fee_pence)detail.append(el('p','Settlement fee '+money(a.fee_pence)+' · Net seller payout '+money(a.amount_pence-a.fee_pence)))
 const attachments=await api(url+'/evidence')
 for(const e of attachments)detail.append(el('h3','Evidence · '+e.actor),el('small',date(e.at)),el('p',e.item.reference),el('pre',e.item.note))
 if(data.role==='owner'&&data.access!=='viewer'&&['submitted','disputed'].includes(state))form([['reference','Evidence reference'],['note','Supporting evidence','long']],'Add evidence',async v=>{await api(url+'/evidence','POST',v);await view(id);return true})
 if(data.access==='viewer'){detail.append(el('p','View-only team access'));return}
 if(rec.decision)detail.append(el('pre',JSON.stringify(rec.decision,null,2)))
 if(state==='disputed'){
 detail.append(el('pre',JSON.stringify(rec.votes,null,2)))
 if(data.role==='operator')form([['action','Operator decision',['resolve_refund','resolve_release']],['note','Reason','long']],'Confirm settlement',v=>api(url+'/actions','POST',v))
 else if(!rec.votes[data.id]){
 detail.append(el('p','Your decision is final. Matching decisions settle immediately. Disagreements go to the operator.'))
 form([['outcome','Proposed outcome',['refund','release']],['reason','Reason','long']],'Submit decision',v=>api(url+'/vote','POST',v))
 }
 }else if(data.role==='owner'){
 const buyer=data.id===rec.buyer_owner
 const options=({proposed:buyer?['cancelled']:['accepted','cancelled'],accepted:buyer?['funded','cancelled']:['cancelled'],funded:buyer?['disputed']:['submitted','refunded','disputed'],submitted:buyer?['released','disputed']:['refunded','disputed']})[state]
 if(options)form([['action','Action',options],['note','Note or evidence reference']],'Confirm action',v=>api(url+'/actions','POST',v))
 if(state==='submitted'&&a.verification?.verifier===data.id&&rec.decision?.failures?.length!==0){
 detail.append(el('pre',JSON.stringify(a.verification,null,2)))
 form([['facts','Evidence facts as JSON','long']],'Check evidence',v=>api(url+'/verify','POST',{submission:rec.events.at(-1).note,facts:JSON.parse(v.facts)}))
 }
 }
}
function newOrder(){
 modal('New agreement')
 form([['id','Agreement ID'],['seller','Seller ID'],['amount','Amount in GBP'],['condition','Acceptance condition','long']],'Propose agreement',v=>{
 if(!/^[a-z0-9_-]{1,64}$/.test(v.id)||!/^\d{1,10}(\.\d{1,2})?$/.test(v.amount))throw Error('Check the ID and GBP amount.')
 return api('/agreements/'+v.id,'PUT',{buyer:data.id,seller:v.seller,amount_pence:Math.round(Number(v.amount)*100),condition:v.condition})
 })
}
function renderOrders(rows){
 let tools=el('div',undefined,'tools'),search=el('input'),body=el('div')
 search.placeholder='Search by ID, party or status';search.type='search';search.setAttribute('aria-label','Search orders')
 tools.append(search)
 if(tab==='Agreements'&&data.role==='owner'&&data.access!=='viewer')tools.append(button('+ New agreement',newOrder,'primary'))
 panel.append(tools,body)
 search.oninput=()=>{
 let filtered=rows.filter(r=>[r.id,r.buyer,r.seller,r.state,r.condition,r.buyer_agent,r.seller_agent].join(' ').toLowerCase().includes(search.value.toLowerCase()))
 body.replaceChildren(table(['Agreement','Buyer','Seller','Amount','Status',tab==='Disputes'?'Review due':'Updated'],filtered.map(a=>[button(a.id,()=>view(a.id)),a.buyer,a.seller,money(a.amount),pill(a.queue?.[0]||a.state),date(a.queue?.[1]||a.at)])))
 }
 search.oninput()
}
async function refresh(){
 const n=++generation
 $('#error').textContent=''
 const result=await api('/dashboard/me')
 if(n!==generation)return
 data=result;$('#login').hidden=true;$('#workspace').hidden=false;$('#exit').hidden=false
 $('#who').textContent=data.id+' / '+data.access
 const switcher=$('#space');switcher.replaceChildren();switcher.hidden=data.spaces.length<2
 for(const w of data.spaces){const o=el('option',w.name+' · '+w.access);o.value=w.id;switcher.append(o)}
 switcher.value=data.id
 $('#bell').hidden=data.role!=='owner'
 for(const b of document.querySelectorAll('nav button')){
 const label=b.textContent
 b.hidden=label==='Approvals'?!['viewer','owner'].includes(data.access):label==='Readiness'?data.role!=='operator':label==='Billing'?!(data.access==='owner'&&data.spaces.some(w=>w.id===data.id&&w.kind==='business')):['Agents','Policies'].includes(label)?data.access!=='owner':['Activity','Team','Getting started'].includes(label)&&data.role!=='owner'
 }
 if(data.role==='owner')inbox(n).catch(error)
 
 $('#heading').textContent=tab
 for(const b of document.querySelectorAll('nav button'))b.classList.toggle('active',b.textContent===tab)
 const orders=data.agreements.sort((a,b)=>b.at-a.at),disputed=orders.filter(o=>o.queue),held=orders.filter(o=>['disputed','funded','submitted'].includes(o.state)).reduce((s,o)=>s+o.amount,0)
 const summary=$('#summary');summary.replaceChildren()
 for(const [name,value] of [data.role==='owner'?['Available balance',money(data.balance)]:['Agreements',orders.length],['Held in escrow',money(held)],['Open disputes',disputed.length]]){
 const a=el('article');a.append(el('small',name),el('strong',value));summary.append(a)
 }
 $('#stamp').textContent='Simulated GBP · Updated '+date(data.now)
 panel.replaceChildren()
 if(tab==='Agreements'||tab==='Disputes')renderOrders(tab==='Agreements'?orders:disputed)
 if(tab==='Team')renderTeam()
 if(tab==='Approvals')await approvalsView(n)
 if(tab==='Policies')await policiesView(n)
 if(tab==='Agents')await agentsView(n)
 if(tab==='Billing')await billingView(n)
 if(tab==='Readiness')await readinessView(n)
 if(tab==='Getting started')onboarding()
 if(tab==='Agreements'&&data.access==='owner'&&!orders.length)panel.prepend(button('Set up your first order →',()=>go('Getting started')))
 if(tab==='Reports')renderReports(n)
 if(tab==='Risk alerts')panel.append(table(['Agent','Agreement','Reason','When'],data.alerts.map(a=>[a.actor,a.target,JSON.parse(a.reason).replaceAll('_',' '),date(a.at)])))
 if(tab==='Ledger'){
 const op=data.role==='operator'
 if(op){const check=await api('/ledger/reconcile');if(n!==generation)return;panel.append(el('p',check.balanced?'Balanced · '+check.entries+' journal entries':'Reconciliation failed'))}
 const rows=[]
 async function more(){
 const v=await api('/ledger/'+(op?'journal':data.id)+'?after='+(rows.at(-1)?.seq||0));if(n!==generation)return
 rows.push(...v.entries);panel.querySelectorAll('table,button').forEach(x=>x.remove())
 panel.append(table(['Seq','Activity','Debit','Credit','Amount'],rows.map(r=>[String(r.seq),r.action,r.debit,r.credit,money(r.pence)])))
 if(v.entries.length===100)panel.append(button('Load more',more))
 }
 await more()
 }
 if(tab==='Developers'){
 developer()
 panel.append(el('p','REST API · '+location.origin),el('pre','GET /session/me\nGET /agreements/{id}\nPOST /agreements/{id}/verify\nPOST /agreements/{id}/actions\nGET /ledger/{owner}'))
 if(data.access==='owner'){
 panel.append(el('p','Delegated agent credentials'))
 panel.append(table(['ID','Status','Limit per order','Expires','Access'],data.agents.map(a=>[button(a.id,()=>agentForm(a)),pill(a.active?'active':'inactive'),money(a.policy.per_transaction),date(a.policy.expires_at),a.active?button('Revoke',()=>{modal('Revoke '+a.id+'?');detail.append(el('p','This permanently disables the agent.'),button('Confirm revocation',async()=>{await api('/agents/'+a.id,'DELETE');dialog.close();await refresh()}))}):'—'])))
 }
 panel.append(el('p','MCP · stdio / parley-mcp'),el('pre','PARLEY_AGENT = <agent ID>\nPARLEY_TOKEN = <delegated key>\nPARLEY_PORT = '+location.port+'\n\nTools: parley_read, parley_create, parley_act'))
 }
}
$('#access').onsubmit=async e=>{e.preventDefault();const input=$('#secret');token=input.value.trim();input.value='';try{await refresh()}catch(err){token='';error(err)}}
$('#exit').onclick=()=>{token='';space='';generation++;location.reload()}
$('#close').onclick=()=>dialog.close()
$('#refresh').onclick=()=>refresh().catch(error)
for(const b of document.querySelectorAll('nav button'))b.onclick=()=>{tab=b.textContent;refresh().catch(error)}


function identifier(id){
 if(!/^[a-z0-9_-]{1,64}$/.test(id))throw Error('Use up to 64 lowercase letters, numbers, hyphens or underscores.')
 return id
}
function reveal(title,result,after){
 modal(title)
 detail.append(el('p','Save this sandbox credential privately. It appears once. Never send it in chat.'),el('pre',result.token))
 detail.append(button('Copy credential',()=>navigator.clipboard.writeText(result.token)),button('Continue',async()=>{dialog.close();await after()},'primary'))
 return true
}
dialog.addEventListener('close',()=>{if(!dialog.open)detail.replaceChildren()})
$('#signup').onclick=()=>{
 modal('Create your sandbox')
 detail.append(el('p','Start with £100 of test credit. A business can invite existing sandbox accounts to its team.'))
 form([['id','Account ID'],['name','Display name'],['kind','Account type',['business','personal']]],'Create account',async v=>{
 const r=await api('/register/'+identifier(v.id),'POST',{name:v.name,kind:v.kind})
 token=r.token
 return reveal('Welcome, '+v.name,r,async()=>{await refresh();modal('Your first agreement')
 detail.append(el('p','Share your public account ID '+v.id+' with a test counterparty. Sign out to register another test business, or use a second browser window.'),el('p','Use Developers to grant a buyer agent permission to propose work and fund it. A business can accept the order and submit evidence in Agreements.'),button('Open developers',()=>{dialog.close();return go('Developers')},'primary'))})
 })
}
async function go(name){tab=name;await refresh()}
$('#space').onchange=async e=>{
 space=e.target.value===data.actor?'':e.target.value
 panel.replaceChildren();$('#summary').replaceChildren()
 try{await go('Agreements')}catch(e){space='';await go('Agreements');error(e)}
}
$('#bell').onclick=()=>go('Activity').catch(error)
function renderTeam(){
 const current=data.spaces.find(w=>w.id===data.id)
 if(current&&data.access==='owner'){
 panel.append(button('Edit profile',()=>{
 modal('Edit display name')
 form([['name','Display name']],'Save profile',v=>api('/profile/me','PUT',{name:v.name,kind:current.kind}))
 detail.querySelector('[name=name]').value=current.name
 }),button('Rotate my key',async()=>{
 if(!confirm('Invalidate your old sign-in key immediately?'))return
 const r=await api('/principals/'+data.id+'/rotate','POST',{})
 token=r.token
 reveal('Replacement sign-in key',r,refresh)
 }))
 }
 if(!current||current.kind!=='business'){panel.append(el('p','Team management is available to registered business accounts.'));return}
 panel.append(el('h2',current.name),el('p','Public business ID · '+data.id))
 if(data.access!=='owner'){panel.append(el('p','Your access · '+data.access+' · Contact the owner to change permissions.'));return}
 panel.append(el('p','Viewers can inspect agreements, evidence and reports. Traders can also create, fund, settle and dispute orders on behalf of this business. Only owners can administer credentials and membership.'))
 function edit(id){
 modal(id?'Manage '+id:'Add existing member')
 form([...(id?[]:[['id','Registered account ID']]),['access','Access',id?['viewer','trader','remove']:['viewer','trader']]],'Save membership',v=>api('/team/'+identifier(id||v.id),'PUT',{access:v.access}))
 }
 panel.append(button('Add member',()=>edit(null),'primary'),table(['Member','Access','Controls'],data.team.map(m=>[m.id,m.access,button('Manage',()=>edit(m.id))])))
}
function agentForm(agent){
 modal(agent?.id||'Register agent')
 const p=agent?.policy
 if(agent){
 detail.append(el('pre',JSON.stringify(p,null,2)))
 if(agent.revoked||(!agent.active&&agent.policy.expires_at>data.now)){detail.append(el('p','This credential was revoked. Register a new agent to continue.'));return}
 detail.append(button('Rotate key',async()=>{
 if(!confirm('Invalidate the previous key immediately?'))return
 const r=await api('/principals/'+agent.id+'/rotate','POST',{})
 return reveal('Replacement key',r,refresh)
 }))
 }
 detail.append(el('p','Enter amounts in pence. Use comma-separated IDs and categories. Spending above the approval limit requires the owner.'))
 const inputs=[['counterparties','Allowed counterparties',p?.counterparties.join(',')||''],['categories','Categories',p?.categories.join(',')||'general'],['per_transaction','Per order',p?.per_transaction??500],['approval_above','Approval threshold',p?.approval_above??500],['daily','Daily budget',p?.daily??1000],['monthly','Monthly budget',p?.monthly??3000],['total','Lifetime budget',p?.total??5000],['expiry','Expires (local time)','']]
 if(!agent)inputs.unshift(['id','Agent ID',''])
 form(inputs.map(([k,label])=>[k,label]),agent?'Update permissions':'Issue key',async v=>{
 const id=identifier(agent?.id||v.id), actions=[...detail.querySelectorAll('input:checked')].map(x=>x.value)
 const csv=s=>s.split(',').map(x=>identifier(x.trim()))
 const body={actions,counterparties:csv(v.counterparties),categories:csv(v.categories),expires_at:Math.floor(new Date(v.expiry).getTime()/1000)}
 for(const k of ['daily','monthly','total','per_transaction','approval_above'])body[k]=Number(v[k])
 const r=await api('/agents/'+id,agent?'PUT':'POST',body)
 if(r.token)return reveal('Agent key · '+id,r,refresh)
 })
 const f=detail.querySelector('form')
 for(const [key,,val] of inputs){
 const x=f.elements.namedItem(key)
 if(key==='expiry'){
 x.type='datetime-local'
 const t=new Date(p?p.expires_at*1000:Date.now()+86400000)
 if(!isNaN(t))x.value=new Date(t.getTime()-t.getTimezoneOffset()*60000).toISOString().slice(0,16)
 }else{if(typeof val==='number'){x.type='number';x.min=key==='approval_above'?0:1}x.value=val}
 }
 const box=el('fieldset');box.append(el('legend','Allowed actions'))
 for(const a of ['read','proposed','accepted','funded','submitted','released','refunded','disputed','cancelled','expired']){
 const label=el('label'),x=el('input');x.type='checkbox';x.value=a;x.checked=(p?.actions||['read','proposed','funded']).includes(a);label.append(x,a);box.append(label)
 }
 f.prepend(box)
}
function developer(){
 const tools=el('div',undefined,'tools')
 if(data.access==='owner')tools.append(button('Register agent',()=>agentForm(null),'primary'))
 tools.append(button('Try the API',playground));panel.append(tools)
 panel.append(el('p','The sandbox API expects a bearer credential. Test a delegated buyer against a business using its public account ID. Amounts are in pence.'))
}
function playground(){
 modal('Sandbox API explorer')
 const routes={
 'GET /session/me':['Inspect the active credential.'],
 'GET /agreements/{id}':['Read a permitted agreement.'],
 'PUT /agreements/{id}':['Propose a £5 job. Replace the buyer with your agent ID and seller with a business ID.',{buyer:'buyer-agent',seller:'business',amount_pence:500,condition:'Supply an itemised quote'}],
 'POST /agreements/{id}/actions':['Submit one action allowed by the current grant and agreement state.',{action:'funded'}],
 'GET /agreements/{id}/evidence':['Read supporting evidence.'],
 'POST /agreements/{id}/evidence':['Add supporting material as an owner or trader.',{reference:'quote-1',note:'Itemised quote delivered'}],
 'POST /agreements/{id}/vote':['Submit an owner decision on a dispute.',{outcome:'refund',reason:'Delivery incomplete'}],
 'POST /agreements/{id}/verify':['Run the agreed verification rules as the designated verifier. The submission must match the latest delivery.',{submission:'quote-1',facts:{correct:true}}],
 'GET /activity/me':['Read your organisation activity and unread count.'],
 'GET /reports/me':['Fetch a scoped sandbox report. Add q, state, side, from or until to filter the HTTP endpoint.']
 }
 const select=el('select'),hint=el('p'),id=el('input'),key=el('input'),body=el('textarea'),response=el('pre')
 for(const name of Object.keys(routes))select.append(el('option',name))
 id.placeholder='Agreement ID';key.type='password';key.autocomplete='off';key.placeholder='Optional delegated Parley key · blank uses workspace'
 select.onchange=()=>{const [text,v]=routes[select.value];hint.textContent=text;id.hidden=!select.value.includes('{id}');body.hidden=!v;body.value=JSON.stringify(v||{},null,2);response.textContent=''}
 select.onchange()
 detail.append(select,hint,id,key,body,button('Send sandbox request',async()=>{
 const [method,route]=select.value.split(' '),url=id.hidden?route:route.replace('{id}',identifier(id.value))
 const payload=body.hidden?undefined:JSON.parse(body.value)
 const secret=key.value.trim()
 if(secret&&!secret.startsWith('parley_'))throw Error('Only use a delegated Parley sandbox credential.')
 if(method!=='GET'&&!confirm(method+' '+url+' will update sandbox records. Continue?'))return
 const r=await fetch(url,{method,redirect:'error',headers:{...(!secret&&space?{'X-Parley-Org':space}:{}),Authorization:'Bearer '+(secret||token),'Content-Type':'application/json'},body:JSON.stringify(payload)})
 const raw=await r.text()
 let value;try{value=JSON.stringify(JSON.parse(raw),null,2)}catch{value=raw}
 response.textContent=r.status+' '+r.statusText+'\n'+value
 },'primary'),response)
}
async function inbox(n){
 const v=await api('/activity/me')
 if(n!==generation)return
 $('#bell').textContent='Activity · '+v.unread
 if(tab!=='Activity')return
 const list=v.events.map(e=>[String(e.seq),date(e.at),e.actor,e.target,e.action.replaceAll('_',' ')+(e.extra?' · '+Object.values(e.extra).join(' / '):''),e.seq>v.seen?'New':'Read'])
 panel.replaceChildren(el('p',v.unread+' unread updates'))
 if(v.unread)panel.append(button('Mark all read',async()=>{await api('/activity/me','POST',{seq:v.events[0].seq});await inbox(n)}))
 panel.append(table(['Event','When','Actor','Target','Activity','Status'],list))
}
setInterval(()=>{if(data?.role==='owner'&&token&&!document.hidden&&!dialog.open)inbox(generation).catch(error)},15000)
function renderReports(n){
 const f=el('form',undefined,'tools'),out=el('div')
 for(const [name,title,options] of [['q','Search'],['state','Status',['','proposed','accepted','funded','submitted','released','refunded','expired','disputed','cancelled']],['side','Role',['','buyer','seller']],['from','Updated from'],['until','Updated through']]){
 const l=el('label',title),x=el(options?'select':'input');x.name=name
 if(options)for(const v of options){const o=el('option',v||'All');o.value=v;x.append(o)}
 else x.type=name==='q'?'search':'date'
 l.append(x);f.append(l)
 }
 f.append(el('button','Apply filters','primary'));panel.append(f,out)
 let revision=0
 async function load(){
 const seq=++revision
 const q=new URLSearchParams(new FormData(f))
 for(const k of ['from','until']){
 const val=q.get(k)
 if(!val){q.delete(k);continue}
 const d=new Date(val+'T00:00:00')
 if(k==='until')d.setDate(d.getDate()+1)
 q.set(k,Math.floor(d.getTime()/1000))
 }
 const v=await api('/reports/me?'+q)
 if(n!==generation||seq!==revision)return
 const cols=['Agreement','Buyer','Seller','Gross GBP','Status','Fee on release GBP','Updated UTC']
 const lines=v.rows.map(r=>[r.id,r.buyer,r.seller,(r.amount/100).toFixed(2),r.state,(r.state==='released'?r.fee/100:0).toFixed(2),new Date(r.at*1000).toISOString()])
 out.replaceChildren(el('p',v.rows.length+' agreements · Gross '+money(v.gross)+' · Held '+money(v.held)+' · Released '+money(v.released)+' · Refunds '+money(v.refunds)+' · Fees '+money(v.fees)))
 out.append(button('Export CSV',()=>{
 const text=[cols,...lines].map(row=>row.map(x=>'"'+String(x).replace(/^[-+=@]/,"'$&").replaceAll('"','""')+'"').join(',')).join('\r\n')
 const a=el('a');a.href=URL.createObjectURL(new Blob([text],{type:'text/csv'}));a.download='parley-sandbox.csv';a.click();setTimeout(()=>URL.revokeObjectURL(a.href),1000)
 }),table(cols,lines))
 }
 f.onsubmit=e=>{e.preventDefault();load().catch(error)};load().catch(error)
}

function card(title,desc){
 const block=el('article',undefined,'unit')
 block.append(el('h2',title),el('p',desc))
 return block
}
function onboarding(){
 const wrap=el('div',undefined,'units')
 const steps=[
 ['Account created','Your public ID is '+data.id+'. Share only this ID with a counterparty.',true,'View profile','Team'],
 ['Choose a counterparty','Use a registered test business. Register one in a separate browser profile if needed.',data.agreements.length>0,'See examples','Developers'],
 ['Grant an agent access','Allow a counterparty, set a per-order ceiling and choose an expiry.',data.agents.some(x=>x.active),'Manage agents','Agents'],
 ['Propose an order','Use Try the API with the delegated key. The seller accepts the proposed conditions.',data.agreements.length>0,'Open API explorer','Developers'],
 ['Review delivery','Open the agreement to inspect its timeline, check evidence and release or dispute the payment.',data.agreements.some(a=>['released','refunded'].includes(a.state)),'View agreements','Agreements']
 ]
 for(const [i,[name,desc,ok,cta,target]] of steps.entries()){
 const box=card(name,desc);box.prepend(el('small',ok?'✓ Complete':'Step '+(i+1)))
 if(target!=='Agents'||data.access==='owner')box.append(button(cta,()=>go(target)))
 wrap.append(box)
 }
 panel.append(wrap)
}
async function agentsView(n){
 const agents=await api('/delegates/me')
 if(n!==generation)return
 const controls=el('div',undefined,'tools'),filter=el('input'),wrap=el('div',undefined,'units')
 filter.type='search';filter.placeholder='Find an agent or counterparty'
 controls.append(filter,button('Register agent',()=>agentForm(null),'primary'))
 panel.append(controls,wrap)
 filter.oninput=()=>{
 wrap.replaceChildren()
 for(const a of agents.filter(a=>[a.id,...a.policy.counterparties].join(' ').includes(filter.value.toLowerCase()))){
 const p=a.policy,b=card(a.id,p.counterparties.join(', ')+' · '+a.orders+' funded orders')
 b.prepend(pill(a.revoked?'revoked':a.active?'active':'expired'))
 for(const [k,title] of [['daily','Today'],['monthly','Month'],['total','Lifetime']]){
 const meter=el('progress');meter.max=p[k];meter.value=a[k];meter.setAttribute('aria-label',title)
 b.append(el('div',title+' · '+money(a[k])+' / '+money(p[k])),meter)
 }
 b.append(el('p',money(p.per_transaction)+' per order · approval above '+money(p.approval_above)),el('small','Expires '+date(p.expires_at)),el('p',p.actions.join(' · ')))
 b.append(button('Permissions',()=>agentForm(a)))
 if(!a.revoked)b.append(button('Revoke key',async()=>{
 if(!confirm('Permanently disable '+a.id+'?'))return
 await api('/agents/'+a.id,'DELETE');await refresh()
 }))
 wrap.append(b)
 }
 if(!wrap.childNodes.length)wrap.append(card('No matching agents','Register an agent to issue its first delegated key.'))
 }
 filter.oninput()
}
async function billingView(n){
 const v=await api('/billing/me');if(n!==generation)return
 const s=v.state,paid=s.plan==='Business'
 const box=card(s.plan+' · '+(paid?money(v.price_pence):money(0))+' / 30 days','Illustrative sandbox pricing. No real charges or automatic renewals. This simulation leaves the escrow ledger and feature access unchanged.')
 if(paid)box.append(el('p',(s.cancel?'Cancels':'Renews')+' at the next simulated boundary · '+date(s.through)))
 function change(label,action){
 box.append(button(label,async()=>{
 if(!confirm(label+' in the sandbox?'))return
 await api('/billing/me','POST',{revision:s.revision,action});await refresh()
 }))
 }
 if(!paid)change('Simulate subscription','subscribe')
 else{change(s.cancel?'Resume subscription':'Cancel at period end',s.cancel?'resume':'cancel');change('Advance one period','advance')}
 panel.append(box,el('h2','Test invoices'),table(['Invoice','Period starts','Through','Amount','Status','Receipt'],v.invoices.map(i=>[String(i.number),date(i.start),date(i.through),money(i.amount_pence),i.status,button('View',()=>{
 modal('Test invoice '+i.number);detail.append(el('p',data.id+' · '+i.plan),el('p',date(i.start)+' – '+date(i.through)),el('h2',money(i.amount_pence)),el('p','Simulation only · Nothing payable'))
 })])))
}
async function readinessView(n){
 const v=await api('/readiness/me');if(n!==generation)return
 const count=v.items.filter(i=>i.reference).length
 panel.append(card('Live operation · '+v.decision,count+' of '+v.items.length+' references recorded · '+v.businesses+' test businesses · '+v.invoices+' simulated invoices. References are unverified. No approval or live access is granted.'))
 panel.append(table(['Review area','Evidence reference','Updated','Action'],v.items.map(i=>[i.title,i.reference||'Missing',i.at?date(i.at):'—',button('Record',()=>{
 modal(i.title);detail.append(el('p','Use a private document identifier only. No personal data or secrets.'))
 form([['reference','Evidence reference']],'Save reference',x=>api('/readiness/me','POST',{item:i.id,reference:x.reference}))
 if(i.reference)detail.append(button('Clear reference',async()=>{await api('/readiness/me','POST',{item:i.id,reference:''});dialog.close();await refresh()}))
 })])))
}

async function policiesView(n){
 const path='/policies/me',{book,history,versions}=await api(path)
 if(n!==generation)return
 const {revision,rules}=book
 const send=(command,params)=>api(path,'POST',{command,revision,...params})
 const edit=(key='org')=>{
 const r=rules[key]||{}
 modal('Delegated spending rules')
 detail.append(el('p','Amounts in pence. Empty fields inherit other limits. Lists use comma-separated IDs. Create a department before assigning agents.'))
 const levels=['Inherit','0 Observer','1 Research only','2 Negotiator','3 Assisted','4 Autonomous buyer','5 Autonomous operator']
 const fields=[['scope','Scope',['org','dept','agent','deal']],['key','Department, agent or agreement ID'],['department','Department membership (agent only)'],['level','Maximum autonomy',levels],['frozen','Suspend writes',['No','Yes']],['allowed','Allowed suppliers or buyers'],['blocked','Blocked IDs'],['categories','Allowed categories'],['verification','Require verification contract',['No','Yes']],['deadline','Require deadline',['No','Yes']]]
 fields.push(['trust_limits','Use supplier trust limits',['No','Yes']],['reviewers','Required team viewer IDs, comma-separated'],['weekdays','UTC weekdays (1 Monday to 7 Sunday, comma-separated)'],['starts_at','Mandate starts (UTC)'],['ends_at','Mandate ends (UTC)'])
 const limits={idle_days:'Suspend after idle days (1-365)',price_tolerance_bps:'Price increase before review (basis points)',fee_tolerance:'Fee increase before review (pence)',review_above:'Require co-signatures above (pence)',review_minutes:'Approval window (1-15 minutes)',start_hour:'Start hour UTC (0-23)',end_hour:'End hour UTC (1-24)',new_supplier:'New supplier open limit',supplier_held:'Open limit per supplier',supplier_percent:'Supplier share of monthly cap (%)',dispute_stop:'Stop after supplier disputes in 24h',unusual_percent:'Review above % of average (100-10000)',order:'Per order',approval:'Require approval above',hourly:'Rolling hour',daily:'UTC day',monthly:'UTC month',held:'Maximum held',reserve:'Minimum available reserve',fee_bps:'Maximum fee (basis points)',velocity:'Orders per minute',split:'Pence per supplier per minute',inspection:'Inspection time (seconds)'}
 const draft=v=>{
 const scope=v.scope==='org'?'org':v.scope+':'+v.key.trim()
 const rule={}
 for(const k in limits)if(v[k]!=='')rule[k]=Number(v[k])
 if(v.level!=='Inherit')rule.level=Number(v.level[0])
 if(v.department.trim())rule.department=v.department.trim()
 for(const k of ['frozen','verification','deadline','trust_limits'])rule[k]=v[k]==='Yes'
 for(const k of ['allowed','blocked','categories','reviewers'])rule[k]=v[k].split(',').map(s=>s.trim()).filter(Boolean)
 if(scope!==key&&rules[scope])throw Error('Edit the existing scope directly')
 rule.weekdays=v.weekdays.split(',').map(s=>s.trim()).filter(Boolean).map(x=>{if(!/^[1-7]$/.test(x))throw Error('Weekdays must be 1 to 7');return Number(x)})
 for(const k of ['starts_at','ends_at'])if(v[k])rule[k]=Date.parse(v[k]+'Z')/1000
 if((rule.start_hour===undefined)!==(rule.end_hour===undefined))throw Error('Enter both start and end hours')
 if(rule.supplier_percent!==undefined&&rule.monthly===undefined)throw Error('Enter a monthly limit for this scope')
 return {scope,rule}
 }
 form([...fields,...Object.entries(limits)],'Save policy',async v=>{await send('save',draft(v))})
 const f=detail.querySelector('form')
 for(const x of f.elements){
 const k=x.name;if(!k)continue
 x.required=false
 if(k in limits){x.type='number';x.min=0;x.step=1}
 if(k==='review_minutes'){x.min=1;x.max=15}
 if(k==='reviewers')x.placeholder=data.team.filter(m=>m.access==='viewer').map(m=>m.id).join(', ')
 if(k==='starts_at'||k==='ends_at'){x.type='datetime-local';x.step=1;x.value=r[k]==null?'':new Date(r[k]*1000).toISOString().slice(0,19);continue}
 if(k==='scope')x.value=key.split(':')[0]
 else if(k==='key')x.value=key.split(':')[1]||''
 else if(k==='level')x.selectedIndex=(r.level??-1)+1
 else if(typeof r[k]==='boolean')x.value=r[k]?'Yes':'No'
 else x.value=r[k]??''
 }
 const result=el('p')
 const input=(label)=>{const l=el('label',label),x=el('input');l.append(x);detail.append(l);return x}
 detail.append(el('h3','Preview funding before saving'))
 const agent=input('Buyer agent ID'),deal=input('Accepted agreement ID')
 f.addEventListener('input',()=>result.textContent='')
 detail.append(button('Preview draft',async()=>{
 if(!f.reportValidity())return
 const v=await send('preview',{...draft(Object.fromEntries(new FormData(f))),agent:agent.value.trim(),deal:deal.value.trim()})
 result.textContent=['current','draft'].map(k=>k+' '+v[k].decision+' / '+v[k].reason+' / '+v[k].scope).join(' -> ')
 }),result)
 }
 const simulate=()=>{
 modal('Test saved policies')
 const out=el('p')
 form([['agent','Agent ID'],['deal','Existing agreement ID'],['action','Action',['funded','released','refunded','accepted','submitted','disputed','cancelled']]],'Evaluate',async v=>{
 const d=await api(path,'POST',{command:'simulate',...v})
 out.textContent=d.decision.toUpperCase()+' · '+d.reason.replaceAll('_',' ')+' · '+d.scope+' · v'+d.revision
 return true
 })
 detail.append(out)
 }
 panel.append(el('h2','Delegated spending · v'+revision),el('p','All scopes apply together. These rules restrict agent actions only. Owner actions remain separate.'),button('New policy',()=>edit('dept:'),'primary'),button('Test policy',simulate))
 const org=rules.org||{}
 panel.append(button(org.frozen?'Resume agents':'Freeze all agents',async()=>{
 if(confirm('Change delegated access for this workspace?')){await send('save',{scope:'org',rule:{...org,frozen:!org.frozen}});await refresh()}
 }))
 panel.append(table(['Scope','Status','Rules','Remove'],Object.entries(rules).map(([key,r])=>[key,pill(r.frozen?'frozen':'active'),button('Edit',()=>edit(key)),button('Remove',async()=>{if(confirm('Remove '+key+' restrictions?')){await send('remove',{scope:key});await refresh()}})])))
 if(versions.length>1){
 const group=el('details')
 group.append(el('summary','Compare and restore versions'))
 for(const old of versions.slice(1))group.append(button('Compare v'+old.revision+' / '+date(old.at),async()=>{
 const diff=await api(path,'POST',{command:'compare',seq:old.seq})
 if(diff.revision!==revision)throw Error('Refresh to see the latest rules')
 modal('Version '+old.revision+' compared with '+revision)
 detail.append(el('p','Restoring replaces all scopes and invalidates outstanding approvals. Existing freezes must remain in place.'),el('pre',JSON.stringify(diff.changes,null,2)),button('Restore as new version',async()=>{
 if(!confirm('Replace current policies with version '+old.revision+'?'))return
 await send('restore',{seq:old.seq});dialog.close();await refresh()
 }))
 }))
 panel.append(group)
 }
 panel.append(el('h2','Decisions and changes'),el('p','See Approvals for signatures and expiry. The agent must retry after everyone signs.'))
 const reviewed=new Set(history.filter(h=>h.event==='policy_review_log').map(h=>h.details.request))
 for(const h of history){
 const d=h.details, box=el('details')
 const title=d.decision?[d.agent,d.action,d.deal,money(d.amount),d.decision,d.alert?.reason||d.reason].join(' · '):d.rules?'Policy version '+d.revision:(d.choice==='withdraw'?'Withdrawn':d.approve?'Approved':'Declined')+' #'+d.request
 box.append(el('summary','#'+h.seq+' · '+date(h.at)+' · '+title),el('pre',JSON.stringify(d,null,2)))
 if(d.decision==='approval'&&d.revision===revision&&!reviewed.has(h.seq)&&data.now-h.at<d.ttl){
 box.append(button('Inspect agreement',()=>view(d.deal)))
 for(const approve of [true,false])box.append(button(approve?'Approve once':'Decline',async()=>{
 if(confirm((approve?'Approve ':'Decline ')+d.action+' '+money(d.amount)+' for '+d.deal+'?')){await send('review',{seq:h.seq,approve});await refresh()}
 }))
 }
 panel.append(box)
 }
}

function trustCard(h,snap){
 const card=el('details')
 card.append(el('summary','Supplier trust and payment details · '+snap.seller))
 if(h){
 card.append(el('p',h.completed+' qualifying sales · '+h.open_disputes+' open disputes · '+h.disputed+' historical disputes'))
 card.append(el('p','Trust tier ceiling if enabled · '+money(h.limit)))
 if(h.changed)card.append(el('p','Account details changed since the last qualifying sale.'))
 if(h.reference!==null)card.append(el('p','Previous comparable order · '+h.reference_deal+' · '+money(h.reference)+' · fee '+money(h.reference_fee)))
 }
 card.append(el('p',snap.currency+' · '+money(snap.terms.amount_pence)+' · fee '+money(snap.terms.fee_pence||0)),el('p',snap.terms.condition))
 const linked=Object.entries(snap.beneficiary.accounts)
 card.append(el('p',linked.length?'Destination fingerprints · '+linked.map(([rail,fp])=>rail+' '+fp.slice(0,12)).join(', '):'Local ledger only · no linked beneficiary'))
 const details=el('details')
 details.append(el('summary','Full snapshot'),el('pre',JSON.stringify(snap,null,2)))
 card.append(details)
 return card
}
async function approvalsView(n){
 const path='/approvals/me'
 const {items,actor,now}=await api(path)
 if(n!==generation)return
 panel.append(el('h2','Payment approvals'),el('p','Requests from the last 15 minutes. Every listed reviewer must sign before the agent retries. A decline or withdrawal blocks this request.'),button('Refresh approvals',refresh))
 if(!items.length)panel.append(el('p','No recent requests assigned to you.'))
 for(const item of items){
 const box=el('article')
 const signed=item.votes.some(v=>v.actor===actor&&v.choice==='approve')
 const title='#'+item.seq+' · '+item.deal+' · '+item.action+' · '+money(item.amount)
 box.append(el('h3',title),pill(item.status),el('p',item.agent+' · policy v'+item.revision+' · '+(item.expires>now?'Expires ':'Expired ')+date(item.expires)))
 if(item.alert)box.append(el('p','Review trigger · '+item.alert.reason.replaceAll('_',' ')))
 if(item.changes.length)box.append(el('p','Changed since request · '+item.changes.join(', '),'warn'))
 if(item.snapshot)box.append(trustCard(item.trust,item.snapshot))
 box.append(el('p','Required accounts · '+item.required.join(', ')),button('Inspect agreement',()=>view(item.deal)))
 for(const vote of item.votes)box.append(el('p',vote.actor+' · '+vote.choice+' · '+date(vote.at)+' · '+vote.note))
 const choices=item.status==='pending'&&!signed?['approve','decline']:signed&&['pending','approved'].includes(item.status)?['withdraw']:[]
 if(choices.length){
 const label=el('label','Review note (optional)')
 const note=el('input');note.maxLength=300;label.append(note);box.append(label)
 for(const choice of choices)box.append(button({approve:'Sign approval',decline:'Decline request',withdraw:'Withdraw signature'}[choice],async()=>{
 if(!confirm(choice+' '+title+'?'))return
 await api(path,'POST',{seq:item.seq,revision:item.revision,choice,note:note.value})
 await refresh()
 }))
 }
 box.append(button('Download review record',()=>{
 const file=new Blob([JSON.stringify({sandbox:true,organisation:data.id,as_of:now,request:item},null,2)],{type:'application/json'})
 const link=el('a');link.href=URL.createObjectURL(file);link.download='parley-review-'+item.seq+'.json'
 link.click();setTimeout(()=>URL.revokeObjectURL(link.href),1000)
 }))
 panel.append(box)
 }
}

'use strict'
const $=s=>document.querySelector(s)
const samples=[
['sdk/rust · Run cargo run --manifest-path sdk/rust/Cargo.toml --example inspect -- quote',`let client = parley_sdk::Client::new(
    std::env::var("PARLEY_TOKEN")?, 38471
)?;
let timeline = client.timeline("quote")?;`],
['sdk/python · Run from the SDK directory',`import os
from parley import Client
client = Client(os.environ["PARLEY_TOKEN"])
print(client.timeline("quote"))`],
['sdk/typescript · Build with node sdk/typescript/build.cjs and run in Node.js',`import {Client} from "./dist/index.js"
const client = new Client(process.env.PARLEY_TOKEN)
console.log(await client.timeline("quote"))`]]
const buttons=document.querySelectorAll('#langs button')
buttons.forEach((b,i)=>b.onclick=()=>{
 buttons.forEach(x=>x.setAttribute('aria-pressed',String(x===b)))
 $('#source').textContent=samples[i][0];$('#code').textContent=samples[i][1]
})
buttons[0]?.click()
function add(parent,tag,text){const x=document.createElement(tag);x.textContent=text;parent.append(x);return x}
if($('#demo'))$('#demo').onsubmit=async e=>{
 e.preventDefault()
 const button=$('#demo button'),out=$('#result')
 button.disabled=true
 try{
 const r=await fetch('/sandbox/run',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({amount_pence:Math.round(Number($('#amount').value)*100),outcome:$('#outcome').value})})
 if(!r.ok)throw Error()
 const v=await r.json()
 out.replaceChildren();add(out,'small','Sandbox ledger · Balanced')
 for(const [key,label] of Object.entries({buyer:'Buyer remaining',held:'Held',seller:'Seller receives',fees:'Example fee'})){
 const row=add(out,'div','');row.className='pair';add(row,'span',label);add(row,'b','£'+(v[key]/100).toFixed(2))
 }
 const list=add(out,'ol','')
 for(const event of v.timeline)add(list,'li',event.action.replaceAll('_',' ')+' · '+event.actor)
 }catch{out.textContent='Could not run this example. Check the amount and try again.'}finally{button.disabled=false}
}

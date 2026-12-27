'use strict';
// Joins what two screens show with what the books say, in one receipt.
//
// The browser asks a pinned program about the values it compared: document, account,
// customer, vendor and item numbers, amounts, quantities and dates. The program answers with the value each set of
// books holds and signs the answer. The browser then compares screen and books itself,
// so the program's own verdict is never taken on trust. Anyone with the public key can
// check the receipt later, offline.
const crypto=require('node:crypto');
const sha=s=>crypto.createHash('sha256').update(s).digest('hex');
const ID=/^[A-Z0-9|]{1,60}$/,DATE=/^\d{4}-\d{2}-\d{2}$/,NUMBER=/^(-?\d{1,30}(?:\.\d{1,10})?)(?: ([A-Z]{1,3}|%))?$/,HEX=/^[a-f0-9]{64}$/;
// The only kinds of value a check can ask about. A page cannot add words of its own.
const KIND={amount:NUMBER,qty:NUMBER,price:NUMBER,debit:NUMBER,credit:NUMBER,date:DATE,due:DATE,customer:ID,vendor:ID,account:ID,item:ID,'open total':NUMBER,'invoice total':NUMBER,'order count':NUMBER,'last entry':ID,'total amount':NUMBER,'total debit':NUMBER,'total credit':NUMBER};
function text(v,field){
 if(!v||v.t==='blank')return null;
 let s='';
 if(v.t==='num'){const d=(v.v<0n?-v.v:v.v).toString().padStart(11,'0'),f=d.slice(-10).replace(/0+$/,''),u=v.cur||v.unit;s=(v.v<0n?'-':'')+d.slice(0,-10)+(f?'.'+f:'')+(u?' '+u:'');}
 else if(v.t==='date'||v.t==='id')s=v.v;
 return KIND[field].test(s)?s:undefined;
}
// The question. Values that do not fit the list above are counted and left out.
function question({check,manifest,values,context,now=Date.now()}){
 const claims=[],seen=new Map();let left=0;
 for(const v of values){
  if(!Object.hasOwn(KIND,v.field)||v.key&&!ID.test(v.key)||v.line&&!ID.test(v.line)){left++;continue;}
  const a=text(v.left,v.field),b=text(v.right,v.field);
  if(a===undefined||b===undefined){left++;continue;}
  if(a===null&&b===null)continue;
  // The same document can be listed more than once. Each listing is its own claim.
  const id=[v.key,v.line,v.field].join('/'),n=(seen.get(id)||0)+1;seen.set(id,n);
  claims.push({key:v.key||'',...(v.line?{line:v.line}:{}),...(n>1?{copy:n}:{}),field:v.field,left:a,right:b});
 }
 if(!claims.length)throw Error('These pages show no amounts, dates or document numbers that this check can use.');
 if(claims.length>5000)throw Error('These pages hold more than 5,000 values. Filter them first.');
 return {text:JSON.stringify({version:2,check,manifest,request:crypto.randomBytes(16).toString('hex'),asked:new Date(now).toISOString(),context,claims}),claims:claims.length,left};
}
// 1234.50 and 1234.5 are one number, and so are -0.00 and 0. Zeros in front stay, because
// 0042 can be an item number.
const plain=n=>(n.includes('.')?n.replace(/\.?0+$/,''):n).replace(/^-(?=0$)/,'');
function sameValue(a,b){
 // Many screens leave a zero blank.
 if(a===null||b===null)return a===b||/^-?0(?:\.0+)?(?: |$)/.test(a??b);
 const x=NUMBER.exec(a),y=NUMBER.exec(b);
 return x&&y?plain(x[1])===plain(y[1])&&(!x[2]||!y[2]||x[2]===y[2]):a===b;
}
// Checks a signed answer against the question it belongs to. Throws unless it fits.
function answer(request,signed,key){
 const pub=key instanceof crypto.KeyObject?key:crypto.createPublicKey({key:Buffer.from(key,'base64'),format:'der',type:'spki'}),bad=why=>{throw Error('The check gave no verified result. '+why);};
 if(typeof signed?.body!=='string'||typeof signed.signature!=='string'||Object.keys(signed).length!==2)bad('The answer is not in the expected form.');
 if(Buffer.from(signed.signature,'base64').toString('base64')!==signed.signature||!crypto.verify(null,Buffer.from(signed.body),pub,Buffer.from(signed.signature,'base64')))bad('The signature does not match.');
 const q=JSON.parse(request),r=JSON.parse(signed.body);
 if(r.product!=='QuorumProof Runtime'||r.version!==2||r.check!==q.check||r.manifest!==q.manifest)bad('It answers a different check.');
 if(r.request_sha256!==sha(request))bad('It answers a different question.');
 const late=Date.parse(r.issued)-Date.parse(q.asked);
 if(!(late>=-60000&&late<=900000))bad('The time does not fit.');
 if(!/^j-[a-z0-9-]{6,64}$/.test(r.job)||typeof r.passed!=='boolean'||!HEX.test(r.evidence?.bundle_sha256)||!HEX.test(r.evidence?.chain_head_sha256))bad('The evidence is missing.');
 if(!Array.isArray(r.rows)||r.rows.length!==q.claims.length)bad('Some values were not answered.');
 // null says that this check does not cover the value. It has to cover something.
 if(r.rows.every(row=>row===null))bad('It covers none of these values.');
 r.rows.forEach((row,i)=>{if(row!==null)for(const side of ['left','right'])if(row?.[side]!==null&&!(typeof row?.[side]==='string'&&KIND[q.claims[i].field].test(row[side])))bad('An answer is not in the expected form.');});
 return {q,r};
}
// Screen against books, value by value. The left screen belongs to the left books.
function join(request,signed,key){
 const {q,r}=answer(request,signed,key);
 const rows=q.claims.map((c,i)=>{
  if(r.rows[i]===null)return {...c,books:null,ties:null,why:[]};
  const b={left:r.rows[i].left,right:r.rows[i].right},why=[];
  if(!sameValue(c.left,b.left))why.push('The left screen and the left books differ');
  if(!sameValue(c.right,b.right))why.push('The right screen and the right books differ');
  if(!sameValue(b.left,b.right))why.push(b.right===null?'Missing from the right books':b.left===null?'Only in the right books':'The two books differ');
  return {...c,books:b,ties:!why.length,why};
 });
 const broken=rows.filter(x=>x.ties===false).length,outside=rows.filter(x=>x.ties===null).length;
 const unread=q.context?.unread||{};
 return {schema:'quorumproof.screen-tieout/1',check:q.check,job:r.job,ties:broken===0&&r.passed,complete:!unread.left&&!unread.right,values:rows.length-outside,broken,outside,runtime:{passed:r.passed,...r.evidence},rows,request,result:signed};
}
const seal=receipt=>JSON.stringify(receipt,null,1)+'\n';
// Works offline with nothing but the receipt and the public key. Every byte counts:
// the receipt is rebuilt from the signed parts and has to come out identical.
function verifyReceipt(file,key){
 const v=JSON.parse(file),again=join(v.request,v.result,key);
 if(seal(again)!==file)throw Error('The receipt was changed after it was made.');
 return again;
}
module.exports={KIND,answer,join,question,sameValue,seal,sha,verifyReceipt};

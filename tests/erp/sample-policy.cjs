'use strict';
// Builds a policy folder the way an administrator would: a company key, a signed
// policy, and the program for one named check. Everything in it is made up.
const fs=require('node:fs'),path=require('node:path'),crypto=require('node:crypto');
const {books}=require('./server.cjs'),{base,erpReads}=require('../../app/lib/policy.cjs');
const sha=s=>crypto.createHash('sha256').update(s).digest('hex');
const id=s=>s.replace('-','|'),num=(s,u)=>String(Number(s))+(u?' '+u:'');
// What the books hold for every value the check may be asked about.
function ledger(set){
 const d=books(set),out={},seen={};
 const put=(key,line,field,v)=>{const k=[key,line,field].join('/'),n=seen[k]=(seen[k]||0)+1;out[[key,line,n,field].join('/')]=v;};
 for(const r of d.OpenItems)for(const [f,v] of [['customer',id(r.Customer)],['date',r.DocumentDate],['due',r.DueDate],['amount',num(r.Amount,r.Currency)]])put(id(r.Document),'',f,v);
 for(const r of d.OrderLines)for(const [f,v] of [['item',id(r.Item)],['qty',num(r.Quantity,r.Unit)],['price',num(r.Price,'USD')],['amount',num(r.Extended,'USD')]])put(id(r.Order),r.Line,f,v);
 for(const r of d.TrialBalance)for(const [f,v] of [['debit',num(r.Debit)],['credit',num(r.Credit)]])put(r.Account,'',f,v);
 for(const [f,v] of [['open total',num(d.Summary.OpenReceivables,'USD')],['total amount',num(d.Summary.OpenReceivables,'USD')],['order count',d.Summary.OpenOrders],['last entry',id(d.Summary.LastEntry)],['total debit',num(d.Summary.TotalDebit)],['total credit',num(d.Summary.TotalCredit)]])put('','',f,v);
 return out;
}
// Stands in for QuorumProof Runtime. It answers from books.json and signs with a key
// made for this folder.
const countEvidence=` // Only the optional rerun fixture counts checks. Its unit is one
 // synthetic ledger ID, including IDs missing on either side.
 const counts={};
  const all=new Set([...Object.keys(b.left),...Object.keys(b.right)]);
  const ids=new Set(q.claims.map(id));
  if(!all.size || ids.size!==q.claims.length || ids.size!==all.size || [...all].some(k=>!ids.has(k)))throw Error('Fixture scope changed');
  counts.checks_total=all.size;
  counts.checks_passed=[...all].filter(k=>Object.hasOwn(b.left,k)&&Object.hasOwn(b.right,k)&&b.left[k]===b.right[k]).length;
`;
const program=(node,counted=false)=>`#!${node}
'use strict';
const fs=require('node:fs'),path=require('node:path'),crypto=require('node:crypto');
const sha=s=>crypto.createHash('sha256').update(s).digest('hex'),file=n=>fs.readFileSync(path.join(__dirname,n),'utf8');
let text='';process.stdin.on('data',b=>{text+=b;});process.stdin.on('end',()=>{
 const request=text.trimEnd(),q=JSON.parse(request),b=JSON.parse(file('books.json')),id=c=>[c.key,c.line||'',c.copy||1,c.field].join('/');
 const rows=q.claims.map(c=>({left:b.left[id(c)]??null,right:b.right[id(c)]??null}));
${counted?countEvidence:''} const body=JSON.stringify({product:'QuorumProof Runtime',version:2,check:q.check,manifest:sha(file('check-definition.json')),request_sha256:sha(request),job:'j-sample-'+q.request.slice(0,12),issued:new Date().toISOString(),
  passed:JSON.stringify(b.left)===JSON.stringify(b.right),evidence:{${counted?'...counts,':''}bundle_sha256:sha(file('books.json')),chain_head_sha256:sha(request+JSON.stringify(rows))},rows});
 process.stdout.write(JSON.stringify({body,signature:crypto.sign(null,Buffer.from(body),file('answer-key.pem')).toString('base64')}));
});
`;
// from names a folder with another check program and its files, to use in place of the
// stand-in. It holds check-erp-cutover, check-definition.json and result-key.txt.
function build(dir,{right='clean',node=process.execPath,from='',counted=false}={}){
 fs.mkdirSync(dir,{recursive:true,mode:0o755});fs.chmodSync(dir,0o755);fs.chmodSync(path.dirname(dir),0o755);
 const company=crypto.generateKeyPairSync('ed25519'),answers=crypto.generateKeyPairSync('ed25519'),write=(n,v,mode=0o644)=>{fs.writeFileSync(path.join(dir,n),v,{mode});fs.chmodSync(path.join(dir,n),mode);};
 const own=n=>from?fs.readFileSync(path.join(from,n),'utf8'):'';
 const definition=own('check-definition.json')||JSON.stringify({check:'erp-cutover',compares:'Open items, order lines and trial balance in the old and new books'})+'\n';
 write('management.pub',company.publicKey.export({type:'spki',format:'pem'}));write('check-definition.json',definition);
 const text=own('check-erp-cutover')||program(node,counted);write('check-erp-cutover',text,0o755);
 for(const n of from?fs.readdirSync(from):[])if(!['check-erp-cutover','check-definition.json','result-key.txt'].includes(n))write(n,own(n),0o600);
 if(!from){write('books.json',JSON.stringify({left:ledger('clean'),right:ledger(right)},null,1));write('answer-key.pem',answers.privateKey.export({type:'pkcs8',format:'pem'}),0o600);}
 const resultKey=own('result-key.txt').trim()||answers.publicKey.export({type:'spki',format:'der'}).toString('base64');
 const policy=(more={})=>({...base,product:'Quorum Browser',version:1,policyVersion:7,requires:['method-rules','named-checks','policy-version'],workspace:'cutover-rehearsal',issued:Date.now()-1000,expires:Date.now()+86400000,connector:'0'.repeat(64),allow:['127.0.0.1'],readOnly:true,
  methodRules:[...erpReads,{method:'GET',path:'*/ap/post-invoice*',effect:'block',note:'Posts an invoice'}],checks:{'erp-cutover':{title:'Old and new books',connector:sha(text),manifest:sha(definition),resultKey}},...more});
 const issue=(more,key=company)=>{const body=JSON.stringify(policy(more));write('grant.json',JSON.stringify({body,signature:crypto.sign(null,Buffer.from(body),key.privateKey).toString('base64')}));};
 issue();
 return {dir,company,resultKey,issue,policy};
}
module.exports={build,ledger,program};

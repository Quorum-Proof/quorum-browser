'use strict';
// Compares two page readings in two ways.
// 1. Literal lines: which lines of text appear on only one side.
// 2. Business values: money, dates, quantities and document numbers, matched by
//    row and column name. $1,234.50 equals 1234.50. It does not equal 1234.03,
//    a missing row, or a panel that could not be read.
// A value that cannot be matched is reported. It is never dropped.
const {LIMIT,clean,gaps}=require('./extract.cjs');

function literal(left,right){
 const lines=t=>t.slice(0,LIMIT).split(/[\r\n]+/).map(x=>x.trim().replace(/\s+/gu,' ')).filter(Boolean);
 const a=lines(left),b=lines(right);
 function extra(s,t){
  const m=new Map();for(const v of t)m.set(v,1+(m.get(v)||0));
  return s.filter(v=>{if(!m.get(v))return true;m.set(v,m.get(v)-1);return false;});
 }
 const gone=extra(a,b),added=extra(b,a);
 return {same:a.length===b.length&&a.every((x,i)=>x===b[i]),added:added.length,removed:gone.length,right:added.slice(0,30).map(x=>x.slice(0,320)),left:gone.slice(0,30).map(x=>x.slice(0,320)),limited:left.length>=LIMIT||right.length>=LIMIT};
}

// ---- One value ------------------------------------------------------------
const PLACES=10; // Decimal places kept exactly, in BigInt. No floating point.
const CURRENCY={'$':'USD','US$':'USD','C$':'CAD','CA$':'CAD','A$':'AUD','AU$':'AUD','NZ$':'NZD','HK$':'HKD','S$':'SGD','R$':'BRL','€':'EUR','£':'GBP','¥':'JPY','₹':'INR'};
for(const c of ['USD','CAD','AUD','NZD','HKD','SGD','BRL','EUR','GBP','JPY','INR','CNY','MXN','CHF','SEK','NOK','DKK','PLN','CZK','ZAR','KRW'])CURRENCY[c]=c;
const UNIT={};
for(const [k,list] of Object.entries({EA:'EA EACH PC PCS PCE',CS:'CS CASE CASES',BX:'BX BOX BOXES',PK:'PK PACK PKG',DZ:'DZ DOZ DOZEN',PL:'PL PAL PLT PALLET',RL:'RL ROLL ROLLS',ST:'SET SETS',KG:'KG KGS',G:'G GR',LB:'LB LBS',OZ:'OZ',T:'TON TONS',L:'L LTR',GAL:'GAL',M:'M MTR',FT:'FT',IN:'IN',HR:'H HR HRS'}))for(const u of list.split(' '))UNIT[u]=k;
const MONTH={jan:1,feb:2,mar:3,apr:4,may:5,jun:6,jul:7,aug:8,sep:9,oct:10,nov:11,dec:12};
// 1.234,50 can only be European and 1,234.50 can only be US. 1.250 could be either.
const ONLY_EU=/^\d{1,3}(?:\.\d{3})+,\d+$|^\d{1,3}(?:\.\d{3}){2,}$|^\d+,(?:\d{1,2}|\d{4,})$/;
const ONLY_US=/^\d{1,3}(?:,\d{3})+\.\d+$|^\d{1,3}(?:,\d{3}){2,}$|^\d*\.(?:\d{1,2}|\d{4,})$/;
const US=/^(?:\d{1,3}(?:,\d{3})+|\d+)?(?:\.\d+)?$/,EU=/^(?:\d{1,3}(?:\.\d{3})+|\d+)(?:,\d+)?$/;
function decimal(s,style){
 const eu=ONLY_EU.test(s)||style==='eu'&&!ONLY_US.test(s)&&EU.test(s);
 if(!(eu?EU:US).test(s)||!/\d/.test(s))return null;
 const [int,frac='']=eu?s.replace(/\./g,'').split(','):s.replace(/,/g,'').split('.');
 return frac.length>PLACES||int.length>30?null:BigInt((int||'0')+frac.padEnd(PLACES,'0'));
}
function show(v,places=2){
 const digits=(v<0n?-v:v).toString().padStart(PLACES+1,'0'),frac=digits.slice(-PLACES).replace(/0+$/,'');
 return (v<0n?'-':'')+digits.slice(0,-PLACES).replace(/\B(?=(\d{3})+$)/g,',')+(frac||places?'.'+frac.padEnd(places,'0'):'');
}
// $1,234.50  1234.50  (250.00)  250.00-  250.00 CR  USD 1,234.50  12 EA  8.25%
function amount(text,style){
 let s=text.replace(/[\u2212\u2013]/g,'-').trim(),minus=0,cur='',weak=false,unit='',m;
 const signs=()=>{
  if((m=/^\((.*)\)$/.exec(s))){minus++;s=m[1].trim();}
  if((m=/^([+-])\s*(.+)$/.exec(s))){if(m[1]==='-')minus++;s=m[2];}
  if((m=/^(.*\d)\s*([+-])$/.exec(s))){if(m[2]==='-')minus++;s=m[1];}
 };
 if((m=/^(.*\d\)?)\s*(CR|DR)$/i.exec(s))){if(/cr/i.test(m[2]))minus++;s=m[1];}
 signs();
 if((m=/^((?:US|CA|C|AU|A|NZ|HK|S|R)?\$|[€£¥₹]|[A-Z]{3}(?=[\s\d(+-]))\s*(.+)$/i.exec(s))){
  cur=CURRENCY[m[1].toUpperCase()];if(!cur)return null;weak=m[1]==='$';s=m[2];
 }else if((m=/^(.*\d\)?)\s*([$€£¥₹]|[A-Z]{3})$/i.exec(s))&&CURRENCY[m[2].toUpperCase()]){cur=CURRENCY[m[2].toUpperCase()];weak=m[2]==='$';s=m[1];}
 signs();
 if((m=/^(.*\d)\s*%$/.exec(s))){unit='%';s=m[1];}
 else if((m=/^(.*\d)\s*([A-Z]{1,6})\.?$/i.exec(s))&&UNIT[m[2].toUpperCase()]){unit=UNIT[m[2].toUpperCase()];s=m[1];}
 const v=decimal(s.replace(/(?<=\d)['\u2019\u202f ](?=\d{3}(?!\d))/g,''),style);
 if(v===null||minus>1)return null;
 return {v:minus?-v:v,cur,weak,unit,money:!!cur||/[.,]\d{2}$/.test(s)};
}
function date(text,order){
 let s=text.replace(/^(?:mon|tue|wed|thu|fri|sat|sun)[a-z]*\.?,?\s+/i,''),time='',m,y,mo,d;
 if((m=/^(.*\d)(?:T|,?\s+)(\d{1,2}):(\d{2})(?::(\d{2}))?(?:\.\d+)?\s*([AP]M)?(?:\s*(?:Z|UTC|[+-]\d{2}:?\d{2}|[A-Z]{2,4}))?$/i.exec(s))){
  const h=Number(m[2])%(m[5]?12:24)+(/p/i.test(m[5]||'')?12:0);time=String(h).padStart(2,'0')+':'+m[3];s=m[1];
 }
 if((m=/^(\d{4})[-/.](\d{1,2})[-/.](\d{1,2})$/.exec(s)))[,y,mo,d]=m;
 // Dates written with dots are day first everywhere they are used.
 else if((m=/^(\d{1,2})([/.-])(\d{1,2})\2(\d{4}|\d{2})$/.exec(s))){[mo,d]=m[2]==='.'||order==='DMY'?[m[3],m[1]]:[m[1],m[3]];y=m[4];}
 else if((m=/^(\d{1,2})[ -]?([a-z]{3,9})\.?[ ,-]*(\d{4}|\d{2})$/i.exec(s))){d=m[1];mo=MONTH[m[2].slice(0,3).toLowerCase()];y=m[3];}
 else if((m=/^([a-z]{3,9})\.? ?(\d{1,2}),? (\d{4})$/i.exec(s))){mo=MONTH[m[1].slice(0,3).toLowerCase()];d=m[2];y=m[3];}
 if(!mo)return null;
 y=Number(y)+(y.length===2?(Number(y)<70?2000:1900):0);
 const t=new Date(Date.UTC(y,mo-1,d));
 if(y<1900||y>2200||t.getUTCMonth()!==mo-1||t.getUTCDate()!==Number(d))return null;
 return {v:t.toISOString().slice(0,10),time:time==='00:00'?'':time};
}
// INV-0010422, INV10422 and inv 10422 are one document. CM-10422 is another.
const ident=text=>/\d/.test(text)&&/^[\x20-\x7e]+$/.test(text)?text.toUpperCase().match(/[A-Z]+|\d+/g).map(x=>/\d/.test(x)?x.replace(/^0+(?=\d)/,''):x).join('|'):'';
const core=v=>v.replace(/^[A-Z]+\|/,'');
const WORD={y:'yes',yes:'yes',true:'yes',n:'no',no:'no',false:'no'};
const plain=text=>{const s=text.normalize('NFKC').toLowerCase().replace(/[^\p{L}\p{N}]+/gu,'');return WORD[s]||s||text;};
const KEYS=['doc','account','item','customer','vendor'];
function read(raw,ctx,role=''){
 const text=String(raw??'').replace(/\s+/gu,' ').trim();
 if(!text||/^(?:[-\u2013\u2014]{1,3}|n\/a)$/i.test(text))return {t:'blank',v:'',text};
 if(KEYS.includes(role)||role==='line'){const v=ident(text);return v?{t:'id',v,text}:{t:'text',v:plain(text),text};}
 const d=date(text,ctx.order);if(d)return {t:'date',...d,text};
 const a=amount(text,ctx.style);if(a)return {t:'num',...a,text};
 const v=/^[a-z]{1,8}[-_ #/]?\d[\w\-/.]*$/i.test(text)&&ident(text);
 return v?{t:'id',v,text}:{t:'text',v:plain(text),text};
}
// Empty when the two values agree. Otherwise, the kind of difference.
function differs(a,b){
 if(a.t==='blank'||b.t==='blank'){const o=a.t==='blank'?b:a;return o.t==='blank'||o.t==='num'&&o.v===0n?'':'missing-value';}
 if(a.t==='num'&&b.t==='num'){
  if(a.v!==b.v)return a.v===-b.v?'sign-flip':'value';
  return a.unit&&b.unit&&a.unit!==b.unit?'unit':a.cur&&b.cur&&a.cur!==b.cur?'currency':'';
 }
 return a.t===b.t&&a.v===b.v&&(a.t!=='date'||!a.time||!b.time||a.time===b.time)?'':'value';
}
// How this page writes dates and numbers, judged from its own unambiguous ones.
function habits(text,order){
 let dmy=0,mdy=0,eu=0,us=0;
 for(const m of text.matchAll(/(?<![\d./-])(\d{1,2})([/-])(\d{1,2})\2(?:\d{4}|\d{2})(?![\d./-])/g)){if(m[1]>12&&m[3]<=12)dmy++;else if(m[3]>12&&m[1]<=12)mdy++;}
 for(const [s] of text.matchAll(/(?<![\w.,])\d[\d.,]*\d(?!\w)/g)){if(ONLY_EU.test(s))eu++;else if(ONLY_US.test(s))us++;}
 return {order:dmy&&!mdy?'DMY':order==='DMY'&&!mdy?'DMY':'MDY',style:eu&&!us?'eu':'us'};
}

// ---- One page -------------------------------------------------------------
const NAMES=new Map();
for(const [k,list] of Object.entries({
 doc:'document,doc,document no,document number,doc no,doc number,invoice,invoice no,invoice number,order,order no,order number,sales order,purchase order,po,po no,po number,so number,journal,journal entry,entry,entry no,voucher,voucher no,reference,reference no,ref',
 account:'account,acct,acct no,account no,account number,account code,gl account,g l account,gl,ledger account,main account',
 item:'item,item no,item number,sku,material,part,part no,part number,product',
 customer:'customer,customer id,customer no,customer number,cust,cust id,cust no,sold to,bill to',
 vendor:'vendor,vendor id,vendor no,vendor number,supplier,supplier no',
 line:'line,ln,line no,line number,pos,position,item line',
 date:'date,document date,doc date,invoice date,inv date,order date,entry date',
 due:'due,due date,due on,net due date',
 amount:'amount,amt,open amount,balance,open balance,net amount,total,total amount,value,line amount,extended,extended amount,open item',
 qty:'qty,quantity,units,qty ordered,ordered,qty on hand,on hand',
 price:'price,unit price,unit cost,cost,rate',
 uom:'uom,unit,um,unit of measure',currency:'currency,cur,curr,ccy',debit:'debit,dr,debit amount',credit:'credit,cr,credit amount',
 status:'status,state',terms:'terms,payment terms',type:'type,doc type,document type',name:'name,description,account name,text',
 'open total':'open balance,open ar,open ar balance,open receivables,receivables,ar balance,outstanding balance,balance due,total open',
 'invoice total':'invoice total,total,grand total,total amount,document total,total due',
 'order count':'orders,open orders,order count,number of orders','last entry':'last entry,last posted entry,last journal,last posted journal'
}))for(const name of list.split(','))NAMES.set(name,[...(NAMES.get(name)||[]),k]);
const title=s=>s.toLowerCase().replace(/\([^)]*\)/g,' ').replace(/[^\p{L}\p{N}]+/gu,' ').trim();
// Clocks, sessions and page counters change on every load. They are listed, not compared.
const CLOCK=/\b(?:last (?:refreshed|updated|login|sign in)|refreshed|generated|printed|session|signed in|logged in|copyright|version|build|release|page|pages|showing|displaying|local time|current time|system time)\b/;
const TIME=String.raw`\d{1,2}:\d{2}(?::\d{2})?(?:\s?[AP]M)?`;
const TOKEN=new RegExp(String.raw`(?<![\w.,/:-])(?:\(?-?(?:(?:US|CA|C|A)?\$|[€£¥₹])\s?\(?-?\d[\d,.]*\d?\)?-?|(?:\d{4}-\d{2}-\d{2}|\d{1,2}([/.])\d{1,2}\1(?:\d{4}|\d{2})|\d{1,2}-[A-Za-z]{3}-(?:\d{4}|\d{2}))(?:(?:T|,?\s)${TIME})?|${TIME}|[A-Z]{1,6}-?\d{2,14}|-?\d[\d,.]*\d|\d)(?![\w])`,'g');
const DOC=/^(?:INV|CM|DM|SO|PO|ORD|JE|BILL|AR|AP|GR|DN|SI|PI|PV|RV)\|\d/;
function parse(sample,ctx){
 const tables=[],rows=[],fields=new Map(),written=new Map(),loose=[],skipped=[];
 const known=new Set(sample.head||[]),all=sample.text.split('\n').map(l=>l.includes('\t')||!l.includes(' | ')?l:l.split(' | ').join('\t'));
 const split=i=>all[i]?.includes('\t')?all[i].split('\t').map(s=>s.trim()):null;
 function field(label,value,name=title(label)){
  if(!name){loose.push(value);return;}
  if(CLOCK.test(name)){skipped.push(name);return;}
  if(!fields.has(name)){fields.set(name,[]);written.set(name,label.replace(/[\s:*]+$/,'').trim());}
  fields.get(name).push(value);
 }
 const typed=v=>v.t!=='text'&&v.t!=='blank';
 // A header row is marked as one, or it opens a block, uses at least one name we
 // know, and sits above rows of the same width that hold values.
 function header(i,cells){
  if(known.has(i))return true;
  const next=split(i+1);
  if(next?.length!==cells.length||split(i-1)?.length===cells.length)return false;
  if(cells.length<3&&!typed(read(next[0],ctx,'doc')))return false;
  return cells.every(c=>!c||read(c,ctx).t==='text')&&cells.some(c=>NAMES.has(title(c)))&&next.some(c=>typed(read(c,ctx)));
 }
 let table=null,label='',last=null;
 all.forEach((line,i)=>{
  const cells=split(i);
  if(!cells){
   const s=line.trim();if(!s)return;
   const pair=/^([^:]{1,60}?)\s*:\s+(\S.*)$|^([^:\d]{1,60}?)\s*:(\S.*)$/.exec(s),whole=read(s,ctx);
   if(pair&&!typed(whole)&&/\p{L}/u.test(pair[1]||pair[3])&&(pair[2]||pair[4]).length<=80&&!/\S:\s/.test(pair[2]||pair[4])){field(pair[1]||pair[3],read(pair[2]||pair[4],ctx));return;}
   if(typed(whole)){field(label,whole);if(whole.t==='id'&&(DOC.test(whole.v)||!DOC.test(ident(label))))label=s;return;}
   const found=[...s.matchAll(TOKEN)];
   if(!found.length){label=s.length<=60?s:'';return;}
   let owner='';
   found.forEach((m,n)=>{
    const from=n?found[n-1].index+found[n-1][0].length:0,next=found[n+1]?.index??s.length;
    const before=s.slice(from,m.index),after=s.slice(m.index+m[0].length,next);
    owner=title(before)?before:owner||(title(after)?after:label);
    field(owner,read(m[0].replace(/[.,]$/,''),ctx));
   });
   return;
  }
  if(header(i,cells)){
   const cols=cells.map(c=>({name:title(c),label:c,means:NAMES.get(title(c))||NAMES.get(title(c).replace(/ (?:usd|eur|gbp|cad)$/,''))||[],cur:CURRENCY[(/\b(USD|CAD|EUR|GBP|AUD)\b|[€£]/.exec(c)||[''])[0]]||''}));
   table={id:tables.length,cols,width:cells.length};tables.push(table);last=null;return;
  }
  const named=table?.cols&&table.width===cells.length;
  if(!named&&(!table||table.cols||table.width!==cells.length)){table={id:tables.length,cols:null,width:cells.length};tables.push(table);last=null;}
  const col=(...k)=>named?table.cols.findIndex(c=>k.some(x=>c.means.includes(x))):-1;
  const keyAt=named?KEYS.map(k=>col(k)).find(j=>j>=0)??-1:-1;
  const role=j=>named?j===keyAt?table.cols[j].means.find(k=>KEYS.includes(k)):['line',...KEYS].find(k=>table.cols[j].means.includes(k))||'':'';
  const vals=cells.map((c,j)=>read(c,ctx,role(j)));
  const first=cells.findIndex(Boolean);
  if(first<0)return;
  // Total lines are matched by the name of the column they add up.
  if(/^(?:grand |sub ?|report |net )?totals?\b|^sum\b/i.test(cells[first])){
   vals.forEach((v,j)=>{
    if(j<=first||v.t!=='num')return;
    const c=named?table.cols[j]:{means:[],name:'column '+(j+1),label:'Column '+(j+1)};
    field(cells[first]+', '+c.label,v,title(cells[first])+' '+(c.means[0]||c.name));
   });return;
  }
  // Label and value pairs laid out as a table without a header.
  if(!named&&cells.length%2===0&&cells.length<=12&&vals.every((v,j)=>j%2||v.t==='text')){
   cells.forEach((c,j)=>{if(j%2===0)field(c,vals[j+1]);});return;
  }
  const cur=col('currency'),uom=col('uom');
  if(cur>=0||uom>=0||named)vals.forEach((v,j)=>{
   if(v.t!=='num')return;
   if(!v.cur&&(v.money||table.cols[j].means.some(k=>/amount|price|debit|credit/.test(k))))v.cur=cur>=0?CURRENCY[cells[cur].toUpperCase()]||'':table.cols[j].cur;
   if(!v.unit&&uom>=0&&table.cols[j].means.includes('qty'))v.unit=UNIT[cells[uom].toUpperCase()]||'';
  });
  let at=keyAt>=0?keyAt:vals.findIndex(v=>v.t==='id');if(at<0)at=first;
  let key=keyAt>=0||vals[at].t==='id'?vals[at].v||'':ident(cells[at])||vals[at].v,name=cells[at];
  // Reports often print a document number once and leave it blank on the lines below.
  if(!key&&last){key=last.key;name=last.name;}
  if(typeof key!=='string'||!key)key=plain(cells[first]);
  last={kind:keyAt>=0?role(keyAt):DOC.test(key)?'doc':'row',key,name:name||cells[first],vals,at,table,n:rows.length};
  rows.push(last);
 });
 return {tables,rows,fields,written,loose,skipped};
}

// ---- Two pages ------------------------------------------------------------
// Pair up names that are equal, then names that mean the same thing when each
// side has exactly one candidate. Anything else stays unmatched and is reported.
function pairNames(left,right){
 const pairs=[],a=new Set(left.keys()),b=new Set(right.keys());
 for(const i of [...a]){const j=[...b].find(j=>right[j].name&&right[j].name===left[i].name);if(j!==undefined){pairs.push([i,j]);a.delete(i);b.delete(j);}}
 for(const i of [...a]){
  const share=(x,y)=>x.means.some(k=>y.means.includes(k)),js=[...b].filter(j=>share(left[i],right[j]));
  if(js.length===1&&[...a].filter(k=>share(left[k],right[js[0]])).length===1){pairs.push([i,js[0]]);a.delete(i);b.delete(js[0]);}
 }
 return {pairs,left:[...a],right:[...b]};
}
function days(a,b){const n=Math.round((Date.parse(b)-Date.parse(a))/864e5);return n?Math.abs(n)+(Math.abs(n)===1?' day ':' days ')+(n>0?'later':'earlier'):'Time changed';}
function explain(kind,a,b){
 if(kind==='missing-value')return a.t==='blank'?'Blank on the left':'Blank on the right';
 if(kind==='sign-flip')return 'Sign reversed';
 if(kind==='unit')return 'Same number, different unit';
 if(kind==='currency')return 'Same number, different currency';
 if(a.t==='num'&&b.t==='num')return 'Off by '+show(b.v-a.v,a.money||b.money?2:0);
 return a.t==='date'&&b.t==='date'?days(a.v,b.v):'Changed';
}
function typed(left,right,opts={}){
 const cl=habits(left.text,opts.order),cr=habits(right.text,opts.order),L=parse(left,cl),R=parse(right,cr);
 const out=[],notes=[],values=[],columns=new Map(),maps=new Map(),touched=new Set(),only={left:new Set(),right:new Set()},unpaired=new Set();
 const compared={rows:0,cells:0,fields:0};
 const say=(kind,key,field,a,b,what,at=1e9)=>out.push({kind,key,field,left:a?.text??'',right:b?.text??'',what:what||explain(kind,a,b),at});
 const holds=(P,t,j)=>P.rows.some(r=>r.table===t&&r.vals[j]?.t==='num');
 function columnsOf(a,b){
  const id=a.table.id+':'+b.table.id;
  if(maps.has(id))return maps.get(id);
  const bare=t=>t.cols||Array.from({length:t.width},(_,j)=>({name:'column '+(j+1),label:'Column '+(j+1),means:[]}));
  let m;
  if(a.table.cols&&b.table.cols)m=pairNames(a.table.cols,b.table.cols);
  else if(a.table.width===b.table.width)m={pairs:bare(a.table).map((_,j)=>[j,j]),left:[],right:[]};
  else m={pairs:[],left:[...bare(a.table).keys()],right:[...bare(b.table).keys()]};
  const name=(t,j)=>bare(t)[j].label||'Column '+(j+1);
  // A currency or unit column is compared as part of the numbers beside it.
  const folded=(t,j,P,other)=>['currency','uom'].some((k,n)=>t.cols?.[j].means.includes(k)&&P.rows.some(r=>r.table===other&&r.vals.some(v=>v.t==='num'&&(n?v.unit:v.cur))));
  for(const j of m.left)if(j!==a.at&&!folded(a.table,j,R,b.table))only.left.add(name(a.table,j));
  for(const j of m.right)if(j!==b.at&&!folded(b.table,j,L,a.table))only.right.add(name(b.table,j));
  const nl=m.left.filter(j=>j!==a.at&&holds(L,a.table,j)),nr=m.right.filter(j=>j!==b.at&&holds(R,b.table,j));
  if(nl.length&&nr.length)unpaired.add('No match for '+nl.map(j=>name(a.table,j)).join(', ')+' on the left and '+nr.map(j=>name(b.table,j)).join(', ')+' on the right.');
  m.cells=m.pairs.map(([i,j])=>[i,j,a.table.cols?name(a.table,i):name(b.table,j),id+':'+i+':'+j]);
  maps.set(id,m);return m;
 }
 const cells=(a,b)=>columnsOf(a,b).cells.filter(([i,j])=>!(i===a.at&&j===b.at));
 const wrong=(a,b)=>cells(a,b).reduce((n,[i,j])=>n+(differs(a.vals[i],b.vals[j])?1:0),0);
 // Rows under one key: equal rows first, then the closest ones.
 function settle(as,bs){
  const free=new Set(bs),rest=[];
  for(const a of as){const b=[...free].find(b=>!wrong(a,b));if(b){free.delete(b);pair(a,b);}else rest.push(a);}
  for(const a of rest){
   let best=null,score=Infinity;
   for(const b of free){const n=wrong(a,b);if(n<score){best=b;score=n;}}
   if(best){free.delete(best);pair(a,best);}else say('missing-row',a.name,'',null,null,'Only on the left',a.n);
  }
  for(const b of free){
   const twin=bs.some(x=>x!==b&&!free.has(x)&&x.table===b.table&&x.vals.every((v,j)=>!differs(v,b.vals[j])));
   say(twin?'duplicate-row':'extra-row',b.name,'',null,null,twin?'Listed '+bs.length+' times on the right, '+as.length+' on the left':'Only on the right',b.n);
  }
 }
 function pair(a,b){
  compared.rows++;touched.add(a.table).add(b.table);
  for(const [i,j,name,id] of cells(a,b)){
   const x=a.vals[i],y=b.vals[j],kind=differs(x,y);
   compared.cells++;
   if(!columns.has(id))columns.set(id,[]);
   columns.get(id).push({kind,key:a.name,name,x,y,at:a.n});
   if(opts.values)values.push({key:a.name,field:name,left:x,right:y});
  }
 }
 const group=rows=>{const m=new Map();for(const r of rows){const k=r.kind+'\n'+r.key;if(!m.has(k))m.set(k,[]);m.get(k).push(r);}return m;};
 const A=group(L.rows),B=group(R.rows),join=(k,q)=>{settle(A.get(k),B.get(q));A.delete(k);B.delete(q);};
 for(const k of [...A.keys()])if(B.has(k))join(k,k);
 // A side without column names still matches on the key alone.
 for(const k of [...A.keys()]){const key=k.split('\n')[1],q=[...B.keys()].filter(x=>x.split('\n')[1]===key&&(x.startsWith('row\n')||k.startsWith('row\n')));if(q.length===1)join(k,q[0]);}
 // 10422 on one side and INV-10422 on the other, when only one row could be meant.
 let bare=0;
 for(const k of [...A.keys()]){
  const [kind,key]=k.split('\n'),fits=(x,y)=>x!==y&&core(x)===core(y)&&(core(x)===x||core(y)===y);
  const q=[...B.keys()].filter(x=>x.startsWith(kind+'\n')&&fits(key,x.split('\n')[1]));
  if(q.length===1&&[...A.keys()].filter(x=>x.startsWith(kind+'\n')&&fits(x.split('\n')[1],q[0].split('\n')[1])).length===1){bare++;join(k,q[0]);}
 }
 if(bare)notes.push('Document numbers matched without their prefix on '+bare+(bare===1?' row.':' rows.'));
 // Rows with no partner. A whole table with no partner is reported once. When the other
 // page was not read in full, the rows may be there, so they are listed as not checked.
 for(const [groups,side,other,kind] of [[A,'left','right','missing'],[B,'right','left','extra']]){
  const byTable=new Map();
  for(const r of [...groups.values()].flat())byTable.set(r.table,[...(byTable.get(r.table)||[]),r]);
  for(const [t,rows] of byTable){
   const names=(t.cols||[]).map(c=>c.label).filter(Boolean).slice(0,6).join(', '),size=rows.length+(rows.length===1?' row':' rows')+(names?' ('+names+')':'');
   if(opts.short?.[other]||!touched.has(t)&&opts.unread?.[other])unpaired.add(size+' only on the '+side+' page. The '+other+' page was not read in full, so they may be there.');
   else if(touched.has(t)||rows.length===1)for(const r of rows)say(kind+'-row',r.name,'',null,null,'Only on the '+side,r.n);
   else say(kind+'-table',size,'',null,null,'Only on the '+side,rows[0].n);
  }
 }

 // A difference that is the same for a whole column is a way of writing, not an error.
 for(const list of columns.values()){
  const both=list.filter(c=>c.x.t!=='blank'&&c.y.t!=='blank'),bad=list.filter(c=>c.kind);
  const bareId=c=>/^\d/.test(core(ident(c.x.text)||'x'))&&core(ident(c.x.text))===core(ident(c.y.text)||'y')&&(/^\d/.test(ident(c.x.text))!==/^\d/.test(ident(c.y.text)));
  const id=both.length>1&&both.every(c=>c.x.t!=='date'&&bareId(c)),dollar=c=>c.kind==='currency'&&(c.x.weak||c.y.weak);
  const other=new Set(both.map(c=>c.x.weak?c.y.cur:c.y.weak?c.x.cur:''));
  const oneDollar=both.length>1&&both.every(dollar)&&other.size===1;
  if(id)notes.push(list[0].name+' is written with a prefix on one side only.');
  if(oneDollar)notes.push('$ read as '+[...other][0]+' in '+list[0].name+'.');
  for(const c of bad)if(!(id&&c.kind==='value')&&!(oneDollar&&c.kind==='currency'))say(c.kind,c.key,c.name,c.x,c.y,'',c.at);
 }

 // Labelled values.
 const labels=P=>[...P.fields.keys()].map(name=>({name,means:NAMES.get(name)||NAMES.get(name.replace(/^total /,''))?.map(k=>'total '+k)||[]}));
 const fl=labels(L),fr=labels(R),f=pairNames(fl,fr);
 for(const [i,j] of f.pairs){
  const as=[...L.fields.get(fl[i].name)],bs=[...R.fields.get(fr[j].name)],name=L.written.get(fl[i].name);
  compared.fields+=Math.max(as.length,bs.length);
  if(opts.values&&as.length===1&&bs.length===1)values.push({key:'',field:name,left:as[0],right:bs[0]});
  const rest=as.filter(a=>{const n=bs.findIndex(b=>!differs(a,b));if(n<0)return true;bs.splice(n,1);return false;});
  rest.forEach((a,n)=>{const b=bs[n],kind=b?differs(a,b):'';b?say(kind,'',name,a,b):say('missing-value','',name,a,null,'Only on the left');});
  bs.slice(rest.length).forEach(b=>say('missing-value','',name,null,b,'Only on the right'));
 }
 const alone=(P,names,idx)=>idx.map(i=>names[i].name).filter(n=>P.fields.get(n).some(v=>v.t==='num'||v.t==='date'||v.t==='id')).map(n=>P.written.get(n));
 const al=alone(L,fl,f.left),ar=alone(R,fr,f.right);
 for(const n of al)only.left.add(n);for(const n of ar)only.right.add(n);
 if(al.length&&ar.length)unpaired.add('No match for '+al.slice(0,6).join(', ')+' on the left and '+ar.slice(0,6).join(', ')+' on the right.');
 const spare=[...R.loose],lost=L.loose.filter(a=>{const n=spare.findIndex(b=>!differs(a,b));if(n<0)return true;spare.splice(n,1);return false;});
 if(lost.length+spare.length)unpaired.add((lost.length+spare.length)+' values had no label to match them by.');

 if(cl.order!==cr.order)notes.push('Dates read day first on the '+(cl.order==='DMY'?'left':'right')+' page.');
 const clocks=new Set([...L.skipped,...R.skipped]);
 if(clocks.size)notes.push('Not compared, they change on every load: '+[...clocks].slice(0,6).join(', ')+'.');
 // In the order a person meets them, going down the page. Labelled values come last.
 const listed=out.sort((a,b)=>a.at-b.at).slice(0,200).map(({at,...d})=>d);
 return {discrepancies:listed,count:out.length,compared,unpaired:[...unpaired],only:{left:[...only.left].slice(0,30),right:[...only.right].slice(0,30)},notes,...(opts.values?{values}:{})};
}

// left and right are page readings, or plain strings from older callers.
function compare(left,right,opts={}){
 const [a,b]=[left,right].map(x=>typeof x==='string'?{...clean({text:x}),limited:x.length>=LIMIT}:clean(x));
 const result=literal(a.text,b.text);
 result.limited=result.limited||a.limited||b.limited;
 result.warnings=[...gaps(a).map(s=>'Left page. '+s),...gaps(b).map(s=>'Right page. '+s)];
 const areas=a.drawnAreas+b.drawnAreas;
 const short=s=>s.partialGrids>0||s.limited||s.loadingFrames>0;
 result.typed=typed(a,b,{...opts,unread:{left:gaps(a).length>0,right:gaps(b).length>0},short:{left:short(a),right:short(b)}});
 if(areas)result.typed.notes.push(areas+(areas===1?' drawing is':' drawings are')+' on these pages. Text inside a drawing is not read.');
 const t=result.typed,nothing=!t.compared.cells&&!t.compared.fields;
 if(nothing&&!t.count)t.unpaired.push('No amounts, dates or document numbers were found on both pages.');
 // Three answers. "match" needs values that were compared and nothing left unread.
 result.verdict=t.count?'different':result.warnings.length||t.unpaired.length||nothing?'incomplete':'match';
 return result;
}
module.exports={compare,habits,read,show};

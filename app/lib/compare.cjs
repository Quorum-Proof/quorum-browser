'use strict';
// Compares two page readings in two ways.
// 1. Literal lines: which lines of text appear on only one side.
// 2. Business values: money, dates, quantities and document numbers, matched by
//    row and column name. $1,234.50 equals 1234.50. It does not equal 1234.03,
//    a missing row, or a panel that could not be read.
// A value that cannot be matched is reported. It is never dropped. A blank cell and a
// zero count as equal, because systems write nothing either way, and a note says so.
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
const CURRENCY={__proto__:null,'$':'USD','US$':'USD','C$':'CAD','CA$':'CAD','A$':'AUD','AU$':'AUD','NZ$':'NZD','HK$':'HKD','S$':'SGD','R$':'BRL','€':'EUR','£':'GBP','¥':'JPY','₹':'INR'};
for(const c of ['USD','CAD','AUD','NZD','HKD','SGD','BRL','EUR','GBP','JPY','INR','CNY','MXN','CHF','SEK','NOK','DKK','PLN','CZK','ZAR','KRW'])CURRENCY[c]=c;
const UNIT={__proto__:null};
for(const [k,list] of Object.entries({EA:'EA EACH PC PCS PCE',CS:'CS CASE CASES',BX:'BX BOX BOXES',PK:'PK PACK PKG',DZ:'DZ DOZ DOZEN',PL:'PL PAL PLT PALLET',RL:'RL ROLL ROLLS',ST:'SET SETS',KG:'KG KGS',G:'G GR',LB:'LB LBS',OZ:'OZ',T:'TON TONS',L:'L LTR',GAL:'GAL',M:'M MTR',FT:'FT',IN:'IN',HR:'H HR HRS'}))for(const u of list.split(' '))UNIT[u]=k;
const MONTH={__proto__:null,jan:1,feb:2,mar:3,apr:4,may:5,jun:6,jul:7,aug:8,sep:9,oct:10,nov:11,dec:12};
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
  // A code we do not know is a currency only in front of something written like money. INV 10422 is not.
  cur=CURRENCY[m[1].toUpperCase()]||(/^[A-Z]{3}$/.test(m[1])&&/\d[.,]\d/.test(m[2])?m[1]:'');if(!cur)return null;weak=m[1]==='$';s=m[2];
 }else if((m=/^(.*\d\)?)\s*([$€£¥₹]|[A-Z]{3})$/i.exec(s))&&CURRENCY[m[2].toUpperCase()]){cur=CURRENCY[m[2].toUpperCase()];weak=m[2]==='$';s=m[1];}
 signs();
 if((m=/^(.*\d)\s*%$/.exec(s))){unit='%';s=m[1];}
 else if((m=/^(.*\d)\s*([A-Z]{1,6})\.?$/i.exec(s))&&(UNIT[m[2].toUpperCase()]||/\d[.,]\d/.test(m[1]))){unit=UNIT[m[2].toUpperCase()]||m[2].toUpperCase();s=m[1];}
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
const WORD={__proto__:null,y:'yes',yes:'yes',true:'yes',n:'no',no:'no',false:'no'};
// Punctuation is a way of writing, except around a number, where it can be the sign or the decimal point.
const around=(m,at,s)=>{
 const before=/\p{N}/u.test(s[at-1]||''),after=/\p{N}/u.test(s[at+m.length]||'');
 if(after&&/(?:^|[\s(])-[^\p{L}\p{N}]*$/u.test(m)&&(at===0||m[0]!=='-'))return '-';
 if(before&&after)return m==='.'||m===','?m:' ';
 if(after&&m.includes('('))return '(';
 if(after&&/(?:^|\s)\.$/.test(m))return '.';
 return before&&/^-(?:\s|$)/.test(m)?'-':'';
};
const plain=text=>{const s=text.normalize('NFKC').replace(/[\u2212\u2013]/g,'-').toLowerCase().replace(/[^\p{L}\p{N}]+/gu,around);return WORD[s]||s||text;};
const KEYS=['doc','account','item','customer','vendor'];
function read(raw,ctx,role=''){
 const text=String(raw??'').replace(/\s+/gu,' ').trim();
 if(!text||/^(?:[-\u2013\u2014]{1,3}|n\/a)$/i.test(text))return {t:'blank',v:'',text};
 if(text.length>120)return {t:'text',v:plain(text),text};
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
const title=s=>s.toLowerCase().replace(/\([^()]*\)/g,' ').replace(/[^\p{L}\p{N}]+/gu,' ').trim();
// Clocks, sessions and page counters change on every load. They are listed, not compared.
const CLOCK=/^(?:(?:last |page )?(?:refreshed|updated|generated|printed|login|sign in)(?: (?:at|on))?|session(?: (?:id|time|timer|timeout|started|expires|length))?|(?:signed|logged) in(?: \w+){0,4}|copyright|(?:app |software |system )?(?:version|build|release)|pages?|(?:showing|displaying)(?: (?:rows?|records?|results?|entries|items?|pages?))?|(?:local|current|system|server) time)$/,JOIN=/^(?:to|of|at|on|by|and|through)$/;
const TIME=String.raw`\d{1,2}:\d{2}(?::\d{2})?(?:\s?[AP]M)?`;
// A number in a sentence, with everything that can make it negative: a minus in any
// form, brackets, a minus behind it, or CR. A colon may come right before a sign, and 100-250 is two numbers.
const SIGN=String.raw`[+\u2212\u2013-]`,NUM=String.raw`\d(?:[\d,.]*\d)?`,COIN=String.raw`(?:(?:US|CA|C|AU|A|NZ|HK|S|R)?\$|[€£¥₹]|(?:${Object.keys(CURRENCY).filter(c=>/^[A-Z]{3}$/.test(c)).join('|')})(?=[\s\d(+\u2212\u2013-]))`;
const SIGNED=String.raw`(?:\(\s?${SIGN}?\s?(?:${COIN}\s?)?${SIGN}?${NUM}(?:\s?(?:%|[€£¥₹]|[A-Z]{3}))?\s?\)|${SIGN}?${COIN}\s?(?:\(${NUM}\)|${SIGN}?${NUM})|${SIGN}?${NUM})(?:${SIGN}(?![\w.(]))?(?:\s?(?:[Cc][Rr]|[Dd][Rr])(?!\w))?`;
const TOKEN=new RegExp(String.raw`(?:(?<![\w.,/-]|[\w]:(?!${SIGN}|\())|(?<=\d[/-])(?=\d))(?:(?:\d{4}-\d{2}-\d{2}|\d{1,2}([/.])\d{1,2}\1(?:\d{4}|\d{2})|\d{1,2}-[A-Za-z]{3}-(?:\d{4}|\d{2}))(?:(?:T|,?\s)${TIME})?|${TIME}|[A-Z]{1,6}-?\d{2,14}|${SIGNED})(?![\w])`,'g');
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
  const next=split(i+1),top=split(i-1)?.length!==cells.length;
  if(next?.length!==cells.length||cells.length<3&&!typed(read(next[0],ctx,'doc')))return false;
  return cells.every(c=>!c||read(c,ctx).t==='text')&&cells[top?'some':'every'](c=>NAMES.has(title(c)))&&next.some(c=>typed(read(c,ctx)));
 }
 let table=null,label='',last=null;
 all.forEach((line,i)=>{
  const cells=split(i);
  if(!cells){
   const s=line.trim();if(!s)return;
   const pair=/^([^:]{1,60}?)\s*:\s+(\S.*)$|^([^:\d]{1,60}?)\s*:(\S.*)$/.exec(s),whole=read(s,ctx);
   if(pair&&!typed(whole)&&/\p{L}/u.test(pair[1]||pair[3])&&(pair[2]||pair[4]).length<=80&&!/\S:\s/.test(pair[2]||pair[4])){field(pair[1]||pair[3],read(pair[2]||pair[4],ctx));return;}
   if(typed(whole)&&!(whole.t==='id'&&/\s/.test(s)&&!DOC.test(whole.v))){field(label,whole);if(whole.t==='id'&&(DOC.test(whole.v)||!DOC.test(ident(label))))label=s;return;}
   const found=[...s.matchAll(TOKEN)];
   if(!found.length){label=s.length<=60?s:'';return;}
   let owner='';
   found.forEach((m,n)=>{
    const from=n?found[n-1].index+found[n-1][0].length:0,next=found[n+1]?.index??s.length;
    const before=s.slice(from,m.index),after=s.slice(m.index+m[0].length,next);
    // 1 to 20 of 340, or a date and its time, is one statement.
    owner=title(before)&&!(owner&&JOIN.test(title(before))&&CLOCK.test(title(owner)))?before:owner||(title(after)?after:label);
    field(owner,read(m[0].replace(/[.,]$/,''),ctx));
   });
   return;
  }
  if(header(i,cells)){
   const cols=cells.map(c=>({name:title(c),label:c,means:NAMES.get(title(c))||NAMES.get(title(c).replace(/ (?:usd|eur|gbp|cad)$/,''))||[],cur:CURRENCY[(/\b(USD|CAD|EUR|GBP|AUD)\b|[€£]/.exec(c)||[''])[0]]||''}));
   table={id:tables.length,cols,width:cells.length,rows:[]};tables.push(table);last=null;return;
  }
  const named=table?.cols&&table.width===cells.length;
  if(!named&&(!table||table.cols||table.width!==cells.length)){table={id:tables.length,cols:null,width:cells.length,rows:[]};tables.push(table);last=null;}
  const col=(...k)=>named?table.cols.findIndex(c=>k.some(x=>c.means.includes(x))):-1;
  const keyAt=named?KEYS.map(k=>col(k)).find(j=>j>=0)??-1:-1;
  const role=j=>named?j===keyAt?table.cols[j].means.find(k=>KEYS.includes(k)):['line',...KEYS].find(k=>table.cols[j].means.includes(k))||'':'';
  const vals=cells.map((c,j)=>read(c,ctx,role(j)));
  const first=cells.findIndex(Boolean);
  if(first<0)return;
  // Total lines are matched by the name of the column they add up.
  // A customer can be called Total Quality Logistics, so a longer name is a total only
  // when nothing but numbers follows it. Whatever else the line holds is compared too.
  if(/^(?:(?:grand |sub ?|report |net )?totals?|sum)(?: (?:for|of|due|amount|balance|open|in|by)\b.*)?\s*:?$/i.test(cells[first])
   ||/^(?:(?:grand |sub ?|report |net )?totals?|sum)\b/i.test(cells[first])&&vals.every((v,j)=>j<=first||v.t==='num'||v.t==='blank')){
   vals.forEach((v,j)=>{
    if(j<=first||v.t==='blank'||v.t==='text'&&(CURRENCY[v.text.toUpperCase()]||UNIT[v.text.toUpperCase()]))return;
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
  rows.push(last);table.rows.push(last);
 });
 return {tables,rows,fields,written,loose,skipped};
}

// ---- Two pages ------------------------------------------------------------
const push=(m,k,v)=>{const l=m.get(k);if(l)l.push(v);else m.set(k,[v]);};
// Pair up names that are equal, then names that mean the same thing when each side has
// exactly one candidate. Anything else stays unmatched and is reported.
function pairNames(left,right){
 const pairs=[],a=new Set(left.keys()),b=new Set(right.keys()),named=new Map(),meant=[new Map(),new Map()];
 for(let j=right.length-1;j>=0;j--)if(right[j].name)push(named,right[j].name,j);
 left.forEach((c,i)=>{const j=c.name?named.get(c.name)?.pop():undefined;if(j!==undefined){pairs.push([i,j]);a.delete(i);b.delete(j);}});
 for(const i of a)for(const k of left[i].means)push(meant[0],k,i);
 for(const j of b)for(const k of right[j].means)push(meant[1],k,j);
 const candidates=(list,side,open)=>new Set(list.flatMap(k=>(meant[side].get(k)||[]).filter(n=>open.has(n))));
 for(const i of [...a]){
  const js=candidates(left[i].means,1,b);if(js.size!==1)continue;
  const [j]=js;if(candidates(right[j].means,0,a).size===1){pairs.push([i,j]);a.delete(i);b.delete(j);}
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
// Long lists first give up everything that is equal as written. What is left is compared
// one by one, up to this many on each side. Beyond that the whole group is reported, so a
// page can make the check vague but never slow, and never quiet.
const MANY=300;
const written=v=>v.t+'\n'+v.v;
function leftOver(as,bs){
 const same=new Map(),used=new Set();
 bs.forEach((b,n)=>push(same,written(b),n));
 let rest=as.filter(a=>{const l=same.get(written(a)),n=l?.findLast(n=>!used.has(n)&&!differs(a,bs[n]));if(n===undefined)return true;used.add(n);if(l.at(-1)===n)l.pop();return false;});
 let open=bs.filter((_,n)=>!used.has(n));
 if(rest.length<=MANY&&open.length<=MANY)rest=rest.filter(a=>{const n=open.findIndex(b=>!differs(a,b));if(n<0)return true;open.splice(n,1);return false;});
 return [rest,open];
}
function typed(left,right,opts={}){
 const cl=habits(left.text,opts.order),cr=habits(right.text,opts.order),L=parse(left,cl),R=parse(right,cr);
 const out=[],notes=[],values=[],columns=new Map(),maps=new Map(),touched=new Set(),only={left:new Set(),right:new Set()},unpaired=new Set();
 const compared={rows:0,cells:0,fields:0};
 let blanks=0;const zero=(x,y)=>{if(x?.t==='blank'&&y?.t==='num'||y?.t==='blank'&&x?.t==='num')if(!differs(x,y))blanks++;};
 const say=(kind,key,field,a,b,what,at=1e9)=>out.push({kind,key,field,left:a?.text??'',right:b?.text??'',what:what||explain(kind,a,b),at});
 const bare=t=>t.cols||Array.from({length:t.width},(_,j)=>({name:'column '+(j+1),label:'Column '+(j+1),means:[]}));
 const holds=(t,j)=>t.rows.some(r=>r.vals[j]?.t==='num');
 function columnsOf(a,b){
  const id=a.table.id+':'+b.table.id;
  if(maps.has(id))return maps.get(id);
  let m;
  if(a.table.cols&&b.table.cols)m=pairNames(a.table.cols,b.table.cols);
  else if(a.table.width===b.table.width)m={pairs:bare(a.table).map((_,j)=>[j,j]),left:[],right:[]};
  else m={pairs:[],left:[...bare(a.table).keys()],right:[...bare(b.table).keys()]};
  const name=(t,j)=>bare(t)[j].label||'Column '+(j+1);
  m.all=m.pairs.map(([i,j])=>[i,j,a.table.cols?name(a.table,i):name(b.table,j),id+':'+i+':'+j]);
  m.by=new Map();m.name=name;maps.set(id,m);return m;
 }
 // Columns that only one of two paired tables has. Said once for each pair of tables.
 const told=new Set();
 function columnGaps(a,b){
  const m=columnsOf(a,b);if(told.has(m))return;told.add(m);
  // A currency or unit column is compared as part of the numbers beside it.
  const folded=(t,j,other)=>['currency','uom'].some((k,n)=>t.cols?.[j].means.includes(k)&&other.rows.some(r=>r.vals.some(v=>v.t==='num'&&(n?v.unit:v.cur))));
  const l=m.left.filter(j=>j!==a.at&&!folded(a.table,j,b.table)),r=m.right.filter(j=>j!==b.at&&!folded(b.table,j,a.table));
  for(const j of l)only.left.add(m.name(a.table,j));for(const j of r)only.right.add(m.name(b.table,j));
  const nl=l.filter(j=>holds(a.table,j)),nr=r.filter(j=>holds(b.table,j));
  if(nl.length&&nr.length)unpaired.add('No match for '+nl.map(j=>m.name(a.table,j)).join(', ')+' on the left and '+nr.map(j=>m.name(b.table,j)).join(', ')+' on the right.');
 }
 // Every shared column but the one the two rows were matched by. Without a key column that differs from row to row.
 const cells=(a,b)=>{
  const m=columnsOf(a,b),at=a.at+':'+b.at;
  if(!m.by.has(at))m.by.set(at,m.all.filter(([i,j])=>!(i===a.at&&j===b.at)));
  return m.by.get(at);
 };
 const wrong=(a,b)=>cells(a,b).reduce((n,[i,j])=>n+(differs(a.vals[i],b.vals[j])?1:0),0);
 // Which table on the right is the same table as one on the left. Equal headers first, in
 // page order. Then the most words in common, then columns that mean the same.
 const partner=new Map(),taken=new Set(),byHead=new Map(),head=t=>t.cols?t.cols.map(c=>c.name).join('\t'):'#'+t.width;
 const marry=(a,b)=>{partner.set(a,b);taken.add(b);};
 for(let n=R.tables.length-1;n>=0;n--)push(byHead,head(R.tables[n]),R.tables[n]);
 for(const a of L.tables){const b=byHead.get(head(a))?.pop();if(b)marry(a,b);}
 const near=[],others=[L.tables.filter(t=>t.cols&&!partner.has(t)),R.tables.filter(t=>t.cols&&!taken.has(t))].map(l=>l.slice(0,100));
 for(const a of others[0])for(const b of others[1]){const m=pairNames(a.cols,b.cols).pairs,same=m.filter(([i,j])=>a.cols[i].name===b.cols[j].name).length;if(m.length)near.push([a,b,same*3+m.length,Math.abs(a.id-b.id)]);}
 for(const [a,b] of near.sort((x,y)=>y[2]-x[2]||x[3]-y[3]))if(!partner.has(a)&&!taken.has(b))marry(a,b);
 // Rows under one key. In the same table first, equal rows before the closest ones. Only
 // what is left over may match a row of another table, and only on a column they share.
 const lost={left:[],right:[]};
 // For a named check: the document, what kind of value it is, and both screens.
 const means=(r,j)=>r?.table.cols?.[j]?.means[0]||'';
 const ask=(r,line,field,x,y)=>{if(opts.values&&field)values.push({key:r.key,line,field,left:x||null,right:y||null});};
 const lineOf=r=>{const j=r.table.cols?.findIndex(c=>c.means.includes('line'))??-1;return j>=0?r.vals[j].v:'';};
 const askAlone=(r,side)=>{if(opts.values)r.vals.forEach((v,j)=>{const field=means(r,j);if(j!==r.at&&field!=='line')ask(r,lineOf(r),field,side==='left'?v:null,side==='left'?null:v);});};
 function settle(as,bs){
  const free=new Set(bs),home=(a,b)=>partner.get(a.table)===b.table,shares=(a,b)=>cells(a,b).length>0;
  let rest=as;
  if(as.length>MANY||bs.length>MANY){
   // A long ledger under one account. Set aside the lines that are equal as written.
   const at=new Map(),sign=(r,side,m)=>m.map(c=>c[side]===r.at?'':written(r.vals[c[side]])).join('\u0001');
   for(const b of bs)push(at,b.table,b);
   for(const [t,l] of at)at.set(t,{first:l[0],rows:l,by:null});
   rest=as.filter(a=>{
    const p=at.get(partner.get(a.table));if(!p)return true;
    const m=columnsOf(a,p.first).all;if(m.length<2)return true;
    if(!p.by){p.by=new Map();for(const b of p.rows)push(p.by,sign(b,1,m),b);}
    const l=p.by.get(sign(a,0,m)),b=l?.at(-1);if(!b||wrong(a,b))return true;
    l.pop();free.delete(b);pair(a,b);return false;
   });
   if(rest.length>MANY||free.size>MANY){
    say('value',as[0].name,'',null,null,rest.length+' lines on the left and '+free.size+' on the right do not match',as[0].n);
    for(const a of rest)askAlone(a,'left');for(const b of free)askAlone(b,'right');return;
   }
  }
  const round=(fits,exact)=>{rest=rest.filter(a=>{
   let best=null,score=Infinity;
   for(const b of free){if(!fits(a,b))continue;const n=wrong(a,b);if(n<score&&(!exact||!n)){best=b;score=n;if(!n)break;}}
   if(!best)return true;
   free.delete(best);pair(a,best);return false;
  });};
  for(const [fits,exact] of [[home,true],[home,false],[shares,true],[shares,false]])if(rest.length&&free.size)round(fits,exact);
  lost.left.push(...rest);
  for(const b of free){
   const twin=bs.some(x=>x!==b&&!free.has(x)&&x.table===b.table&&x.vals.every((v,j)=>!differs(v,b.vals[j])));
   if(twin)askAlone(b,'right');
   if(twin)say('duplicate-row',b.name,'',null,null,'Listed '+bs.length+' times on the right, '+as.length+' on the left',b.n);else lost.right.push(b);
  }
 }
 function pair(a,b){
  compared.rows++;touched.add(a.table).add(b.table);columnGaps(a,b);
  for(const [i,j,name,id] of cells(a,b)){
   const x=a.vals[i],y=b.vals[j],kind=differs(x,y);
   compared.cells++;zero(x,y);
   push(columns,id,{kind,key:a.name,name,x,y,at:a.n});
   const field=means(a,i)||means(b,j);if(field!=='line')ask(a,lineOf(a)||lineOf(b),field,x,y);
  }
 }
 const group=rows=>{const m=new Map();for(const r of rows)push(m,r.kind+'\n'+r.key,r);return m;};
 const A=group(L.rows),B=group(R.rows),join=(k,q)=>{settle(A.get(k),B.get(q));A.delete(k);B.delete(q);};
 const index=(m,f)=>{const x=new Map();for(const k of m.keys()){const [kind,key]=k.split('\n');push(x,f(kind,key),k);}return x;};
 for(const k of [...A.keys()])if(B.has(k))join(k,k);
 // A side without column names still matches on the key alone.
 {const byKey=index(B,(_,key)=>key);
  for(const k of [...A.keys()]){const q=(byKey.get(k.split('\n')[1])||[]).filter(x=>B.has(x)&&(x.startsWith('row\n')||k.startsWith('row\n')));if(q.length===1)join(k,q[0]);}}
 // 10422 on one side and INV-10422 on the other, when only one row could be meant.
 {const digits=(kind,key)=>kind+'\n'+core(key),a=index(A,digits),b=index(B,digits);let n=0;
  for(const [d,ks] of a){const qs=b.get(d);if(ks.length===1&&qs?.length===1&&(ks[0]===d||qs[0]===d)){n++;join(ks[0],qs[0]);}}
  if(n)notes.push('Document numbers matched without their prefix on '+n+(n===1?' row.':' rows.'));}
 // Rows with no partner. A whole table with no partner is reported once. When the other
 // page was not read in full, the rows may be there, so they are listed as not checked.
 for(const [groups,side,other,kind] of [[A,'left','right','missing'],[B,'right','left','extra']]){
  const byTable=new Map();
  for(const l of [...groups.values(),lost[side]])for(const r of l)push(byTable,r.table,r);
  for(const [t,rows] of byTable){
   for(const r of rows)askAlone(r,side);
   const names=(t.cols||[]).map(c=>c.label).filter(Boolean).slice(0,6).join(', '),size=rows.length+(rows.length===1?' row':' rows')+(names?' ('+names+')':'');
   if(opts.short?.[other]||!touched.has(t)&&opts.unread?.[other])unpaired.add(size+' only on the '+side+' page. The '+other+' page was not read in full, so they may be there.');
   else if(touched.has(t)||rows.length===1)for(const r of rows)say(kind+'-row',r.name,'',null,null,'Only on the '+side,r.n);
   else say(kind+'-table',size,'',null,null,'Only on the '+side,rows[0].n);
  }
 }

 // A difference that is the same for a whole column is a way of writing, not an error.
 for(const list of columns.values()){
  const both=list.filter(c=>c.x.t!=='blank'&&c.y.t!=='blank'),bad=list.filter(c=>c.kind);
  const bareId=c=>{const x=ident(c.x.text),y=ident(c.y.text);return !!x&&!!y&&/^\d/.test(core(x))&&core(x)===core(y)&&/^\d/.test(x)!==/^\d/.test(y);};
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
  const as=L.fields.get(fl[i].name),bs=R.fields.get(fr[j].name),name=L.written.get(fl[i].name),[a,b]=leftOver(as,bs);
  compared.fields+=Math.max(as.length,bs.length);
  if(as.length===1&&bs.length===1)zero(as[0],bs[0]);
  if(opts.values&&as.length===1&&bs.length===1)values.push({key:'',line:'',field:/^total /.test(fl[i].name)?fl[i].name:fl[i].means[0]||fr[j].means[0]||'',left:as[0],right:bs[0]});
  // Two panels can both say Total. The same values in another order may belong to the other one.
  if(!a.length&&!b.length&&as.some((x,n)=>differs(x,bs[n])))unpaired.add(name+' appears '+as.length+' times with the same values in another order. Check which one belongs where.');
  a.forEach((x,n)=>{const y=b[n];y?say(differs(x,y),'',name,x,y):say('missing-value','',name,x,null,'Only on the left');});
  b.slice(a.length).forEach(y=>say('missing-value','',name,null,y,'Only on the right'));
 }
 const alone=(P,names,idx)=>idx.map(i=>names[i].name).filter(n=>P.fields.get(n).some(v=>v.t==='num'||v.t==='date'||v.t==='id')).map(n=>P.written.get(n));
 const al=alone(L,fl,f.left),ar=alone(R,fr,f.right);
 for(const n of al)only.left.add(n);for(const n of ar)only.right.add(n);
 if(al.length&&ar.length)unpaired.add('No match for '+al.slice(0,6).join(', ')+' on the left and '+ar.slice(0,6).join(', ')+' on the right.');
 const loose=leftOver(L.loose,R.loose).flat().length;
 if(loose)unpaired.add(loose+' values had no label to match them by.');

 if(blanks)notes.push(blanks+(blanks===1?' value is':' values are')+' blank on one side and zero on the other. They count as equal.');
 if(cl.order!==cr.order)notes.push('Dates read day first on the '+(cl.order==='DMY'?'left':'right')+' page.');
 const clocks=new Set([...L.skipped,...R.skipped]);
 if(clocks.size)notes.push('Not compared, they change on every load: '+[...clocks].slice(0,6).join(', ')+'.');
 // In the order a person meets them, going down the page. Labelled values come last.
 const listed=out.sort((a,b)=>a.at-b.at).slice(0,200).map(({at,...d})=>d);
 return {discrepancies:listed,count:out.length,compared,unpaired:[...unpaired].slice(0,40),only:{left:[...only.left].slice(0,30),right:[...only.right].slice(0,30)},notes:notes.slice(0,40),...(opts.values?{values}:{})};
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

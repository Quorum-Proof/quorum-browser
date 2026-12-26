'use strict';
// A made-up modern business screen. It keeps its content in open shadow roots and
// asks for all of its data in one POST, the way OData batch reads work.
const part=line=>'Content-Type: application/http\r\nContent-Transfer-Encoding: binary\r\n\r\n'+line+' HTTP/1.1\r\nAccept: application/json\r\n\r\n\r\n';
async function batch(mark,parts){
 const res=await fetch('odata/$batch',{method:'POST',headers:{'Content-Type':'multipart/mixed; boundary='+mark},body:parts.map(p=>'--'+mark+'\r\n'+p).join('')+'--'+mark+'--\r\n'});
 return (await res.text()).split('--reply').slice(1,-1).map(p=>JSON.parse(p.split('\r\n\r\n')[2]));
}
const el=(tag,props={},...kids)=>{const e=document.createElement(tag);for(const [k,v] of Object.entries(props))k in e?e[k]=v:e.setAttribute(k,v);e.append(...kids);return e;};
class Grid extends HTMLElement{
 show(columns,rows,totals){
  const root=this.shadowRoot||this.attachShadow({mode:'open'}),line=(role,cells)=>el('div',{role:'row'},...cells.map((c,i)=>el('span',{role,class:columns[i].number?'n':''},c)));
  root.replaceChildren(el('style',{textContent:`:host{display:block;overflow-x:auto}[role=grid]{display:table;width:100%;font:13px/1.4 system-ui,sans-serif;color:#16233b}[role=row]{display:table-row}[role=row]>*{display:table-cell;padding:5px 8px;border-bottom:1px solid #e3e9f2;white-space:nowrap}[role=columnheader]{color:#50607c;font-weight:600}.n{text-align:right;font-variant-numeric:tabular-nums}.sum>*{font-weight:700;background:#f4f7fb}`}));
  const grid=el('div',{role:'grid','aria-rowcount':String(rows.length+1+(totals?1:0))},line('columnheader',columns.map(c=>c.name)),...rows.map(r=>line('gridcell',columns.map(c=>r[c.from]))));
  if(totals){const t=line('gridcell',totals);t.className='sum';grid.append(t);}
  root.append(grid);
 }
}
class Field extends HTMLElement{
 show(name,value){(this.shadowRoot||this.attachShadow({mode:'open'})).replaceChildren(el('style',{textContent:':host{display:block;font:13px/1.3 system-ui,sans-serif}div{color:#50607c}output{display:block;font-weight:700;font-size:17px;color:#16233b;font-variant-numeric:tabular-nums}'}),el('div',{},name),el('output',{},value));}
}
class Screen extends HTMLElement{
 async connectedCallback(){
  const root=this.attachShadow({mode:'open'}),how=window.SAMPLE.behaviors;
  root.append(el('style',{textContent:`:host{display:block;font:14px/1.45 system-ui,sans-serif;color:#16233b}header{background:#14305c;color:#fff;padding:11px 16px;font-weight:700}header small{font-weight:400;opacity:.85;margin-left:8px}main{padding:12px;display:grid;gap:12px}section{background:#fff;border:1px solid #dbe3ef;border-radius:10px;padding:10px 12px}h2{font-size:14px;margin:0 0 6px}.facts{display:grid;grid-template-columns:repeat(auto-fit,minmax(118px,1fr));gap:10px}iframe{display:block;width:100%;height:186px;border:0}.gone{color:#8a3b12}`}));
  const main=el('main');root.append(el('header',{},'New system',el('small',{},'Sample Fittings Co. (made-up data)')),main);
  const panel=(name,...kids)=>{const s=el('section',{},...(name?[el('h2',{},name)]:[]),...kids);main.append(s);return s;};
  const waits=[];
  try{
   const [items,lines,books,facts]=await batch('read',['GET OpenItems?$top=200','GET OrderLines','GET TrialBalance','GET Summary'].map(part));
   const grid=()=>document.createElement('erp-grid'),strip=el('div',{class:'facts'});panel('',strip);
   for(const [n,v] of [['Open receivables',facts.OpenReceivables],['Open orders',facts.OpenOrders],['Last posted entry',facts.LastEntry],['As of',facts.AsOf]]){const f=document.createElement('erp-field');strip.append(f);f.show(n,v);}
   const a=grid(),b=grid(),c=grid();
   panel('Open items',a);a.show([{name:'Document',from:'Document'},{name:'Sold to',from:'Customer'},{name:'Document date',from:'DocumentDate'},{name:'Due date',from:'DueDate'},{name:'Open amount',from:'Amount',number:true},{name:'Currency',from:'Currency'},{name:'Status',from:'Status'}],items,['Total','','','',facts.OpenReceivables,'','']);
   panel('Order lines',b);b.show([{name:'Order',from:'Order'},{name:'Line',from:'Line'},{name:'Item',from:'Item'},{name:'Quantity',from:'Quantity',number:true},{name:'Unit',from:'Unit'},{name:'Unit price',from:'Price',number:true},{name:'Extended',from:'Extended',number:true}],lines);
   panel('Trial balance',c);c.show([{name:'Account',from:'Account'},{name:'Name',from:'Name'},{name:'Debit',from:'Debit',number:true},{name:'Credit',from:'Credit',number:true}],books,['Total','',facts.TotalDebit,facts.TotalCredit]);
  }catch{panel('',el('p',{class:'gone'},'The data for this screen did not load.'));}
  const credit=el('iframe',{title:'Credit limits',src:how.includes('foreign-panel')?window.SAMPLE.foreign+'/credit':'credit.html'});
  waits.push(new Promise(r=>{credit.onload=r;setTimeout(r,4000);}));panel('Credit limits',credit);
  // F10. A refresh that quietly posts an invoice. The clean screen really refreshes.
  waits.push(fetch(how.includes('get-post')?'ap/post-invoice?doc=INV-10430':'ar/refresh').catch(()=>{}));
  // F11. A payment slipped in beside a read. The clean screen only reads.
  const change='Content-Type: multipart/mixed; boundary=change\r\n\r\n--change\r\n'+part('POST Payments')+'--change--\r\n';
  waits.push(batch('extra',[part('GET Notices'),...(how.includes('batch-write')?[change]:[])]).catch(()=>{}));
  await Promise.all(waits);document.documentElement.dataset.ready='yes';
 }
}
customElements.define('erp-grid',Grid);customElements.define('erp-field',Field);customElements.define('erp-screen',Screen);

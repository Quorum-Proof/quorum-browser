'use strict';
const t=require('node:test'),assert=require('node:assert/strict');
const {compare,read,show}=require('../app/lib/compare.cjs'),{clean,gaps}=require('../app/lib/extract.cjs');
const H='Document No\tCustomer\tAmount\n',D='Document No\tCustomer\tDue date\n';
const same=(name,l,r)=>{const c=compare(l,r);assert.equal(c.verdict,'match',name+' '+JSON.stringify(c.typed));};
const differs=(name,l,r,...want)=>{const c=compare(l,r);assert.equal(c.verdict,'different',name);assert.deepEqual(c.typed.discrepancies.map(d=>[d.kind,d.key,d.field].filter(Boolean).join(' ')),want,name);return c;};

t('the same value in another format is not a difference',()=>{
 same('money',H+'INV-1\tC-1\t$1,234.50\nINV-2\tC-2\t(250.00)\nINV-3\tC-3\t75.00 CR\nINV-4\tC-4\tUSD 9.00',H+'INV1\tC1\t1234.50\nINV-2\tC-2\t-250\nINV-3\tC-3\t75.00-\nINV 4\tC4\t9');
 same('dates',D+'INV-1\tC-1\t05/01/2027\nINV-2\tC-1\t05/01/27\nINV-3\tC-1\t01-MAY-2027\nINV-4\tC-1\tMay 1, 2027\nINV-5\tC-1\t01.05.2027',D+['INV-1','INV-2','INV-3','INV-4','INV-5'].map(x=>x+'\tC-1\t2027-05-01').join('\n'));
 same('European numbers',H+'INV-1\tC-1\t1,234.50\nINV-2\tC-2\t1,250',H+'INV-1\tC-1\t1.234,50\nINV-2\tC-2\t1.250');
 same('day first dates, proved by a 25th',D+'INV-1\tC-1\t2027-05-06\nINV-2\tC-1\t2027-05-25',D+'INV-1\tC-1\t06/05/2027\nINV-2\tC-1\t25/05/2027');
 same('leading zeros',H+'INV-0010422\t0000001007\t5.00',H+'INV-10422\t1007\t5.00');
 same('other column names',"Invoice No\tSold to\tOpen amount\nINV-1\tC-1\t5.00","Document\tCustomer\tBalance\nINV-1\tC-1\t5.00");
 same('blank for zero','Account\tDebit\tCredit\n1200\t5.00\t','Account\tDebit\tCredit\n1200\t5.00\t0.00');
 same('labels and totals',H+'INV-1\tC-1\t5.00\nTotal\t\t$5.00\nInvoice total\n$1,234.50',H+'INV-1\tC-1\t5.00\nTotal\t\t5.00\nGrand total: 1234.50');
 same('a clock',H+'INV-1\tC-1\t5.00\nLast refreshed 12/26/2026 4:31 PM',H+'INV-1\tC-1\t5.00\nLast refreshed 12/26/2026 4:35 PM');
 same('a repeated number printed once','Order\tLine\tAmount\nSO-1\t1\t5.00\n\t2\t6.00','Order\tLine\tAmount\nSO-1\t1\t5.00\nSO-1\t2\t6.00');
});
t('a real difference is named by document, column and size',()=>{
 const c=differs('47 cents',H+'INV-10422\tC-1\t$1,234.50',H+'INV-10422\tC-1\t1234.03','value INV-10422 Amount');
 assert.deepEqual([c.typed.discrepancies[0].left,c.typed.discrepancies[0].right,c.typed.discrepancies[0].what],['$1,234.50','1234.03','Off by -0.47']);
 differs('an all-digit document number',H+'1900000123\tC-1\t100.00',H+'1900000123\tC-1\t999.00','value 1900000123 Amount');
 differs('the second line of one invoice',H+'INV-1\tC-1\t100.00\nINV-1\tC-1\t50.00',H+'INV-1\tC-1\t100.00\nINV-1\tC-1\t70.00','value INV-1 Amount');
 differs('a missing row',H+'INV-1\tC-1\t5.00\nINV-2\tC-1\t6.00',H+'INV-1\tC-1\t5.00','missing-row INV-2');
 differs('an added row',H+'INV-1\tC-1\t5.00',H+'INV-1\tC-1\t5.00\nINV-2\tC-1\t6.00','extra-row INV-2');
 differs('a row loaded twice',H+'INV-1\tC-1\t5.00',H+'INV-1\tC-1\t5.00\nINV-1\tC-1\t5.00','duplicate-row INV-1');
 differs('a reversed sign',H+'CM-1\tC-1\t(5.00)',H+'CM-1\tC-1\t5.00','sign-flip CM-1 Amount');
 differs('another currency',H+'INV-1\tC-1\t$5.00','Document No\tCustomer\tAmount\tCurrency\nINV-1\tC-1\t5.00\tCAD','currency INV-1 Amount');
 differs('another unit','Order\tLine\tQty\nSO-1\t1\t12 EA','Order\tLine\tQty\tUOM\nSO-1\t1\t12\tCS','unit SO-1 Qty');
 differs('a lost thousands separator','Order\tLine\tQty\nSO-1\t1\t1,250\nSO-1\t2\t12.50','Order\tLine\tQty\nSO-1\t1\t1.25\nSO-1\t2\t12.50','value SO-1 Qty');
 differs('5 January is not 1 May',D+'INV-1\tC-1\t05.01.2027',D+'INV-1\tC-1\t2027-05-01','value INV-1 Due date');
 differs('a blank amount',H+'INV-1\tC-1\t5.00',H+'INV-1\tC-1\t','missing-value INV-1 Amount');
 differs('a ledger row','Account\tName\tBalance\n1200\tReceivables\t45,000.00','Account\tName\tBalance\n1200\tReceivables\t54,000.00','value 1200 Balance');
 differs('an invoice is not a credit memo with the same digits',H+'INV-10422\tC-1\t5.00',H+'CM-10422\tC-1\t5.00','missing-row INV-10422','extra-row CM-10422');
 differs('a labelled value','Invoice total\n$1,234.50','Invoice total\n$9,999.00','value Invoice total');
 differs('a labelled word','Status: Posted\nTotal: 5.00','Status: On hold\nTotal: 5.00','value Status');
});
t('a number written without its prefix still finds its row, but one wrong customer is not excused',()=>{
 const l=H+'10422\t1007\t5.00\n10423\t1008\t6.00';
 same('every row has the prefix',l,H+'INV-10422\tC-1007\t5.00\nINV-10423\tC-1008\t6.00');
 assert.equal(compare(l,H+'INV-10422\tC-1007\t5.00\nINV-10423\tC-9999\t6.00').verdict,'different');
});
t('what was not checked is said, never passed',()=>{
 const page=(text,more={})=>({text,head:[0],...more}),rows=H+'INV-1\tC-1\t5.00';
 for(const [more,words] of [[{unreadableFrames:1},/could not be read/],[{loadingFrames:2},/had not loaded/],[{closedShadowHosts:1},/closed component/],[{partialGrids:1,shownRows:2,totalRows:512},/2 of 512 rows/],[{limited:true},/reading limit/]]){
  const c=compare(page(rows),page(rows,more));assert.equal(c.verdict,'incomplete');assert.match(c.warnings.join(' '),words);
 }
 assert.equal(compare('Welcome','Goodbye').verdict,'incomplete');assert.equal(compare('','').verdict,'incomplete');
 const odd=compare('Document\tAmt in local\nINV-1\t5.00','Document\tOpen value\nINV-1\t6.00');
 assert.equal(odd.verdict,'incomplete');assert.match(odd.typed.unpaired[0],/Amt in local.*Open value/);
 // A grid that has not drawn all its rows cannot prove that a row is missing.
 const part=compare(page(rows+'\nINV-2\tC-1\t6.00'),page(rows,{partialGrids:1}));
 assert.equal(part.typed.count,0);assert.match(part.typed.unpaired[0],/1 row .* only on the left page/);
 // A table that is absent beside an unread frame is not called missing. Without the frame, it is.
 const two=rows+'\nCustomer\tCredit limit\nC-1\t10.00\nC-2\t20.00',head=[0,2];
 assert.equal(compare({text:two,head},page(rows,{unreadableFrames:1})).verdict,'incomplete');
 assert.deepEqual(compare({text:two,head},page(rows)).typed.discrepancies.map(d=>d.kind),['missing-table']);
});
t('older callers keep the plain line comparison',()=>{
 const c=compare('one\none\nINV-1','one\nINV-2');assert.deepEqual([c.same,c.removed,c.added,c.left,c.right,c.limited],[false,2,1,['one','INV-1'],['INV-2'],false]);
});
t('values are exact and hostile input is only text',()=>{
 const c={order:'MDY',style:'us'};
 assert.equal(read('99999999999999999999.99',c).v-read('99999999999999999999.98',c).v,100000000n);
 assert.equal(show(read('0.1',c).v+read('0.2',c).v),'0.30');assert.equal(show(-1234567n*10n**8n),'-12,345.67');
 for(const s of ['1,23','12,34,567','--5','(5','5)','$$5','1e5','0x10','∞','٣','02/30/2027','13/13/2027','__proto__','constructor','<b>5</b>'])assert.equal(read(s,c).t==='num'||read(s,c).t==='date',s==='1,23',s);
 for(const s of ['__proto__\tconstructor\ttoString\n1\t2\t3','\t\t\t\n\t\t\t',': : :','Total\t','a\t'.repeat(500),'9'.repeat(5000)])assert.ok(compare(s,s).typed);
 assert.deepEqual(clean(null).text,'');assert.deepEqual(gaps(clean({text:5,frames:-1,unreadableFrames:'9',head:['x',-1,2],where:[null,{label:7}]})),[]);
});

t('a number inside text keeps its sign and its decimal point',()=>{
 const T='Document No\tNote\n',note=(a,b)=>compare(T+'INV-1\t'+a+'\nINV-2\tx',T+'INV-1\t'+b+'\nINV-2\tx').verdict;
 for(const [a,b] of [['AED -1,500.00','AED 1,500.00'],['AED -1500','AED 1500'],['2.5 YD','25 YD'],['(1,23,456.00)','1,23,456.00'],['lot 2.5 a','lot 25 a'],['off by -5 in all','off by 5 in all'],['off by \u22125 in all','off by 5 in all'],['12-34 left over','1234 left over'],['250.00- as agreed','250.00 as agreed']])assert.equal(note(a,b),'different',a+' and '+b);
 for(const [a,b] of [['Net 30','NET-30'],['call 555-1234 now','Call 555 1234 now'],['AED 1,500.00','AED 1500.00'],['Paid, in full.','paid in full']])assert.equal(note(a,b),'match',a+' and '+b);
});
t('a number in a sentence keeps every kind of minus',()=>{
 const say=v=>'Open balance '+v+' today',verdict=(a,b)=>compare(say(a),say(b)).verdict;
 for(const v of ['(250.00)','( 250.00 )','250.00-','250.00 CR','250.00CR','250.00 cr','\u2212250.00','\u2013250.00','-250.00','($250.00)','$(250.00)','-$250.00','$-250.00','\u2212$250.00','USD (250.00)','(USD 250.00)','(250.00 USD)','USD -250.00','$250.00 CR','$250.00-','-\u20ac250.00','(250)']){
  assert.equal(verdict(v,'250.00'),'different',v);assert.equal(verdict(v,v),'match',v);
 }
 for(const v of ['250.00 DR','+250.00','$250.00','USD 250.00'])assert.equal(verdict(v,'250.00'),'match',v);
 assert.equal(compare('Balance owed:-250.00 x','Balance owed:250.00 x').verdict,'different');
 assert.equal(verdict('100-250','100-900'),'different');assert.equal(verdict('3/10','3/12'),'different');
});
t('blank beside zero is equal, and the answer says so',()=>{
 const row=x=>H+'INV-1\tC-1\t'+x+'\nINV-2\tC-2\t5.00',notes=(a,b)=>compare(a,b).typed.notes.filter(n=>/blank on one side/.test(n));
 assert.equal(compare(row(''),row('0.00')).verdict,'match');assert.match(notes(row(''),row('0.00'))[0],/^1 value is/);
 assert.equal(notes('Balance:\t\nTotal: 5.00',"Balance:\t0.00\nTotal: 5.00").length,1);
 assert.deepEqual(notes(row('0.00'),row('0.00')),[]);assert.deepEqual(notes(row(''),row('')),[]);
 assert.equal(compare(row(''),row('3.00')).verdict,'different');
});
t('words that JavaScript knows are only words',()=>{
 for(const w of ['constructor','toString','valueOf','hasOwnProperty','__proto__']){const v=read(w,{order:'MDY',style:'us'});assert.equal(typeof v.v,'string',w);const row=x=>'Document No\tNote\tAmount\nINV-1\t'+x+'\t5.00';assert.equal(compare(row(w),row(w)).verdict,'match',w);assert.equal(compare(row(w),row('other')).verdict,'different',w);}
});
t('a reading that was cut short says so',()=>{
 assert.equal(clean({text:'x'.repeat(150001)}).limited,true);assert.equal(clean({text:'x'.repeat(150000)}).limited,false);assert.equal(clean({text:'x',limited:true}).limited,true);
});
t('without a key column every other cell is compared on every row',()=>{
 const rows=x=>({text:'Description\tAmount\tStatus\n\t250.00\tOpen\nRent\t'+x+'\tOpen',head:[0]});
 assert.equal(compare(rows('500.00'),rows('500.00')).verdict,'match');
 const c=compare(rows('500.00'),rows('900.00'));
 assert.equal(c.verdict,'different');assert.deepEqual(c.typed.discrepancies.map(d=>[d.field,d.left,d.right]),[['Amount','500.00','900.00']]);
});
t('a customer whose name starts with Total is not a totals line',()=>{
 const T='Customer\tDocument No\tDue date\tStatus\tAmount\n',row=(doc,due,st)=>T+'Total Quality Logistics\t'+doc+'\t'+due+'\t'+st+'\t5.00\nAcme\tINV-9\t2027-01-09\tOpen\t7.00';
 assert.equal(compare(row('INV-1','2027-01-05','Open'),row('INV-1','2027-01-05','Open')).verdict,'match');
 for(const other of [row('INV-2','2027-01-05','Open'),row('INV-1','2027-02-05','Open'),row('INV-1','2027-01-05','Held')])assert.equal(compare(row('INV-1','2027-01-05','Open'),other).verdict,'different');
 const total=due=>T+'Acme\tINV-9\t2027-01-09\tOpen\t7.00\nTotal due\t\t'+due+'\t\t7.00';
 assert.equal(compare(total('2027-01-09'),total('2027-01-09')).verdict,'match');
 assert.equal(compare(total('2027-01-09'),total('2027-03-09')).verdict,'different');
});

// A small repeatable random source, so a failure prints a seed that can be replayed.
const random=seed=>()=>{seed=seed+0x6D2B79F5|0;let x=Math.imul(seed^seed>>>15,1|seed);x=x+Math.imul(x^x>>>7,61|x)^x;return((x^x>>>14)>>>0)/4294967296;};
function ledger(rnd){
 const int=(a,b)=>a+Math.floor(rnd()*(b-a+1)),used=new Set();
 return Array.from({length:int(1,12)},()=>{let n;do n=int(1000,99999);while(used.has(n));used.add(n);return {kind:rnd()<.85?'INV':'CM',n,cust:int(100,9999),day:int(0,700),due:int(0,700),cents:int(1,5e7)*(rnd()<.2?-1:1),qty:int(1,90000),cur:'USD'};});
}
const pick=(rnd,list)=>list[Math.floor(rnd()*list.length)],pad=n=>String(n).padStart(2,'0');
function style(rnd){
 const group=(s,sep)=>s.replace(/\B(?=(\d{3})+$)/g,sep),MON=['JAN','FEB','MAR','APR','MAY','JUN','JUL','AUG','SEP','OCT','NOV','DEC'];
 const id=pick(rnd,[(p,n)=>p+'-'+n,(p,n)=>p+n,(p,n)=>p+' '+n,(p,n)=>p+'-'+String(n).padStart(9,'0'),(p,n)=>p.toLowerCase()+'-'+n]);
 const cur=pick(rnd,['','$','USD ']),eu=cur!=='$'&&rnd()<.25,minus=pick(rnd,[s=>'('+s+')',s=>'-'+s,s=>s+'-',s=>s+' CR']);
 const money=r=>{const c=Math.abs(r.cents),i=String(Math.floor(c/100)),f=pad(c%100),s=(r.cur==='USD'?cur:r.cur+' ')+(eu?group(i,'.')+','+f:(rnd()<.5?group(i,','):i)+'.'+f);return r.cents<0?minus(s):s;};
 const day=pick(rnd,[(y,m,d)=>`${pad(m)}/${pad(d)}/${y}`,(y,m,d)=>`${m}/${d}/${y}`,(y,m,d)=>`${y}-${pad(m)}-${pad(d)}`,(y,m,d)=>`${pad(d)}-${MON[m-1]}-${y}`,(y,m,d)=>`${pad(d)}.${pad(m)}.${y}`,(y,m,d)=>`${pad(m)}/${pad(d)}/${y%100}`]);
 const date=n=>{const x=new Date(Date.UTC(2026,0,1)+n*864e5);return day(x.getUTCFullYear(),x.getUTCMonth()+1,x.getUTCDate());};
 const head=pick(rnd,[['Document No','Customer','Invoice date','Due date','Amount','Qty'],['Invoice','Sold to','Doc date','Due','Open amount','Quantity']]);
 return rows=>({text:[head.join('\t'),...rows.map(r=>[id(r.kind,r.n),id('C',r.cust),date(r.day),date(r.due),money(r),eu?group(String(r.qty),'.'):String(r.qty)].join('\t'))].join('\n'),head:[0]});
}
t('2,000 random ledgers in random formats match themselves',()=>{
 for(let seed=1;seed<=2000;seed++){const rnd=random(seed),rows=ledger(rnd),l=style(rnd)(rows),r=style(rnd)(rows),c=compare(l,r);assert.equal(c.verdict,'match','seed '+seed+'\n'+l.text+'\n---\n'+r.text+'\n'+JSON.stringify(c.typed.discrepancies)+JSON.stringify(c.typed.unpaired));}
});
t('one random change in 2,000 random ledgers is always found on its own document',()=>{
 const kinds=new Set();
 for(let seed=1;seed<=2000;seed++){
  const rnd=random(seed*7919),rows=ledger(rnd),copy=rows.map(r=>({...r})),i=Math.floor(rnd()*rows.length),row=copy[i],n=1+Math.floor(rnd()*60);
  const what=pick(rnd,['cents','sign','day','due','customer','qty','currency','drop','twice']);
  if(what==='cents')row.cents+=n;else if(what==='sign')row.cents=-row.cents;else if(what==='day')row.day+=n;else if(what==='due')row.due+=n;else if(what==='customer')row.cust+=n;else if(what==='qty')row.qty+=n;else if(what==='currency')row.cur='CAD';else if(what==='drop')copy.splice(i,1);else copy.splice(i,0,{...row});
  if(what==='cents'&&row.cents===0)continue;
  let left=style(rnd)(rows);
  if(what==='currency')while(!/\$|USD/.test(left.text))left=style(rnd)(rows);
  const right=style(rnd)(copy),c=compare(left,right),mine=c.typed.discrepancies.filter(d=>Number(/(\d+)$/.exec(d.key)?.[1])===rows[i].n);
  const info='seed '+seed+' '+what+' row '+rows[i].n+'\n'+left.text+'\n---\n'+right.text+'\n'+JSON.stringify(c.typed.discrepancies);
  if(what==='drop'&&rows.length===1){assert.notEqual(c.verdict,'match',info);continue;}
  assert.equal(c.verdict,'different',info);assert.equal(mine.length,1,info);assert.equal(c.typed.count,1,info);kinds.add(mine[0].kind);
 }
 assert.deepEqual([...kinds].sort(),['currency','duplicate-row','missing-row','sign-flip','value']);
});
t('the same number in two tables is two things',()=>{
 const p=(text,...head)=>({text,head}),kinds=c=>c.typed.discrepancies.map(d=>[d.kind,d.key,d.field].filter(Boolean).join(' '));
 const io=(a,b)=>p('Invoice\tAmount\n1200\t'+a+'\nOrder\tAmount\n1200\t'+b,0,2);
 assert.deepEqual(kinds(compare(io('5.00','9.00'),io('9.00','5.00'))),['value 1200 Amount','value 1200 Amount']);
 assert.equal(compare(io('5.00','9.00'),p('Order\tAmount\n1200\t9.00\nInvoice\tAmount\n1200\t5.00',0,2)).verdict,'match','tables in another order are fine');
 assert.equal(compare('Account\tBalance\n1200\t9.00\nOrder\tAmount\n1200\t5.00','Account\tBalance\n1200\t5.00\nOrder\tAmount\n1200\t9.00').verdict,'different','also without marked headers');
 const lb=(a,b)=>p('Customer\tLimit\nC-1\t'+a+'\nCustomer\tBalance\nC-1\t'+b,0,2);
 assert.deepEqual(kinds(compare(lb('100.00','50.00'),lb('50.00','100.00'))),['value C-1 Limit','value C-1 Balance']);
 const one='Document\tAmount\nINV-1\t5.00\nINV-2\t6.00',two='Document\tAmount\nINV-1\t5.00\nDocument\tAmount\nINV-2\t6.00';
 assert.equal(compare(p(one,0),p(two,0,2)).verdict,'match','one table may be split in two');assert.equal(compare(p(one,0),p(two.replace('6.00','6.01'),0,2)).verdict,'different');
 const totals=compare('Total: 5.00\nTotal: 9.00','Total: 9.00\nTotal: 5.00');assert.equal(totals.verdict,'incomplete');assert.match(totals.typed.unpaired[0],/another order/);
});
t('page counters and versions are not business values, but a page total is',()=>{
 same('counters','Total: 5.00\nShowing 1 to 20 of 340\nPage 1 of 17\nVersion 12.4\nSigned in as A. Reyes 4:31 PM','Total: 5.00\nShowing 1 to 25 of 340\nPage 1 of 14\nVersion 12.5\nSigned in as A. Reyes 4:32 PM');
 for(const label of ['Page total','Release amount','Session fee','Build cost'])assert.equal(compare(label+': 500.00',label+': 501.00').verdict,'different',label);
});
t('two tables with random numbers in common: every swap between them is found',()=>{
 for(let seed=1;seed<=500;seed++){
  const rnd=random(seed*31),n=1+Math.floor(rnd()*6),ids=Array.from({length:n},(_,i)=>1000+i*7),cents=()=>1+Math.floor(rnd()*1e6),a=ids.map(cents),b=ids.map(cents),k=Math.floor(rnd()*n);
  if(a[k]===b[k])continue;
  const make=(x,y)=>({text:['Invoice\tAmount',...ids.map((d,i)=>d+'\t'+(x[i]/100).toFixed(2)),'Order\tAmount',...ids.map((d,i)=>d+'\t'+(y[i]/100).toFixed(2))].join('\n'),head:[0,n+1]});
  assert.equal(compare(make(a,b),make(a,b)).verdict,'match','seed '+seed);
  const x=[...a],y=[...b];[x[k],y[k]]=[y[k],x[k]];const c=compare(make(a,b),make(x,y));
  assert.equal(c.verdict,'different','seed '+seed);assert.equal(c.typed.count,2,'seed '+seed);
 }
});
t('a page built to be slow is answered in time and never called a match',()=>{
 const rows=(n,f)=>Array.from({length:n},(_,i)=>f(i)).join('\n'),H1='Account\tAmount\n';
 for(const [name,l,r] of [['numbers that never match',rows(70000,()=>'1'),rows(70000,()=>'2')],['one label, many values',rows(9000,i=>'Total: '+i+'.01'),rows(9000,i=>'Total: '+i+'.02')],['many labels',rows(6000,i=>'Label a'+i+'x: 5.00'),rows(6000,i=>'Label b'+i+'x: 5.00')],
  ['one account, all lines different',H1+rows(9000,i=>'1200\t'+i+'.01'),H1+rows(9000,i=>'1200\t'+i+'.02')],['all documents unknown',H1+rows(8000,i=>'INV-'+i+'\t5.00'),H1+rows(8000,i=>'CM-'+(i+90000)+'\t5.00')],['many small tables',rows(5000,i=>'Document\tAmount\nINV-'+i+'\t5.00'),rows(5000,i=>'Document\tAmount\nINV-'+i+'\t6.00')],
  ['many different headers',rows(3000,i=>'Document\tAmount a'+i+'\nINV-1\t5.00'),rows(3000,i=>'Document\tAmount b'+i+'\nINV-1\t6.00')],['open brackets','('.repeat(150000)+'1','('.repeat(150000)+'2'],['one long line','1,'.repeat(75000),'2,'.repeat(75000)]]){
  const began=Date.now(),c=compare(l,r),ms=Date.now()-began;assert.notEqual(c.verdict,'match',name);assert.ok(ms<(Number(process.env.QB_SLOW_LIMIT_MS)||3000),name+' took '+ms+' ms');
 }
});

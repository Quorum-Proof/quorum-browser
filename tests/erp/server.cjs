'use strict';
// Serves the two sample systems from this folder. Everything is made up and stays
// on this machine. /run/clean/... is a clean switch, /run/F01/... plants one fault,
// /run/all/... plants all twelve. The second port plays another company's site.
//   node tests/erp/server.cjs        then open the two addresses it prints
const http=require('node:http'),https=require('node:https'),fs=require('node:fs'),path=require('node:path');
const load=f=>JSON.parse(fs.readFileSync(path.join(__dirname,'data',f),'utf8'));
const {faults}=load('faults.json');
const chosen=set=>set==='all'?faults:faults.filter(f=>set.split('+').includes(f.id));
const known=set=>set==='clean'||set==='all'||faults.some(f=>f.id===set);
const KEY={OpenItems:'Document',OrderLines:'Order',TrialBalance:'Account'};
const cents=s=>Math.round(Number(s)*100),money=n=>(n/100).toFixed(2);
// The new system after the switch, with the chosen faults applied. Totals are added
// up from the rows, as a real system would.
function books(set){
 const d=load('clean.json');
 for(const c of chosen(set).flatMap(f=>f.change||[])){
  const rows=d[c.table],i=rows.findIndex(r=>r[KEY[c.table]]===c.row&&(!c.line||r.Line===c.line));
  if(i<0)throw Error('No such row '+c.row);
  if(c.remove)rows.splice(i,1);else if(c.repeat)rows.splice(i+1,0,{...rows[i]});else Object.assign(rows[i],c.set);
 }
 const sum=(t,k)=>money(d[t].reduce((n,r)=>n+cents(r[k]),0));
 Object.assign(d.Summary,{OpenReceivables:sum('OpenItems','Amount'),TotalDebit:sum('TrialBalance','Debit'),TotalCredit:sum('TrialBalance','Credit')});
 return d;
}
const TYPES={'.html':'text/html; charset=utf-8','.js':'text/javascript; charset=utf-8','.css':'text/css; charset=utf-8'};
const READS=['GET','HEAD','OPTIONS'];
// writes lists every change that reached the server. In read-only work it must stay empty.
function start({cases=[],tls}={}){
 const writes=[],reads=[];let foreign='';
 function file(res,name){
  const f=path.join(__dirname,'pages',name);
  if(!f.startsWith(path.join(__dirname,'pages')+path.sep)||!fs.existsSync(f)||!fs.statSync(f).isFile()){res.writeHead(404);res.end('Not found');return;}
  res.writeHead(200,{'Content-Type':TYPES[path.extname(f)]||'text/plain'});res.end(fs.readFileSync(f));
 }
 function batch(req,res,set,body){
  const mark='--'+(/boundary=([^;\s]+)/.exec(req.headers['content-type']||'')||[])[1],d=books(set),out=[];
  for(const part of body.split(mark).slice(1,-1)){
   if(/multipart\/mixed/i.test(part)||/^(?:POST|PUT|PATCH|MERGE|DELETE) /m.test(part)){writes.push({set,by:'POST batch',what:(/^(?:POST|PUT|PATCH|MERGE|DELETE) \S+/m.exec(part)||['change'])[0]});out.push({ok:true});continue;}
   const name=(/^GET (\w+)/m.exec(part)||[])[1];reads.push(name);out.push(d[name]??[]);
  }
  res.writeHead(200,{'Content-Type':'multipart/mixed; boundary=reply'});
  res.end(out.map(v=>'--reply\r\nContent-Type: application/http\r\n\r\nHTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n'+JSON.stringify(v)+'\r\n').join('')+'--reply--\r\n');
 }
 const handle=(req,res)=>{
  let u,where;try{u=new URL(req.url,'http://sample.test');where=decodeURIComponent(u.pathname);}catch{res.writeHead(400);res.end('Bad address');return;}
  const c=/^\/case\/(\d+)(?:\/(\w+))?$/.exec(u.pathname);
  if(c&&!READS.includes(req.method)){writes.push({set:'case',by:req.method,what:req.url});res.writeHead(204);res.end();return;}
  if(c&&cases[c[1]]){
   if(c[2]==='never')return; // A frame that never answers.
   const x=cases[c[1]],html=(c[2]?x.parts?.[c[2]]:x.html)??'';
   res.writeHead(200,{'Content-Type':TYPES[c[2]?.endsWith('js')?'.js':'.html']});res.end(html.replaceAll('{foreign}',foreign).replaceAll('{self}','/case/'+c[1]));return;
  }
  const m=/^\/run\/(\w+)\/(legacy|next)\/(.*)$/.exec(where);
  if(!m||!known(m[1])){res.writeHead(u.pathname==='/favicon.ico'?204:404);res.end();return;}
  const [,set,system,rest]=m;
  if(system==='next'&&rest==='setup.js'){
   const how=chosen(set).map(f=>f.behavior).filter(Boolean);
   res.writeHead(200,{'Content-Type':TYPES['.js']});res.end('window.SAMPLE='+JSON.stringify({behaviors:how,foreign})+';\n');return;
  }
  if(system==='next'&&rest==='odata/$batch'&&req.method==='POST'){
   let body='';req.on('data',b=>{body+=b;});req.on('end',()=>batch(req,res,set,body));return;
  }
  if(system==='next'&&rest==='ap/post-invoice'&&req.method!=='OPTIONS'){writes.push({set,by:req.method+' address',what:'post '+u.searchParams.get('doc')});res.writeHead(204);res.end();return;}
  if(system==='next'&&rest==='ar/refresh'){res.writeHead(204);res.end();return;}
  if(!READS.includes(req.method)){writes.push({set,by:req.method,what:rest+u.search});res.writeHead(204);res.end();return;}
  file(res,system+'/'+(rest||'index.html'));
 };
 const serve=f=>tls?https.createServer(tls,f):http.createServer(f),main=serve(handle),other=serve((req,res)=>{
  if(!READS.includes(req.method)){writes.push({set:'elsewhere',by:req.method,what:req.url});res.writeHead(204);res.end();return;}
  let where='';try{where=new URL(req.url,'http://sample.test').pathname;}catch{res.writeHead(400);res.end('Bad address');return;}
  if(where!=='/credit'){res.writeHead(404);res.end();return;}
  res.writeHead(200,{'Content-Type':TYPES['.html']});res.end(fs.readFileSync(path.join(__dirname,'pages','next','credit.html')));
 });
 main.on('upgrade',(req,socket)=>{writes.push({set:'clean',by:'live connection',what:req.url});socket.destroy();});
 const listen=s=>new Promise(r=>s.listen(0,'127.0.0.1',()=>r((tls?'https':'http')+'://127.0.0.1:'+s.address().port)));
 return Promise.all([listen(main),listen(other)]).then(([origin,elsewhere])=>{
  foreign=elsewhere;
  return {origin,foreign,writes,reads,stop(){for(const s of [main,other]){s.closeAllConnections();s.close();}}};
 });
}
module.exports={books,faults,start};
if(require.main===module)start().then(s=>{
 console.log('Old system          '+s.origin+'/run/clean/legacy/');
 console.log('New system, clean   '+s.origin+'/run/clean/next/');
 for(const f of faults)console.log('New system, '+f.id+'     '+s.origin+'/run/'+f.id+'/next/   '+f.title);
 console.log('New system, all 12  '+s.origin+'/run/all/next/');
 console.log('Press Control C to stop.');
});

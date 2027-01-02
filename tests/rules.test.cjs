'use strict';
const t=require('node:test'),assert=require('node:assert/strict'),crypto=require('node:crypto');
const {base,decision,erpReads,methodRules,methodsMatter,verifyGrant}=require('../app/lib/policy.cjs'),{MORE,record}=require('../app/lib/refusals.cjs');
const site='https://erp.example.test',rules=list=>({...base,readOnly:true,allow:['erp.example.test'],methodRules:list});
const ask=(path,policy,method='GET',body)=>decision(site+path,policy,{method,body});

t('without method rules, read-only mode behaves exactly as it did',()=>{
 const old={...base,readOnly:true};
 for(const m of ['GET','HEAD','OPTIONS','get'])assert.equal(ask('/x',old,m),'');
 for(const m of ['POST','PUT','PATCH','DELETE'])assert.equal(ask('/x',old,m),'Read-only method policy');
 assert.equal(decision('wss://erp.example.test/live',old),'WebSockets unavailable in read-only mode');
 assert.equal(ask('/x',{...base},'POST'),'');
 assert.equal(ask('/x',{...old,methodRules:[]},'POST'),'Read-only method policy');
});
t('a named POST read opens and nothing beside it does',()=>{
 const p=rules([{method:'POST',path:'/api/query',effect:'allow'}]);
 assert.equal(ask('/api/query',p,'POST'),'');assert.equal(ask('/api/query?top=50',p,'POST'),'');
 for(const x of ['/api/query/','/api/query2','/api/query/run','/API/QUERY','/api//query','/x/api/query','/api/query;v=1','/api%2Fquery','/api/%71uery%00','/api/query%3Bx','/api/query?_method=DELETE'])assert.equal(ask(x,p,'POST'),'Read-only method policy',x);
 for(const m of ['PUT','PATCH','DELETE'])assert.equal(ask('/api/query',p,m),'Read-only method policy');
 assert.equal(decision('https://other.example.test/api/query',{...p,allow:[]},{method:'POST'}),'');
 assert.equal(decision('https://other.example.test/api/query',{...rules([{method:'POST',path:'/api/query',effect:'allow',host:'erp.example.test'}]),allow:[]},{method:'POST'}),'Read-only method policy');
});
t('a GET that posts an invoice is blocked however the address is spelled',()=>{
 const p=rules([{method:'GET',path:'/ap/post-invoice*',effect:'block'}]);
 assert.equal(ask('/ap/invoices',p),'');
 for(const x of ['/ap/post-invoice','/ap/post-invoice?doc=1','/ap/post-invoice/10422','/AP/Post-Invoice','/ap/post%2Dinvoice','/ap/%70ost-invoice','/ap/post%252Dinvoice','/ap//post-invoice','/ap/x/../post-invoice','/ap/x/%2e%2e/post-invoice','/ap/post-invoice;jsessionid=1','/ap;x=1/post-invoice','/ap\\post-invoice','/ap%5Cpost-invoice','/ap%2Fpost-invoice'])assert.equal(ask(x,p),'Blocked by method rule',x);
 assert.equal(ask('/ap/post-invoice',{...p,readOnly:false}),'Blocked by method rule');
 assert.equal(ask('/ap/%zz',p),'Unreadable request path');assert.equal(ask('/ap/100%25',p),'');
});
t('a block rule can name the action in the query, and always beats an allow rule',()=>{
 const p=rules([{method:'GET',path:'/app/invoice.do',effect:'block',query:{action:'post'}},{method:'POST',path:'*',effect:'allow'},{method:'*',path:'/admin*',effect:'block'}]);
 assert.equal(ask('/app/invoice.do?action=view',p),'');
 for(const x of ['?action=post','?ACTION=POST','?action=view&action=post','?a=1&action=%70ost'])assert.equal(ask('/app/invoice.do'+x,p),'Blocked by method rule',x);
 assert.equal(ask('/search',p,'POST'),'');assert.equal(ask('/admin/users',p,'POST'),'Blocked by method rule');
 const read=rules([{method:'POST',path:'/q',effect:'allow',query:{mode:'read'}}]);
 assert.equal(ask('/q?mode=read',read,'POST'),'');assert.equal(ask('/q?mode=read&mode=write',read,'POST'),'Read-only method policy');
});
const part=(line,extra='')=>'Content-Type: application/http\r\nContent-Transfer-Encoding: binary\r\n\r\n'+line+'\r\n'+extra+'Accept: application/json\r\n\r\n\r\n';
const batch=(...parts)=>parts.map(x=>'--batch_1\r\n'+x).join('')+'--batch_1--\r\n';
t('an OData batch passes only when every request inside it is a read',()=>{
 const p=rules([...erpReads,{method:'GET',path:'*/PostInvoice*',effect:'block'}]),url='/sap/opu/odata/sap/ZAR_SRV/$batch',go=(b,u=url)=>ask(u,p,'POST',b);
 assert.equal(go(batch(part('GET OpenItems?$top=50 HTTP/1.1'),part('GET Customers HTTP/1.1'))),'');
 assert.equal(go(batch(part('GET OpenItems HTTP/1.1')),url.replace('$','%24')),'');
 const change='Content-Type: multipart/mixed; boundary=changeset_1\r\n\r\n--changeset_1\r\n'+part('POST Invoices HTTP/1.1')+'--changeset_1--\r\n';
 for(const [what,b] of Object.entries({
  'a write beside a read':batch(part('GET OpenItems HTTP/1.1'),change),'a change set alone':batch(change),
  'a plain POST part':batch(part('POST Invoices HTTP/1.1')),'a MERGE':batch(part('MERGE Invoices(1) HTTP/1.1')),'a DELETE without a version':batch(part('DELETE Invoices(1)')),
  'a method override':batch(part('GET Invoices(1) HTTP/1.1','X-HTTP-Method: DELETE\r\n')),
  'a method override in the address':batch(part('GET Invoices(1)?_method=DELETE HTTP/1.1')),'the same, encoded':batch(part('GET Invoices(1)?%5Fmethod=DELETE HTTP/1.1')),'the same in JSON':JSON.stringify({requests:[{id:'1',method:'GET',url:'Invoices(1)?X-HTTP-Method=DELETE'}]}),
  'no closing mark':batch(part('GET OpenItems HTTP/1.1')).replace('--batch_1--',''),'text after the end':batch(part('GET OpenItems HTTP/1.1'))+part('POST Invoices HTTP/1.1'),
  'an empty batch':'--batch_1--\r\n','no batch at all':'POST Invoices','nothing':''
 }))assert.equal(go(b),'Request body holds a write',what);
 assert.equal(go(batch(part('GET PostInvoice?doc=1 HTTP/1.1'))),'Blocked by method rule');
 assert.equal(go(batch(part('GET https://elsewhere.example/x HTTP/1.1'))),'Batch reaches another site');
 assert.equal(go(undefined),'Request body could not be checked');assert.equal(go(null),'Request body could not be checked');
 const json=list=>JSON.stringify({requests:list});
 assert.equal(go(json([{id:'1',method:'get',url:'OpenItems'}])),'');
 for(const list of [[],[{id:'1',method:'POST',url:'Invoices'}],[{id:'1',method:'GET',url:'A'},{id:'2',method:'PATCH',url:'B'}],[{id:'1',method:'GET',url:'A',headers:{'X-HTTP-Method-Override':'DELETE'}}]])assert.equal(go(json(list)),'Request body holds a write');
});
t('a GraphQL request passes only as a query',()=>{
 const p=rules(erpReads),go=q=>ask('/graphql',p,'POST',typeof q==='string'?JSON.stringify({query:q}):JSON.stringify(q));
 for(const q of ['{ invoices { id } }','query Open { invoices(status:"mutation { x }") { id } }','# mutation { x }\nquery { a }','fragment F on Invoice { id } query { invoices { ...F } }',[{query:'{a}'},{query:'query{b}'}]])assert.equal(go(q),'',JSON.stringify(q));
 for(const q of ['mutation { post(id:1) { id } }','query A { a } mutation B { b }','subscription { x }','fragment F on I { id } mutation { x }','query { a','}{ a','',{extensions:{persistedQuery:{sha256Hash:'x'}}},[{query:'{a}'},{query:'mutation{b}'}],[]])assert.equal(go(q),'Request body holds a write',JSON.stringify(q));
 assert.equal(ask('/graphql',p,'POST','query { a }'),'Request body holds a write');
});
t('a mutation cannot hide behind an escaped quote or in the address',()=>{
 const p=rules(erpReads),go=(q,path='/graphql')=>ask(path,p,'POST',JSON.stringify({query:q}));
 assert.equal(go('query Q{a(x:"""\\""" """)} mutation M{del} query R{a(x:"""b""")}'),'Request body holds a write');
 assert.equal(go('query{a(x:"""say \\""" mutation{b} """)}'),'');
 for(const q of ['{a(x:"open)}','{a(x:"""open)}','{a(x:"""open\\""")}'])assert.equal(go(q),'Request body holds a write',q);
 for(const k of ['query','QUERY','operationName','variables','extensions','%71uery','query[]'])assert.equal(go('{a}','/graphql?'+k+'=mutation{b}'),'Request body holds a write',k);
 assert.equal(go('{a}','/graphql?tenant=7'),'');
});
t('a batch part may hold only real headers',()=>{
 const p=rules(erpReads),go=b=>ask('/x/$batch',p,'POST',b.join('\r\n')),H='Content-Type: application/http';
 assert.equal(go(['--a',H,'','GET /x HTTP/1.1','Accept: a/b','','--a--','']),'');
 for(const [what,b] of Object.entries({
  'another boundary among the headers':['--a:1',H,'','GET /x HTTP/1.1','--b:',H,'','','--a:1','','DELETE /x HTTP/1.1',H,'','GET /y HTTP/1.1','--b:--','','--a:1--',''],
  'a blank line first':['--a','','DELETE /x HTTP/1.1',H,'','GET /y HTTP/1.1','','--a--',''],
  'a request line among the headers':['--a','DELETE /x HTTP/1.1',H,'','GET /y HTTP/1.1','','--a--',''],
  'dashes before a header name':['--a',H,'','GET /x HTTP/1.1','--b: 1','','--a--',''],
  'a longer mark':['--a',H,'','GET /x HTTP/1.1','','--ab',H,'','GET /y HTTP/1.1','','--a--','']
 }))assert.equal(go(b),'Request body holds a write',what);
});
t('no other method, path or wrapping gets a blocked action through',()=>{
 // Not read-only, so only the block rule stands in the way
 const open=list=>({...base,allow:['erp.example.test'],methodRules:list}),no='Blocked by method rule';
 const get=open([{method:'GET',path:'/ap/post',effect:'block'}]),del=open([{method:'DELETE',path:'/x/Invoices(1)',effect:'block'}]);
 for(const path of ['/ap/post','/ap/post/','/ap/post//','/ap//post','/ap/./post','/ap/x/../post','/AP/Post','/ap/p%6fst','/ap/p%256fst','/ap%2fpost','/ap%5cpost','/ap\\post','/ap;a=1/post;b=2','/ap/%2e/post','/ap/post%2f','/ap/post%20','/ap/post.','/ap/post%2e','/ap/post%00','/ap/post%00.html','/ap/post%0a','/ap/post?x=1','/ap/post/?x=1','/ap/%EF%BD%90ost','/ap/p%25u006fst','/ap/p%256fst%25FF/..;/post','/%61%70/%70%6f%73%74'])
  for(const m of ['GET','HEAD','get'])assert.equal(ask(path,get,m),no,m+' '+path);
 for(const path of ['/ap/posted','/ap/pos','/ap','/other/post','/ap/post/7','/100%25/ap'])assert.equal(ask(path,get),'',path);
 assert.equal(decision('wss://erp.example.test/ap/post',get),no,'a live connection is a GET to a server that has none');
 assert.equal(ask('/ap/%ff',get),'Unreadable request path');
 // A rule that ends in a slash, or in a slash and a star, or is written with extra slashes
 for(const path of ['/ap/post/','/ap/post/*','/ap//post/','/ap/./post/']){const p=open([{method:'GET',path,effect:'block'}]);for(const to of ['/ap/post/','/ap/post'])assert.equal(ask(to,p),no,path+' '+to);}
 assert.equal(ask('/ap/post/7',open([{method:'GET',path:'/ap/post/*',effect:'block'}])),no);
 // Another name for the method
 const at='/x/Invoices(1)',patch=open([{method:'PATCH',path:at,effect:'block'}]);
 assert.equal(ask(at,patch,'MERGE'),no);assert.equal(ask(at,patch,'PATCH'),no);assert.equal(ask(at,patch,'PUT'),'');
 const forms={'form':'a=1&_method=delete','form, encoded':'%5Fmethod=DELETE','JSON':'{"_method":"DELETE"}','JSON, escaped':'{"\\u005f\\u006dethod":"DELETE"}','multipart':'--b\r\nContent-Disposition: form-data; name="_method"\r\n\r\nDELETE\r\n--b--'};
 for(const [what,body] of Object.entries(forms))assert.equal(ask(at,del,'POST',body),no,what);
 for(const q of ['_method=DELETE','X-HTTP-Method-Override=delete','%5Fmethod=DELETE'])assert.equal(ask(at+'?'+q,del,'POST'),no,q);
 assert.equal(ask(at,del,'POST','a=1&method=DELETE is a word'),'');assert.equal(ask(at,del,'POST','_method=PUT'),'');
 // The same names in the query or in a form
 const act=open([{method:'POST',path:'/app.do',query:{action:'post'},effect:'block'}]);
 assert.equal(ask('/app.do?action=post%20',act,'POST',''),no);assert.equal(ask('/app.do',act,'POST','id=1&Action=POST'),no);assert.equal(ask('/app.do',act,'POST','action=view'),'');
 // Inside a batch, whoever is allowed to send it
 const H='Content-Type: application/http\r\n\r\n',wrap=x=>'--b\r\n'+H+x+'\r\n\r\n--b--\r\n',url='/x/$batch';
 for(const [what,body] of Object.entries({
  'a part':wrap('DELETE Invoices(1) HTTP/1.1'),'a part with a full address':wrap('DELETE https://erp.example.test/x/Invoices(1) HTTP/1.1'),'a part with a path':wrap('DELETE /x/Invoices(1) HTTP/1.1'),'a path from the service':wrap('DELETE /Invoices(1) HTTP/1.1'),
  'lower case':wrap('delete Invoices(1)'),'bare line ends':wrap('DELETE Invoices(1) HTTP/1.1').replace(/\r/g,''),'a renamed POST':wrap('POST Invoices(1) HTTP/1.1\r\nX-HTTP-Method: DELETE'),'a change set':'--b\r\nContent-Type: multipart/mixed; boundary=c\r\n\r\n--c\r\n'+H+'DELETE Invoices(1) HTTP/1.1\r\n\r\n--c--\r\n--b--',
  'JSON':'{"requests":[{"id":"1","method":"delete","url":"Invoices(1)"}]}','JSON from the service':'{"requests":[{"id":"1","method":"DELETE","url":"/Invoices(1)"}]}','JSON in capitals':'{"Requests":[{"Method":"DELETE","URL":"Invoices(1)"}]}','JSON, renamed':'{"requests":[{"method":"POST","url":"Invoices(1)","headers":{"X-HTTP-Method":"DELETE"}}]}'
 }))assert.equal(ask(url,del,'POST',body),no,what);
 assert.equal(ask(url,del,'POST',wrap('DELETE Invoices(2) HTTP/1.1')),'');
 assert.equal(ask(url,get,'POST',wrap('HEAD /ap/post HTTP/1.1')),no);
 assert.equal(ask(url,del,'POST',null),'Request body could not be checked');assert.equal(ask('/note',del,'POST',null),'');
 // An empty batch says nothing, and a target too long to read is not waved through
 assert.equal(ask(url,del,'POST',''),'Request body could not be checked');assert.equal(ask('/note',del,'POST',''),'');
 assert.equal(ask(url,del,'POST',wrap('DELETE Invoices(1)?pad='+'a'.repeat(9000)+' HTTP/1.1')),'Request body could not be checked');
 assert.equal(ask(url,del,'POST',wrap('DELETE   \tInvoices(1) \t HTTP/1.1  ')),no);
 // A body that could not be read, sent to an address with a rule about writes
 assert.equal(ask(at,del,'POST',null),'Request body could not be checked');assert.equal(ask('/app.do',act,'POST',null),'Request body could not be checked');assert.equal(ask('/ap/post',get,'POST',null),'');
});
t('text built to be slow is answered, and never waved through',()=>{
 const del=[{method:'DELETE',path:'/x/a',effect:'block'}],open={...base,allow:['erp.example.test'],methodRules:del},read=rules([...erpReads,...del]),url='/x/$batch',M=1000000,cannot='Request body could not be checked';
 // Each of these took from seconds to hours when a step could go back over the text. The limit is wide on purpose.
 const quick=(what,f,want)=>{const began=Date.now(),got=f();assert.ok(Date.now()-began<15000,what+' took '+(Date.now()-began)+' ms');if(want!==undefined)assert.equal(got,want,what);};
 quick('many requests',()=>ask(url,open,'POST','GET a\n'.repeat(M/6)),cannot);
 quick('spaces before a long target',()=>ask(url,open,'POST','GET'+' '.repeat(M/2)+'a'.repeat(M/2)),cannot);
 quick('spaces everywhere',()=>ask(url,open,'POST','GET'+' a'.repeat(M/2)),cannot);
 quick('many new names for one method',()=>ask(url,open,'POST','GET b\n'.repeat(3000)+'X-HTTP-Method: PUT\n'.repeat(40000)));
 quick('many new names, one that counts',()=>ask(url,open,'POST','POST a\n'+'X-HTTP-Method: PUT\n'.repeat(40000)+'X-HTTP-Method: DELETE'),'Blocked by method rule');
 quick('a boundary of spaces',()=>ask(url,read,'POST','--'+' '.repeat(M)),'Request body holds a write');
 const Q='"'.repeat(3);quick('quotes that never end',()=>ask('/graphql',read,'POST',JSON.stringify({query:'{a(x:'+Q+('\\'+Q).repeat(M/8)})),'Request body holds a write');
 quick('deep brackets',()=>ask(url,read,'POST','['.repeat(M)),'Request body holds a write');
 quick('an address of dots',()=>ask('/'+'.'.repeat(200000)+'x',{...open,methodRules:[{method:'GET',path:'*/a*b*c',effect:'block'}]}),'Unreadable request path');
 quick('the longest address that is read',()=>ask('/'+'.'.repeat(8000)+'x',{...open,methodRules:[{method:'GET',path:'/a',effect:'block'}]}),'');
});
t('read-only mode reads a request the way any server could',()=>{
 const p=rules([...erpReads,{method:'POST',path:'/plain',effect:'allow'}]),go=(path,body)=>ask(path,p,'POST',body),no='Request body holds a write',H='Content-Type: application/http';
 for(const body of ['{"query":"{a}","Query":"mutation{b}"}','{"Query":"mutation{b}","query":"{a}"}','{"query":"{a}","Variables":{}}','{"query":"{a}","OPERATIONNAME":"M"}','{"query":"{a}","quer\u212a":1,"querK":2}','{"query":"{a}","extension\u017f":{}}','{"query":"{a}","variables":{"a":1,"A":2}}'])assert.equal(go('/graphql',body),no,body);
 assert.equal(go('/graphql','{"query":"{a}","operationName":null,"variables":{"Query":1}}'),'');
 for(const r of ['{"Requests":[{"method":"DELETE","url":"a"}],"requests":[{"method":"GET","url":"a"}]}','{"requests":[{"method":"GET","Method":"DELETE","url":"a"}]}','{"requests":[{"Method":"GET","url":"a","method":"GET"}]}','{"requests":[{"method":"GET","url":"a","URL":"b"}]}','{"requests":[{"method":"GET","url":"a","Headers":{"X-HTTP-Method":"DELETE"}}]}','{"requests":[{"method":"GET","url":"a","headers":{"Host":"other.example"}}]}'])assert.equal(go('/x/$batch',r),no,r);
 const part=(...h)=>['--a',H,'','GET /x HTTP/1.1',...h,'','--a--',''].join('\r\n');
 assert.equal(go('/x/$batch',part('Host: other.example')),no);assert.equal(go('/x/$batch',part('Host: erp.example.test')),'');
 assert.equal(go('/plain','q=1'),'');assert.equal(go('/plain',''),'');assert.equal(go('/plain',null),'Request body could not be checked');assert.equal(go('/plain','q=1&_method=DELETE'),no);assert.equal(go('/plain','{"_method":"put"}'),no);
 assert.equal(ask('/x?_method=DELETE',p),'Read-only method policy');assert.equal(ask('/x?_method=GET',p),'');
});
t('a header may not change the method when a block rule or read-only mode judges by it',()=>{
 const block=[{method:'DELETE',path:'/x*',effect:'block'}];
 assert.equal(methodsMatter({...base,readOnly:true}),true);
 assert.equal(methodsMatter({...base,methodRules:block}),true);
 assert.equal(methodsMatter({...base,methodRules:erpReads}),false);assert.equal(methodsMatter(base),false);
 assert.equal(methodsMatter({...base,methodRules:[{method:'NOPE'}]}),true,'bad rules close the door');
});
t('stopped writes are counted past the limit and kept apart by host',()=>{
 const list=[],go=(url,reason='Blocked by method rule')=>record(list,{method:'POST',url},reason,3);
 assert.equal(go('https://a.test/x'),'Blocked by method rule');assert.equal(go('https://a.test/x?again'),'');
 assert.equal(go('https://b.test/x'),'Blocked by method rule');assert.equal(go('https://b.test/y'),'Blocked by method rule');
 assert.equal(go('https://c.test/hidden'),MORE);assert.equal(go('https://d.test/hidden'),'');
 assert.deepEqual(list.map(x=>[x.host,x.path,x.count]),[['a.test','/x',2],['b.test','/x',1],['b.test','/y',1],['','',2]]);
 assert.equal(list[3].reason,MORE);
});
t('a live connection needs its own rule',()=>{
 const p=rules([{method:'WS',path:'/live/*',effect:'allow'}]);
 assert.equal(decision('wss://erp.example.test/live/orders',p),'');
 assert.equal(decision('wss://erp.example.test/other',p),'WebSockets unavailable in read-only mode');
 assert.equal(decision('wss://erp.example.test/live/orders',rules([{method:'POST',path:'*',effect:'allow'}])),'WebSockets unavailable in read-only mode');
 assert.equal(decision('wss://erp.example.test/live/orders',rules([{method:'WS',path:'*',effect:'allow'},{method:'*',path:'/live/*',effect:'block'}])),'Blocked by method rule');
});
t('bad rules close the door instead of opening it',()=>{
 for(const r of [{},null,[],{method:'POST',path:'/x'},{method:'POST',path:'x',effect:'allow'},{method:'TRACE',path:'/x',effect:'block'},{method:'POST',path:'/x',effect:'maybe'},{method:'DELETE',path:'/x',effect:'allow'},{method:'*',path:'/x',effect:'allow'},{method:'POST',path:'/x',effect:'allow',regex:'.*'},{method:'POST',path:'/x',effect:'allow',body:'xml'},{method:'GET',path:'/x',effect:'block',body:'graphql'},{method:'GET',path:'/x',effect:'block',query:{}},{method:'GET',path:'/x',effect:'block',query:'a=b'},{method:'GET',path:'/x\n',effect:'block'}]){
  assert.throws(()=>methodRules([r]),undefined,JSON.stringify(r));
  assert.equal(ask('/anything',rules([r])),'Invalid method rules',JSON.stringify(r));
 }
 for(const v of ['allow',7,{},Array(65).fill({method:'GET',path:'/x',effect:'block'})])assert.equal(ask('/anything',{...base,methodRules:v}),'Invalid method rules');
});
t('signed policies carry method rules, and a policy with a bad one is refused',()=>{
 const keys=crypto.generateKeyPairSync('ed25519'),sign=g=>{const body=JSON.stringify(g);return JSON.stringify({body,signature:crypto.sign(null,Buffer.from(body),keys.privateKey).toString('base64')});};
 const g={...base,readOnly:true,product:'Quorum Browser',version:1,workspace:'qa',issued:1,expires:Date.now()+360000,connector:'a'.repeat(64),allow:['erp.example.test']};
 assert.equal('methodRules' in verifyGrant(sign(g),keys.publicKey),false);
 const p=verifyGrant(sign({...g,methodRules:[{method:'POST',path:'/api/query',effect:'allow'}]}),keys.publicKey);
 assert.equal(ask('/api/query',p,'POST'),'');assert.equal(ask('/api/other',p,'POST'),'Read-only method policy');
 assert.throws(()=>verifyGrant(sign({...g,methodRules:[{method:'POST',path:'/api/query'}]}),keys.publicKey));
});
t('a request the server could read differently is not treated as a read',()=>{
 const p=rules(erpReads),b='/x/$batch',go=(u,body)=>ask(u,p,'POST',body);
 // The real boundary travels in a header we do not see. This body is a read under one boundary and a write under the other.
 const decoy='--decoy\r\nContent-Type: application/http\r\n\r\nGET A HTTP/1.1\r\n\r\n--real\r\nContent-Type: application/http\r\n\r\nPOST Invoices HTTP/1.1\r\n\r\n--real--\r\n--decoy--\r\n';
 assert.equal(go(b,decoy),'Request body holds a write');
 assert.equal(go(b,decoy.replace('HTTP/1.1\r\n\r\n--real','HTTP/1.1\r\n--real')),'Request body holds a write');
 assert.equal(go(b,'--a\r\nContent-Type: application/http\r\n\r\nGET A HTTP/1.1\r\rPOST B HTTP/1.1\r\n\r\n--a--'),'Request body holds a write');
 // Parsers disagree about which of two equal names counts.
 assert.equal(go('/graphql','{"query":"mutation{b}","query":"{a}"}'),'Request body holds a write');
 assert.equal(go('/graphql','{"\\u0071uery":"mutation{b}","query":"{a}"}'),'Request body holds a write');
 assert.equal(go(b,'{"requests":[{"method":"POST","method":"GET","url":"A"}]}'),'Request body holds a write');
 assert.equal(go('/graphql','{"query":"{a}","variables":{"note":"\\"query\\": 1","list":[{"a":1},{"a":2}]}}'),'');
});

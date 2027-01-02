'use strict';
// Reads what a person can see on a page, as text. It runs inside the page in an
// isolated world, so it cannot use anything outside its own body.
//
// It walks same-origin frames and open shadow roots, writes one table row per
// line with tabs between cells, and counts everything it could not read. A page
// it cannot fully read must never look like a page with nothing on it, so
// callers have to show those counts.
function reader(limit){
 const lines=[],head=[],where=[];
 const seen={frames:0,unreadableFrames:0,loadingFrames:0,shadowRoots:0,closedShadowHosts:0,partialGrids:0,shownRows:0,totalRows:0,drawnAreas:0};
 const SKIP=new Set(['script','style','noscript','template','head','title','desc','metadata','meta','link','defs','symbol','clippath','mask','pattern','lineargradient','radialgradient','filter','marker','audio','video','progress','meter','datalist']);
 const FRAME=new Set(['iframe','frame','object','embed']);
 const HOSTS=new Set(['article','aside','blockquote','div','footer','h1','h2','h3','h4','h5','h6','header','main','nav','p','section','span']);
 const PRIVATE=/^(password|hidden|file|checkbox|radio|submit|button|image|reset|range|color)$/;
 const NESTED='table,[role=row],[role=grid],iframe,frame,object';
 let buf='',row=null,carry=[],term=null,size=0,nodes=0,limited=false;

 // \u0001 marks a column gap found in fixed-width text.
 const tidy=s=>s.replace(/[\s\u00a0]+/g,' ').replace(/ ?\u0001[\u0001 ]*/g,'\t').replace(/^[\t ]+|[\t ]+$/g,'');
 const flat=s=>tidy(s).replace(/\t/g,' ');
 function put(s,isHead){
  if(!s||limited)return;
  if(size+s.length+1>limit){limited=true;return;}
  if(isHead)head.push(lines.length);
  lines.push(s);size+=s.length+1;
 }
 const flush=()=>{const s=tidy(buf);buf='';put(s);};
 const gap=()=>{if(row?.open)buf+=' ';else flush();};
 const box=el=>el.getBoundingClientRect();
 const inCell=el=>{const c=el.closest('td,th,[role=gridcell],[role=cell]');return c&&!c.querySelector(NESTED);};
 const secret=el=>el.localName==='input'&&PRIVATE.test(el.type)||/\b(cc-|one-time-code|current-password|new-password)/.test(el.autocomplete||'');
 // Hidden text is left out, also the one clipped pixel kept for screen readers.
 const shows=(el,top)=>{
  if(!el.checkVisibility({visibilityProperty:true,opacityProperty:true}))return false;
  for(let e=el;e;e=e===top?null:e.parentElement){const cs=e.ownerDocument.defaultView.getComputedStyle(e);if(cs.position==='absolute'&&cs.overflow!=='visible'){const r=box(e);if(r.width<=1&&r.height<=1)return false;}}
  return true;
 };
 const words=(el,all)=>{
  let s='';const w=el.ownerDocument.createTreeWalker(el,4);
  while(w.nextNode()){const p=w.currentNode.parentElement;if(p&&!p.closest('select,textarea,script,style')&&(all||shows(p,el)))s+=w.currentNode.data+' ';}
  return flat(s);
 };
 function nameOf(el){
  // Every visible label, because each of them is left out where it stands on the page.
  const own=[...el.labels||[]].map(l=>words(l)).filter(Boolean).join(' ');if(own)return own;
  const ids=(el.getAttribute('aria-labelledby')||'').split(/\s+/).filter(Boolean),root=el.getRootNode();
  const named=ids.map(id=>root.getElementById?.(id)).filter(Boolean).map(e=>words(e,true)).join(' '); // A page may name a field with hidden text on purpose.
  return named||flat(el.getAttribute('aria-label')||'');
 }
 function miss(kind,el){
  seen[kind]++;
  if(where.length>=12)return;
  const label=flat(el.getAttribute('title')||el.getAttribute('aria-label')||el.getAttribute('name')||'').slice(0,60);
  let host='';try{host=new URL(el.getAttribute('src')||el.getAttribute('data')||'',el.ownerDocument.baseURI).host.slice(0,80);}catch{}
  where.push({kind,label,host});
 }
 // Text of one element as a single value, whatever blocks are inside it.
 function capture(el,view,depth,shown,ws){
  const keep=buf,outer=row;buf='';row={open:true,cells:[]};
  try{kids(el,view,depth,shown,ws);return flat(buf);}finally{buf=keep;row=outer;}
 }
 const kids=(el,view,depth,shown,ws)=>{for(const c of el.childNodes)walk(c,view,depth+1,shown,ws);};
 function fill(){
  while(carry[row.cells.length]?.left>0){const c=carry[row.cells.length];c.left--;row.cells.push(c.text);}
 }
 function place(text,across,down){
  fill();
  for(let i=0;i<across;i++){
   if(down>1)carry[row.cells.length]={left:down-1,text:i?'':text};
   row.cells.push(i?'':text);
  }
 }
 function endRow(){
  fill();
  const rest=tidy(buf);buf='';
  if(row.cells.some(Boolean))put(row.cells.join('\t'),row.head>0&&!row.data);
  put(rest);
 }
 function frame(el,tag,view,depth,shown){
  let doc=null;try{doc=el.contentDocument;}catch{}
  let nested=!!doc;try{nested=nested||!!el.contentWindow;}catch{nested=true;}
  if(tag==='object'&&!nested){if(!/^image\//.test(el.type||''))kids(el,view,depth,shown,'normal');return;}
  const r=box(el);
  if(!shown||r.width<2||r.height<2||(tag==='embed'&&!el.getAttribute('src')))return;
  seen.frames++;
  if(!doc?.documentElement){miss('unreadableFrames',el);return;}
  const src=el.getAttribute('src')||el.getAttribute('data')||'';
  if(doc.readyState!=='complete'||doc.URL==='about:blank'&&src&&!/^(about|javascript):/i.test(src)&&!el.hasAttribute('srcdoc'))miss('loadingFrames',el);
  gap();
  const outer=[row,carry,term];row=null;carry=[];term=null;
  try{walk(doc.body||doc.documentElement,doc.defaultView||view,depth+1,true,'normal');}
  catch{miss('unreadableFrames',el);}
  orphan();flush();[row,carry,term]=outer;
 }
 // A term outside a list, with no answer after it, is still text on the page.
 function orphan(){if(term?.text&&!term.used){flush();put(term.text);term.used=true;}}
 // A closed component gives no access. The signs are a visible box with no children, or
 // children that the component never placed on the page. A built-in element can hold one
 // too, but an empty one may simply have a size, so there the size must be unexplained.
 // One that was given a height of its own is not noticed.
 function closed(el,cs,view){
  const r=box(el),inner=[...el.children];
  if(r.width<=1||r.height<=1)return false;
  if(inner.length)return inner.every(c=>!c.getClientRects().length&&!/^(none|contents)$/.test(view.getComputedStyle(c).display));
  if(el.localName.includes('-'))return !el.firstChild;
  if(el.textContent.trim()||!el.computedStyleMap)return false;
  const own=el.computedStyleMap(),free=k=>/^(auto|0px)$/.test(String(own.get(k)??'auto')),up=el.parentElement&&view.getComputedStyle(el.parentElement).display;
  return /^(static|relative)$/.test(cs.position)&&!/flex|grid/.test(up||'')&&free('height')&&free('min-height')&&free('aspect-ratio')
   &&['paddingTop','paddingBottom','borderTopWidth','borderBottomWidth'].every(k=>!parseFloat(cs[k]))&&cs.content==='normal'
   &&['::before','::after'].every(k=>/^(none|normal)$/.test(view.getComputedStyle(el,k).content));
 }
 function control(el,tag,shown){
  if(!shown||secret(el)){buf+=' ';return;}
  const value=tag==='select'?[...el.selectedOptions].map(o=>o.label||o.text).join(', '):el.value;
  const label=row?.open?'':nameOf(el);
  if(label){flush();put(label+'\t'+flat(value));}
  else buf+=' '+(row?.open?flat(value):value)+' ';
 }
 function walk(node,view,depth,shown,ws){
  if(limited)return;
  if(++nodes>400000||depth>3000){limited=true;return;}
  if(node.nodeType===3){
   if(!shown)return;
   const t=node.data.replace(/[\u0000-\u0008]/g,'');
   if(!/^(pre|break)/.test(ws)){buf+=t;return;}
   t.split(/\r?\n/).forEach((part,i)=>{if(i)gap();buf+=ws==='pre-line'?part:part.replace(/\t| {2,}/g,'\u0001');});
   return;
  }
  if(node.nodeType===11){kids(node,view,depth,shown,ws);return;}
  if(node.nodeType!==1)return;
  const el=node,tag=el.localName.toLowerCase();
  if(SKIP.has(tag))return;
  const cs=view.getComputedStyle(el),display=cs.display;
  if(display==='none'||cs.opacity==='0')return;
  // Text kept for screen readers only is one clipped pixel.
  if(cs.position==='absolute'&&cs.overflow!=='visible'){const r=box(el);if(r.width<=1&&r.height<=1)return;}
  const visible=cs.visibility==='visible',space=cs.whiteSpace;
  if(FRAME.has(tag))return frame(el,tag,view,depth,visible);
  if(tag==='canvas'){const r=box(el);if(visible&&r.width*r.height>=2000)seen.drawnAreas++;return;}
  if(tag==='br'||tag==='hr'){gap();return;}
  if(tag==='input'||tag==='select'||tag==='textarea')return control(el,tag,visible);
  if(cs.contentVisibility==='hidden')return;

  const role=(el.getAttribute('role')||'').toLowerCase().split(' ')[0];
  if(tag==='table'||/^(grid|treegrid|table)$/.test(role)){
   const all=Number(el.getAttribute('aria-rowcount')||0),have=all&&el.querySelectorAll('[role=row],tr').length;
   if(all===-1||all>have){seen.partialGrids++;seen.shownRows+=have;seen.totalRows+=Math.max(all,0);}
  }
  if(tag==='table'&&!row?.open){
   gap();const outer=carry;carry=[];kids(el,view,depth,visible,space);flush();carry=outer;return;
  }
  // A visible label is written beside its field, so it is not written twice.
  if(tag==='label'&&!row?.open){
   const c=el.control;
   if(c&&/^(input|select|textarea)$/.test(c.localName)&&!secret(c)&&!inCell(c)&&c.checkVisibility({visibilityProperty:true,opacityProperty:true})){
    if(el.contains(c))walk(c,view,depth+1,visible,space);
    return;
   }
  }
  if(tag==='dl'){gap();const outer=term;term=null;kids(el,view,depth,visible,space);if(term&&!term.used)put(term.text);term=outer;gap();return;}
  if(tag==='dt'&&!row?.open){flush();if(term&&!term.used)put(term.text);term={text:capture(el,view,depth,visible,space),used:false};return;}
  if(tag==='dd'&&!row?.open&&term?.text&&!el.querySelector(NESTED+',ul,ol,dl')){
   flush();put(term.text+'\t'+capture(el,view,depth,visible,space));term.used=true;return;
  }
  // A longer answer is read as a page part, so its label goes first.
  if(tag==='dd'&&!row?.open&&term?.text&&!term.used){flush();put(term.text);term.used=true;}
  if((tag==='tr'||role==='row'||display==='table-row')&&!row?.open){
   gap();const outer=row;row={cells:[],head:0,data:0,open:false};
   kids(el,view,depth,visible,space);endRow();row=outer;return;
  }
  const cell=tag==='td'||tag==='th'||/^(gridcell|cell|columnheader|rowheader)$/.test(role)||display==='table-cell';
  if(cell&&row&&!row.open){
   if(el.querySelector(NESTED)){
    // A cell that holds a table or a frame is page layout, not a value.
    endRow();const outer=row;row=null;kids(el,view,depth,visible,space);flush();
    row={...outer,cells:[],head:0,data:0};return;
   }
   const names=role==='columnheader'||el.closest('thead')||tag==='th'&&role!=='rowheader'&&el.getAttribute('scope')!=='row';
   if(names)row.head++;else row.data++;
   const text=capture(el,view,depth,visible,space);
   place(text,Math.min(Math.max(el.colSpan||1,1),200),Math.min(el.rowSpan===0?9999:el.rowSpan||1,9999));
   return;
  }
  const block=/^(block|flex|grid|table|list-item|flow-root|table-caption|table-row-group|table-header-group|table-footer-group)$/.test(display)||cell;
  if(block)gap();else if(display.startsWith('inline-'))buf+=' ';
  if(tag==='details'&&!el.open){const s=[...el.children].find(c=>c.localName==='summary');if(s)walk(s,view,depth+1,visible,space);}
  else if(tag==='slot'){const own=el.assignedNodes({flatten:true});if(own.length)for(const a of own)walk(a,view,depth+1,visible,space);else kids(el,view,depth,visible,space);}
  else if(el.shadowRoot){seen.shadowRoots++;kids(el.shadowRoot,view,depth,visible,space);}
  else{
   if(visible&&(tag.includes('-')&&el.matches(':defined')||HOSTS.has(tag))&&closed(el,cs,view)){miss('closedShadowHosts',el);if(block)gap();return;}
   kids(el,view,depth,visible,space);
  }
  if(block)gap();else if(display.startsWith('inline-'))buf+=' ';
 }
 // Every frame that can be walked to, shown or not. The browser has its own list to
 // check this against, so a frame inside a closed component is still noticed.
 function reach(root){
  let n=0;
  for(const el of root.querySelectorAll('*')){
   if(el.shadowRoot)n+=reach(el.shadowRoot);
   if(!FRAME.has(el.localName))continue;
   let doc=null,open=false;try{doc=el.contentDocument;open=!!(doc||el.contentWindow);}catch{open=true;}
   if(open||el.localName==='embed')n++;
   if(doc)n+=reach(doc);
  }
  return n;
 }
 const start=document.body||document.documentElement;
 if(start)walk(start,window,0,true,'normal');
 orphan();flush();
 return {text:lines.join('\n'),head,where,limited,reachedFrames:reach(document),...seen};
}
const LIMIT=150000;
const source=(limit=LIMIT)=>'('+reader.toString()+')('+Number(limit)+')';
const count=v=>Number.isSafeInteger(v)&&v>0?v:0;
// The page side is not trusted. Keep only the fields and types we expect.
function clean(v){
 const o=v&&typeof v==='object'?v:{},out={text:typeof o.text==='string'?o.text.slice(0,LIMIT):'',limited:o.limited===true||typeof o.text==='string'&&o.text.length>LIMIT};
 out.head=Array.isArray(o.head)?o.head.filter(i=>Number.isSafeInteger(i)&&i>=0).slice(0,5000):[];
 for(const k of ['frames','reachedFrames','unreadableFrames','loadingFrames','shadowRoots','closedShadowHosts','partialGrids','shownRows','totalRows','drawnAreas'])out[k]=count(o[k]);
 out.where=Array.isArray(o.where)?o.where.slice(0,12).map(w=>({kind:String(w?.kind||'').slice(0,24),label:String(w?.label||'').slice(0,60),host:String(w?.host||'').slice(0,80)})):[];
 return out;
}
const plural=(n,one,many)=>n+' '+(n===1?one:many);
const names=(sample,kind)=>{const s=sample.where.filter(w=>w.kind===kind).map(w=>w.label&&w.host?w.label+' ('+w.host+')':w.label||w.host).filter(Boolean);return s.length?': '+s.join(', '):'';};
// Everything that keeps a reading from being complete, in plain words. Drawings are
// not here: they are often only decoration, so each caller reports drawnAreas itself.
function gaps(sample){
 const out=[];
 if(sample.unreadableFrames)out.push(plural(sample.unreadableFrames,'frame','frames')+' could not be read'+names(sample,'unreadableFrames')+'.');
 if(sample.loadingFrames)out.push(plural(sample.loadingFrames,'frame','frames')+' had not loaded'+names(sample,'loadingFrames')+'.');
 if(sample.closedShadowHosts)out.push(plural(sample.closedShadowHosts,'closed component','closed components')+' could not be read'+names(sample,'closedShadowHosts')+'.');
 if(sample.partialGrids)out.push(sample.totalRows?'A grid shows '+sample.shownRows+' of '+sample.totalRows+' rows. Scroll it or use an export to check the rest.':'A grid has more rows than it shows. Use an export to check the rest.');
 if(sample.limited)out.push('The page is larger than the reading limit. Only the first part was read.');
 return out;
}
module.exports={LIMIT,clean,gaps,reader,source};

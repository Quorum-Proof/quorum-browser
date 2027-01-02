'use strict';
// Sends one line about each activity record to the company's own log system as it
// happens. Someone who later edits the log on this computer cannot edit that copy, so
// the two stop matching.
const fs=require('node:fs'),path=require('node:path'),crypto=require('node:crypto');
const {Refusal}=require('./managed.cjs');
// Everything that can leave. There is no field here for an address, a title, page text
// or a reason, so none of them can be sent by accident.
const line=(stream,e)=>JSON.stringify({v:1,stream,seq:e.n,ts:e.at,action:e.action,origin_sha256:e.site,head:e.digest});
// Company log systems often use a company certificate. Chromium checks it against the
// certificates this computer trusts, which Node does not do inside Electron.
const poster=(session,endpoint)=>async body=>{
 const late=new AbortController(),t=setTimeout(()=>late.abort(Error('The log system did not answer in time')),10000);
 try{
  const r=await session.fetch(endpoint,{method:'POST',body,headers:{'content-type':'application/x-ndjson'},redirect:'manual',credentials:'omit',cache:'no-store',signal:late.signal});
  if(r.status<200||r.status>=300)throw Error('The log system answered '+r.status);
 }finally{clearTimeout(t);}
};
class ActivityExport{
 constructor({config,log,dir,send,now=Date.now}){
  Object.assign(this,{config,send,now,queue:[],waiting:[],busy:false,wait:1000,error:'',broken:false});
  this.state=path.join(dir,'activity-export.json');this.outbox=path.join(dir,'activity-outbox.ndjson');
  const records=fs.readFileSync(log,'utf8').split('\n').filter(Boolean).map(l=>JSON.parse(l)),first=records[0]?.digest||'',fresh=()=>({v:1,stream:crypto.randomUUID(),first,sent:{seq:0,head:''},written:{seq:0,head:''}});
  let kept=null;
  try{kept=JSON.parse(fs.readFileSync(this.state,'utf8'));}catch(e){if(e.code!=='ENOENT')throw new Refusal('The record of what was sent to your company log system is damaged. Contact your administrator.');}
  if(kept)for(const mark of [kept.sent,kept.written]){
   if(!Number.isSafeInteger(mark?.seq)||mark.seq<0||typeof kept.stream!=='string')throw new Refusal('The record of what was sent to your company log system is damaged. Contact your administrator.');
   // An archived log starts again at another record 1. That shows up on the other side as a new
   // stream. The same record 1 with fewer records after it means the end was cut off.
   if(mark.seq>records.length&&first&&kept.first===first)throw new Refusal('The activity log on this computer is shorter than what was already sent to your company log system. Contact your administrator.');
   if(mark.seq>records.length){kept=null;break;}
   if(mark.seq&&records[mark.seq-1].digest!==mark.head)throw new Refusal('The activity log on this computer does not match what was already sent to your company log system. Contact your administrator.');
  }
  this.kept=kept||fresh();
  if(!this.kept.first)this.kept.first=first;
  for(const e of records)this.take(e);
  this.kick();
 }
 save(){const next=this.state+'.next';fs.writeFileSync(next,JSON.stringify(this.kept),{mode:0o600});fs.renameSync(next,this.state);}
 take(e){
  if(!this.kept.first)this.kept.first=e.digest;
  const text=line(this.kept.stream,e)+'\n',mark={seq:e.n,head:e.digest};
  if(this.config.outbox&&e.n>this.kept.written.seq){
   try{const fd=fs.openSync(this.outbox,'a',0o600);try{fs.writeSync(fd,text);fs.fsyncSync(fd);}finally{fs.closeSync(fd);}this.kept.written=mark;this.save();}
   catch{this.broken=true;this.error='The local outbox could not be written';}
  }
  if(this.config.endpoint&&e.n>this.kept.sent.seq)this.queue.push({mark,text,since:this.now()});
 }
 push(e){this.take(e);this.kick();}
 async kick(){
  if(this.busy||!this.queue.length)return;
  this.busy=true;clearTimeout(this.timer);
  const batch=this.queue.slice(0,200);
  try{
   await this.send(batch.map(x=>x.text).join(''));
   this.kept.sent=batch.at(-1).mark;this.save();this.queue.splice(0,batch.length);this.wait=1000;this.error='';
  }catch(e){
   this.error=String(e?.message||'The log system could not be reached').slice(0,120);
   this.timer=setTimeout(()=>this.kick(),this.wait);this.timer.unref?.();this.wait=Math.min(this.wait*2,30000);
  }finally{this.busy=false;}
  if(!this.queue.length)for(const done of this.waiting.splice(0))done(true);
  else if(!this.error)return this.kick();
 }
 // True once everything has been received on the other side, false when time runs out.
 flush(ms){
  if(!this.queue.length)return Promise.resolve(true);
  return new Promise(done=>{const t=setTimeout(()=>{this.waiting=this.waiting.filter(f=>f!==end);done(false);},ms);const end=v=>{clearTimeout(t);done(v);};this.waiting.push(end);this.kick();});
 }
 get behind(){return this.broken||this.queue.length>this.config.maxBacklog||this.queue.length>0&&this.now()-this.queue[0].since>this.config.maxDelaySeconds*1000;}
 // A policy that requires the copy stops the browser when the copy stops.
 get mustStop(){return this.config.required&&this.behind;}
 status(){return {required:this.config.required,waiting:this.queue.length,sent:Math.max(this.kept.sent.seq,this.kept.written.seq),behind:this.behind,error:this.error};}
}
// Compares the company's copy with a log taken from the computer. Returns what differs.
function checkCopy(copy,log){
 const local=new Map(log.split('\n').filter(Boolean).map(l=>JSON.parse(l)).map(e=>[e.n,e.digest])),wrong=[];
 let count=0,last=0;
 for(const l of copy.split('\n').filter(Boolean)){
  const c=JSON.parse(l);count++;
  if(c.seq>last+1&&last)wrong.push('Records '+(last+1)+' to '+(c.seq-1)+' never arrived');
  last=Math.max(last,c.seq);
  if(!local.has(c.seq))wrong.push('Record '+c.seq+' is missing from the computer');
  else if(local.get(c.seq)!==c.head)wrong.push('Record '+c.seq+' was changed on the computer');
 }
 return {records:count,wrong};
}
module.exports={ActivityExport,checkCopy,line,poster};

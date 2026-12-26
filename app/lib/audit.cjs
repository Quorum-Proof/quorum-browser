'use strict';
const fs=require('node:fs');
const {hash}=require('./policy.cjs');
const genesis='0'.repeat(64);
function verify(text) {
  let head=genesis,seq=0,policy=null;
  if(text&&!text.endsWith('\n'))throw Error('Incomplete log.');
  const tail=[];
  for(const line of text.slice(0,-1).split('\n')){
    if(!line&&text==='')continue;
    const {digest,...entry}=JSON.parse(line);
    if(entry.n!==seq+1||entry.prev!==head||hash(JSON.stringify(entry))!==digest)throw Error('Record mismatch.');
    head=digest;seq++;
    // The log remembers which policy was in force, so deleting the version file alone
    // does not make an older policy acceptable again.
    const v=entry.action==='policy.accepted'&&/^version (\d+) digest ([a-f0-9]{64})$/.exec(entry.detail);
    if(v&&(!policy||Number(v[1])>=policy.version))policy={version:Number(v[1]),digest:v[2]};
    tail.push({at:entry.at,action:entry.action,detail:entry.detail});
    if(tail.length>60)tail.shift();
  }
  return {seq,head,tail,policy};
}
class Audit {
 constructor(file) {
   this.file=file;
   if(!fs.existsSync(file)) fs.writeFileSync(file,'',{flag:'wx',mode:0o600});
   if(!fs.lstatSync(file).isFile())throw Error('A local log file is required.');
   this.length=fs.statSync(file).size;
   if(this.length>32*1024*1024)throw Error('Archive the completed log before continuing.');
   Object.assign(this,verify(fs.readFileSync(file,'utf8')));
 }
 add(action,detail='',origin=''){
   if(!/^[a-z0-9.-]{1,50}$/.test(action)||!/^[a-zA-Z0-9 _:.,-]{0,112}$/.test(detail))throw Error('Unexpected record format.');
   const entry={n:this.seq+1,at:new Date().toISOString(),action,detail,site:origin?hash(origin):'',prev:this.head};
   const digest=hash(JSON.stringify(entry)),line=JSON.stringify({...entry,digest})+'\n';
   if(this.length+line.length>32*1024*1024)throw Error('Activity limit reached.');
   const fd=fs.openSync(this.file,'a');
   try{
     if(fs.fstatSync(fd).size!==this.length)throw Error('Activity file changed.');
     if(fs.writeSync(fd,line)!==Buffer.byteLength(line))throw Error('Incomplete record.');
     fs.fsyncSync(fd);
   }finally{fs.closeSync(fd);}
   this.seq++;this.head=digest;this.length+=Buffer.byteLength(line);
   this.tail.push({at:entry.at,action,detail});if(this.tail.length>60)this.tail.shift();
   return {...entry,digest};
 }
 check(){const v=verify(fs.readFileSync(this.file,'utf8'));return v.seq===this.seq&&v.head===this.head;}
}
module.exports={Audit,verify};

'use strict';
const fs=require('node:fs'),path=require('node:path');
const {base,engines,parseList,historyURL}=require('./policy.cjs');
function profile(dir,managed){
 const file=path.join(dir,'desk.json');
 const empty={history:[],marks:[],sets:[],engine:'DuckDuckGo',policy:{...base},remember:true};
 if(managed)return {...empty,policy:managed.policy,remember:false,save(){}};
 let saved={},recovered=false;
 if(fs.existsSync(file)){
   try{
    if(fs.statSync(file).size>5242880){
      fs.renameSync(file,file+'.oversize-'+Date.now());
      recovered=true;
    }else saved=JSON.parse(fs.readFileSync(file,'utf8'));
   }catch{throw Error('Cannot read the saved browser profile. Keep the original file for recovery.');}
 }
 const list=(v,n)=>Array.isArray(v)?v.filter(i=>i&&typeof i.url==='string'&&historyURL(i.url)===i.url&&typeof i.title==='string').slice(0,n):[];
 const p={...empty,history:list(saved.history,600),marks:list(saved.marks,300),remember:saved.remember!==false,
  engine:Object.hasOwn(engines,saved.engine)?saved.engine:empty.engine,
  sets:Array.isArray(saved.sets)?saved.sets.filter(x=>x&&typeof x.name==='string'&&Array.isArray(x.tabs)).map(x=>({name:x.name,tabs:list(x.tabs,32)})).slice(0,32):[]};
 if(saved.policy){
   for(const k of ['httpsOnly','shields','readOnly','downloads','exportFiles'])if(typeof saved.policy[k]==='boolean')p.policy[k]=saved.policy[k];
   for(const k of ['allow','block']) p.policy[k]=parseList(saved.policy[k].join('\n'));
 }
 Object.defineProperty(p,'recovered',{value:recovered});
 p.save=()=>{
  const tmp=file+'.next';
  const data=JSON.stringify(p);
  if(Buffer.byteLength(data)>5242880)throw Error('Storage full. Remove old workspaces.');
  fs.writeFileSync(tmp,data,{mode:0o600});
  fs.renameSync(tmp,file);
 };
 return p;
}
module.exports=profile;

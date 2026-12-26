'use strict';
const {app,dialog}=require('electron');
const {spawn}=require('node:child_process');
const fs=require('node:fs');
const path=require('node:path');
const {hash}=require('./policy.cjs');

// The local connector is supplied by the managed product. Only the pinned
// program can run, with one of twenty-three integer inputs. No browser data,
// file names, policy claims, or strings from websites go to this process.
function proof(dir,grant,count) {
  if(!grant?.live()||!Number.isInteger(count)||count<1||count>23)throw Error('A live managed policy and 1 to 23 kits are required.');
  const bin=path.join(dir,process.platform==='win32'?'quorum-check.exe':'quorum-check');
  const stat=fs.lstatSync(bin);
  if(!stat.isFile()||stat.size>20000000||hash(fs.readFileSync(bin))!==grant.policy.connector)throw Error('Runtime integration does not match the policy.');
  return new Promise((resolve,reject)=>{
    const child=spawn(bin,[String(count)],{shell:false,windowsHide:true,stdio:['ignore','pipe','ignore'],cwd:dir,env:{HOME:app.getPath('home'),PATH:'/usr/bin:/bin:/usr/sbin:/sbin',LANG:'en_US.UTF-8'}});
    const timer=setTimeout(()=>child.kill(),55000);
    let body='';
    child.stdout.on('data',buf=>{body+=buf.toString();if(body.length>10000)child.kill();});
    child.once('error',()=>{clearTimeout(timer);reject(Error('Runtime unavailable.'));});
    child.once('close',exit=>{
      clearTimeout(timer);
      try {
        const d=JSON.parse(body);
        if(exit!==0||d.version!==1||d.verified!==true||d.quantity!==count||d.expected!==24-count||d.observed!==23-count||
           !/^j-[a-z0-9-]{6,64}$/.test(d.job)||!/^[a-f0-9]{64}$/.test(d.hash)||!grant.live())throw Error();
        resolve({job:d.job,hash:d.hash,quantity:count,expected:d.expected,observed:d.observed});
      }catch{reject(Error('Runtime did not return a verified result. No automatic retry.'));}
    });
  });
}
async function confirmProof(win,n){
 const ans=await dialog.showMessageBox(win,{type:'question',buttons:['Cancel','Run check'],defaultId:0,cancelId:0,message:'Run this exercise in QuorumProof Runtime?',detail:'The managed worker receives only the sample quantity ('+n+'). The job runs offline. No open pages or files are sent.'});
 return ans.response===1;
}
module.exports={proof,confirmProof};

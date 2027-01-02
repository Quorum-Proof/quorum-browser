'use strict';
// One command: npm run erp. Starts Quorum Browser on the sample systems, prints
// what it caught, and exits 0 only when all twelve faults are caught and three
// clean runs raise no alarm. Results and screenshots go to artifacts/erp.
const {spawn}=require('node:child_process'),fs=require('node:fs'),os=require('node:os'),path=require('node:path');
const root=path.join(__dirname,'..','..'),out=path.resolve(process.argv[2]||path.join(root,'artifacts','erp')),began=Date.now();
fs.mkdirSync(out,{recursive:true});
fs.rmSync(path.join(out,'results.json'),{force:true}); // An earlier pass must not stand in for this run.
// The browsers keep their temporary profiles in here, and it goes away at the end.
const work=fs.mkdtempSync(path.join(os.tmpdir(),'qb-'));
// The two parts share nothing, so they run at the same time.
const part=name=>new Promise(done=>{
 const child=spawn(require('electron'),['.','--qb-self-test','--qb-erp-suite','--qb-part='+name],{cwd:root,env:{...process.env,TMPDIR:work,TEMP:work,TMP:work,QB_ERP_OUT:out,QB_ERP_TRACE:'1'}});
 let text='',log='';let timer=setTimeout(()=>{
  child.kill('SIGKILL');
  // A helper process can keep the pipes open. Three seconds later the run ends without them.
  timer=setTimeout(()=>{child.stdout.destroy();child.stderr.destroy();},3000);
 },55000);
 child.stdout.on('data',b=>{text+=b;});child.stderr.on('data',b=>{log+=b;});
 child.on('close',code=>{
  clearTimeout(timer);
  const line=text.split('\n').find(l=>l.startsWith('{"ok"'));
  // A result from a process that then crashed or had to be stopped is not a pass.
  if(line){const r=JSON.parse(line);if(code!==0&&r.ok){r.ok=false;console.error('The '+name+' part reported success but ended with '+code);}return done(r);}
  console.error('The '+name+' part did not return a result. Exit '+code+'\n'+log.split('\n').filter(l=>/SELFTEST|Error|TRACE/.test(l)).slice(-8).join('\n'));done(null);
 });
});
const say=(ok,...s)=>console.log((ok?'PASS  ':'FAIL  ')+s.filter(Boolean).join('  '));
Promise.all([part('reader'),part('screens')]).then(([a,r])=>{
 fs.rmSync(work,{recursive:true,force:true,maxRetries:3});
 // The exit code is set and the process ends by itself, so no output is cut off.
 if(!a||!r){process.exitCode=1;return;}
 r.reader=a.reader;r.skipped=a.skipped||[];r.ok=a.ok&&r.ok;r.seconds=Math.round((Date.now()-began)/100)/10;
 fs.writeFileSync(path.join(out,'results.json'),JSON.stringify(r,null,1)+'\n');
 console.log('Page reader');for(const c of r.reader)say(c.ok,c.name,...(c.bad||[]));
 for(const s of r.skipped)console.log('SKIP  '+s);
 console.log('\nClean switch, three runs');for(const c of r.clean)say(c.ok&&!c.falseAlarms,'run '+c.run,c.falseAlarms+' false alarms',c.compared.cells+c.compared.fields+' values compared',...c.warnings,...c.notChecked);
 console.log('\nPlanted faults, one at a time');for(const f of r.faults){const e=f.evidence;say(f.caught&&!f.surprise.length,f.id,f.title+'.',typeof e==='string'?e:e?.reason?e.method+' stopped. '+e.reason:[e?.row,e?.column,e?.what].filter(Boolean).join(', '),...f.surprise.map(s=>'UNEXPECTED '+s));}
 console.log('\nAll twelve together');say(!r.together.missed.length&&!r.together.surprise.length,r.together.caught.length+' of 12 caught',r.together.surprise.length+' unexpected',r.together.wroteToServer+' writes reached the server',...r.together.missed.map(x=>'MISSED '+x),...r.together.surprise.map(x=>'UNEXPECTED '+x));
 console.log('\nControls, with a protection removed');for(const c of r.controls)say(c.ok,c.name);
 for(const s of r.noPicture||[])console.log('\nNo picture of '+s);
 console.log('\n'+(r.ok?'PASS':'FAIL')+'  '+r.faults.filter(f=>f.caught).length+' of 12 faults caught, '+r.clean.reduce((n,c)=>n+c.falseAlarms,0)+' false alarms in '+r.clean.length+' clean runs, '+r.reader.filter(c=>c.ok).length+' of '+r.reader.length+' reader checks, '+r.seconds+' seconds');
 process.exitCode=r.ok?0:1;
});

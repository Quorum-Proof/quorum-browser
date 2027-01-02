'use strict';
const os=require('node:os'),fs=require('node:fs'),path=require('node:path');
const meta=require('../package.json');
(async()=>{
 const {packager}=await import('@electron/packager');
 const {flipFuses,FuseVersion,FuseV1Options:F}=await import('@electron/fuses');
 const platform=process.argv[2]||process.platform,arch=process.argv[3]||process.arch;
 if(!['darwin','linux','win32'].includes(platform)||!['arm64','x64'].includes(arch))throw Error('Invalid target.');
 const dir=fs.mkdtempSync(path.join(os.tmpdir(),'qb-stage-'));
 // Chromium's sandbox helper on Linux cannot start an app from a path with a space in it.
 const out=path.resolve(process.argv[4]||'artifacts'),name=platform==='linux'?'quorum-browser':meta.productName;
 const {devDependencies,scripts,...production}=meta;
 try{
  fs.writeFileSync(path.join(dir,'package.json'),JSON.stringify(production));
  fs.cpSync('app',path.join(dir,'app'),{recursive:true});
  for(const f of ['LICENSE','NOTICE'])fs.copyFileSync(f,path.join(dir,f));
  const [folder]=await packager({dir,out,name,platform,arch,asar:true,prune:false,overwrite:false,
    appBundleId:'com.quorumproof.browser',appCategoryType:'public.app-category.productivity',
    executableName:platform==='linux'?'quorum-browser':name,appCopyright:'Copyright QuorumProof',
    icon:platform==='linux'?undefined:path.resolve('packaging/QB.'+(platform==='darwin'?'icns':'ico')),
    electronVersion:devDependencies.electron,osxSign:false,osxNotarize:false,
    win32metadata:{CompanyName:'QuorumProof',FileDescription:'Quorum Browser'},
    extendInfo:{NSHighResolutionCapable:true,CFBundleDisplayName:name}});
  if(!folder)throw Error('Use a new output directory for this build.');
  const target=path.join(folder,platform==='darwin'?name+'.app':platform==='linux'?'quorum-browser':name+'.exe');
  await flipFuses(target,{version:FuseVersion.V1,
    [F.RunAsNode]:false,[F.EnableNodeOptionsEnvironmentVariable]:false,
    [F.EnableNodeCliInspectArguments]:false,[F.OnlyLoadAppFromAsar]:true,
    [F.EnableEmbeddedAsarIntegrityValidation]:platform!=='linux'});
  for(const f of ['LICENSE','NOTICE'])fs.copyFileSync(f,path.join(folder,'QuorumBrowser-'+f+'.txt'));
  console.log(target);
 }finally{fs.rmSync(dir,{recursive:true,force:true});}
})().catch(e=>{console.error(e.message);process.exitCode=1;});

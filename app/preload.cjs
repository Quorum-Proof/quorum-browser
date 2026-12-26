'use strict';
const {contextBridge,ipcRenderer}=require('electron');
contextBridge.exposeInMainWorld('desk',Object.freeze({
  run:(cmd,arg)=>ipcRenderer.invoke('qb:command',cmd,arg),
  onState:fn=>ipcRenderer.on('qb:state',(_e,s)=>fn(s)),
  onShortcut:fn=>ipcRenderer.on('qb:shortcut',(_e,s)=>fn(s)),
  onMatches:fn=>ipcRenderer.on('qb:matches',(_e,s)=>fn(s)),
  onNotice:fn=>ipcRenderer.on('qb:notice',(_e,s)=>fn(s))
}));

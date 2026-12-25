import {spawn} from 'node:child_process';import fs from 'node:fs';import path from 'node:path';
const here=path.dirname(new URL(import.meta.url).pathname);
export async function chrome(w=1280,h=900,dpr=1){
  const port=9400+Math.floor(Math.random()*400);const prof=path.join(here,'prof-'+port);
  const p=spawn('/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',['--headless=new','--remote-debugging-port='+port,'--user-data-dir='+prof,'--use-angle=metal','--enable-gpu','--ignore-gpu-blocklist','--allow-file-access-from-files','--no-first-run','--mute-audio','--hide-scrollbars','about:blank'],{stdio:'ignore'});
  let t;for(let i=0;i<80;i++){try{const l=await(await fetch(`http://127.0.0.1:${port}/json`)).json();t=l.find(x=>x.type==='page');if(t)break}catch{}await new Promise(r=>setTimeout(r,150))}
  const ws=new WebSocket(t.webSocketDebuggerUrl);await new Promise(r=>ws.onopen=r);let id=0;const wait=new Map();const logs=[];
  ws.onmessage=m=>{const d=JSON.parse(m.data);if(d.id){wait.get(d.id)(d);wait.delete(d.id)}else if(d.method==='Runtime.consoleAPICalled')logs.push(d.params.args.map(a=>a.value??a.description).join(' '));else if(d.method==='Runtime.exceptionThrown')logs.push('EXC '+(d.params.exceptionDetails.exception?.description||d.params.exceptionDetails.text))};
  const send=(method,params={})=>new Promise(r=>{const i=++id;wait.set(i,r);ws.send(JSON.stringify({id:i,method,params}))});
  await send('Runtime.enable');await send('Page.enable');await send('Emulation.setDeviceMetricsOverride',{width:w,height:h,deviceScaleFactor:dpr,mobile:false});
  return {send,logs,nav:u=>send('Page.navigate',{url:u}),ev:async e=>{const r=await send('Runtime.evaluate',{expression:e,awaitPromise:true,returnByValue:true});if(r.result?.exceptionDetails)throw new Error(JSON.stringify(r.result.exceptionDetails).slice(0,1500));return r.result.result.value},
   shot:async(f,clip)=>{const r=await send('Page.captureScreenshot',{format:'png',...(clip?{clip:{...clip,scale:1}}:{})});fs.writeFileSync(f,Buffer.from(r.result.data,'base64'))},
   close:async()=>{try{await send('Browser.close')}catch{};p.kill();await new Promise(r=>setTimeout(r,300));fs.rmSync(prof,{recursive:true,force:true})}};
}

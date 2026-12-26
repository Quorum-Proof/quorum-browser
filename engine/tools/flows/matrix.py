#!/usr/bin/env python3
"""Repeat one offline Anvil workflow against CSV input. No shell or automatic retries."""
import argparse, concurrent.futures, copy, csv, hashlib, json, os, re, subprocess, sys, time
from pathlib import Path
NAME=re.compile(r'[A-Za-z][A-Za-z0-9_]{0,47}')
PLACEHOLDER=re.compile(r'\{\{([A-Za-z][A-Za-z0-9_]{0,47})\}\}')
def digest(data):return hashlib.sha256(data).hexdigest()
def read(path,limit):
    if not path.is_file() or path.stat().st_size>limit:raise ValueError('Missing input or size limit exceeded')
    return path.read_bytes()
def compile_jobs(source,table):
    plan=json.loads(source)
    if not isinstance(plan,dict) or not isinstance(plan.get('steps'),list) or not all(isinstance(x,dict) for x in plan['steps']):raise ValueError('Invalid plan')
    if not any(s.get('op')=='expect' for s in plan['steps']):raise ValueError('Batches require at least one expectation')
    seen=set()
    slots=[]
    for i,s in enumerate(plan['steps']):
        allowed=['value','text','contains','equals','label']
        for key,content in s.items():
            if key not in allowed and isinstance(content,str) and ('{{' in content or '}}' in content):
                raise ValueError(f'Step {i+1} does not allow a placeholder in {key}')
        for key in allowed:
            if not isinstance(s.get(key),str):continue
            if '{{' in PLACEHOLDER.sub('',s[key]) or '}}' in PLACEHOLDER.sub('',s[key]):
                raise ValueError(f'Step {i+1} has a malformed placeholder in {key}')
            names=PLACEHOLDER.findall(s[key])
            if names:
                slots.append((i,key,s[key]));seen.update(names)
    import io
    reader=csv.DictReader(io.StringIO(table.decode('utf-8-sig'),newline=''),strict=True)
    titles=reader.fieldnames
    if not titles or len(titles)!=len(set(titles)) or set(titles)!=seen or not all(NAME.fullmatch(n) for n in titles):
        raise ValueError('CSV headings must match the text placeholders exactly')
    rows=[]
    for row in reader:
        if None in row or any(v is None or len(v)>4096 for v in row.values()):raise ValueError('Malformed CSV row or oversized cell')
        rows.append(row)
        if len(rows)>64:raise ValueError('Use at most 64 rows')
    if not rows:raise ValueError('No data rows')
    def job(i):
        task=copy.deepcopy(plan)
        for index,field,template in slots:
            task['steps'][index][field]=PLACEHOLDER.sub(lambda match:rows[i][match[1]],template)
        return json.dumps(task,ensure_ascii=False,sort_keys=True).encode()
    return len(rows),job
def run_batch(binary,workflow,table,out,workers,frames):
    source=read(workflow,2*1024*1024)
    data=read(table,512*1024)
    count,make=compile_jobs(source,data)
    if frames and count>12:raise ValueError('Use at most 12 rows with --frames')
    binary=binary.resolve()
    fingerprint=digest(binary.read_bytes())
    out.mkdir(mode=0o700,exist_ok=False)
    def execute(i):
        body=make(i)
        start=time.monotonic()
        try:
            command=[binary,'run',*(['--frames'] if frames else []),'-']
            result=subprocess.run(command,input=body,capture_output=True,timeout=75)
            d=json.loads(result.stdout)
            if not isinstance(d,dict) or d.get('schema')!='anvil.run/1':raise ValueError
            ok=(result.returncode==0 and d.get('ok') is True and d.get('checks',0)>0 and
                d.get('planned')==len(d.get('steps',[])) and all(s.get('ok') is True for s in d['steps']))
            reason=None if ok else d.get('error','No completed assertions')
            raw=result.stdout
        except (subprocess.TimeoutExpired,ValueError,OSError) as e:
            reason=type(e).__name__;ok=False
            raw=json.dumps({'ok':False,'error':reason}).encode()
        name=f'case-{i+1:03}.json'
        (out/name).write_bytes(raw)
        return dict(row=i+1,ok=ok,file=name,ms=round((time.monotonic()-start)*1000),error=reason,
                    input_sha256=digest(body),receipt_sha256=digest(raw))
    with concurrent.futures.ThreadPoolExecutor(max_workers=workers) as pool:
        rows=list(pool.map(execute,range(count)))
    passed=sum(1 for r in rows if r['ok'])
    summary=dict(schema='anvil.batch/1',ok=passed==count,passed=passed,total=count,workers=workers,
                 binary_sha256=fingerprint,plan_sha256=digest(source),csv_sha256=digest(data),rows=rows)
    (out/'summary.json').write_text(json.dumps(summary,indent=2)+'\n')
    print(f'{passed} of {count} rows passed. See {out}/summary.json')
    return 0 if passed==count else 1
def main():
    os.umask(0o077)
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument('plan',type=Path);ap.add_argument('csv',type=Path);ap.add_argument('out',type=Path)
    ap.add_argument('--binary',type=Path,default=Path(__file__).resolve().with_name('anvil'))
    ap.add_argument('--workers',type=int,choices=range(1,5),default=2);ap.add_argument('--frames',action='store_true')
    args=ap.parse_args()
    try:return run_batch(args.binary,args.plan,args.csv,args.out,args.workers,args.frames)
    except (OSError,ValueError,csv.Error) as error:ap.error(str(error))
if __name__=='__main__':sys.exit(main())

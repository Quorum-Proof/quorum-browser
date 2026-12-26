"""Compare the unmodified pinned judge using a fresh loopback browser."""
from pathlib import Path
from urllib.request import urlopen
import json,os,subprocess,socket,time,sys,shutil
def main():
    binary=Path(sys.argv[1]).resolve()
    out=Path(sys.argv[2]).resolve()
    out.mkdir(mode=0o700,exist_ok=False)
    with socket.socket() as sock:
        sock.bind(('127.0.0.1',0))
        port=sock.getsockname()[1]
    if port==9222: raise RuntimeError('Reserved')
    endpoint=f'http://127.0.0.1:{port}'
    with (out/'server.log').open('w') as log:
        b=subprocess.Popen([binary,'serve','--port',str(port),'--allow-private'],stdout=log,stderr=log)
        try:
            for i in range(120):
                if b.poll() is not None:raise RuntimeError('Browser exited')
                try:
                    with urlopen(endpoint+'/json/version',timeout=0.4) as r:
                        if not json.load(r)['Browser'].startswith('Anvil/'):raise RuntimeError('Unexpected browser')
                    break
                except OSError:time.sleep(.05)
            else:raise RuntimeError('Browser did not start')
            for file in sorted(Path('tools/playwright').glob('*-check.mjs')):
                print(file,flush=True)
                subprocess.run(['node',file,endpoint],timeout=120,check=True)
            args=['tools/conformance/run','--workers',sys.argv[3] if len(sys.argv)>3 else '2','--json-out']
            with (out/'standards.log').open('w') as f:
                j=subprocess.run([*args,out/'standards.json','--cdp',endpoint],stdout=f,timeout=1100)
            print('Anvil full standards exit',j.returncode,flush=True)
            if not (out/'standards.json').is_file():raise RuntimeError('No judge report')
        finally:
            b.terminate()
            try:b.wait(5)
            except subprocess.TimeoutExpired:b.kill();b.wait()
    if os.getenv('ALSO_CHROME'):
        with (out/'chrome.log').open('w') as f:
            j=subprocess.run([*args,out/'chrome.json','--launch-chrome'],stdout=f,timeout=1100)
        print('Chrome full standards exit',j.returncode,flush=True)
        if not (out/'chrome.json').is_file():raise RuntimeError('No Chrome report')
if __name__=='__main__':main()

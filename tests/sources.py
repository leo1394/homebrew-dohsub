"""Isolated source synchronization, stable identity and subscription integration."""
import json,os,pathlib,socket,subprocess,tempfile,time,urllib.request,uuid
ROOT=pathlib.Path(__file__).resolve().parents[1]
BINARY=pathlib.Path(os.environ.get('DOHSUB_TEST_BINARY',ROOT/'target/debug/dohsub')).resolve()
def main():
 with tempfile.TemporaryDirectory(prefix='ds-src-',dir='/private/tmp' if os.uname().sysname=='Darwin' else '/tmp') as temp:
  root=pathlib.Path(temp);root.chmod(0o700);state=root/'state';state.mkdir(mode=0o700);bin=root/'bin';bin.mkdir()
  body=root/'body';body.write_text(json.dumps([{'id':1,'hostname':'8.8.8.8','port':443,'encryption':'chacha20-ietf-poly1305','password':'fixture','alias':'Same'},{'id':2,'hostname':'1.1.1.1','port':443,'encryption':'chacha20-ietf-poly1305','password':'fixture','alias':'Same'}]))
  curl=bin/'curl';curl.write_text('#!/usr/bin/env python3\nimport pathlib,os,sys\nassert "https://source.invalid/" in sys.stdin.read()\np=pathlib.Path(os.environ["SOURCE_BODY"])\nif p.with_suffix(".fail").exists():sys.exit(22)\nsys.stdout.write(p.read_text()+"\\n200")\n');curl.chmod(0o700)
  env=dict(os.environ,DOHSUB_HOME=str(state),PATH=str(bin)+':'+os.environ['PATH'],SOURCE_BODY=str(body))
  def write(p,v):p.write_text(json.dumps(v));p.chmod(0o600)
  def run(*args,code=0):
   r=subprocess.run([str(BINARY),*args],env=env,capture_output=True,text=True,timeout=20);assert r.returncode==code,(args[0],r.returncode,r.stderr);assert 'token-secret' not in r.stdout+r.stderr;return r
  with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
  write(state/'config.json',{'doh':'https://8.8.8.8/dns-query','port':port})
  source=root/'local';source.write_text('shadowsocks=9.9.9.9:443, method=chacha20-ietf-poly1305, password=fixture, tag=Same\n');source.chmod(0o600)
  run('import','--file',str(source));local=json.loads((state/'nodes.json').read_text())[0]
  run('source','add','--name','one','--url','https://source.invalid/one?token-secret','--interval','60')
  sid=json.loads(run('source','list').stdout)[0]['id'];uuid.UUID(sid)
  process=subprocess.Popen([str(BINARY),'run'],env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
  opener=urllib.request.build_opener(urllib.request.ProxyHandler({}))
  def health():return json.load(opener.open(f'http://127.0.0.1:{port}/health',timeout=3))
  def wait(predicate):
   deadline=time.monotonic()+20
   while time.monotonic()<deadline:
    try:
     value=health()
     if predicate(value):return value
    except (OSError,ValueError):pass
    time.sleep(.1)
   raise AssertionError('state did not converge')
  try:
   wait(lambda h:h['node_count']==3)
   nodes=json.loads((state/'nodes.json').read_text());assert nodes[0]==local
   ids={n['upstream_id']:n['uuid'] for n in nodes if n['source']==sid};assert len(set(n['uuid'] for n in nodes))==3
   for n in nodes:uuid.UUID(n['uuid'])
   token=(state/'token').read_text().strip();url=f'http://127.0.0.1:{port}/sub/{token}/nodes.conf'
   text=opener.open(url).read().decode();assert text.count(' · AutoIP')==3
   for n in nodes:assert 'Same · '+n['uuid'][-4:]+' · AutoIP' in text
   yaml=opener.open(url+'?format=yaml').read().decode();assert all(n['uuid'][-4:] in yaml for n in nodes)
   run('subscription','create','--name','second','--quota','1')
   accounts=json.loads(run('subscription','list').stdout);assert len(accounts)==2 and all('token' not in a and 'password' not in a for a in accounts)
   account=accounts[1]['id'];second_url=run('subscription','url',account).stdout.strip();second_text=opener.open(second_url).read().decode();assert second_text!=text and 'fixture' not in second_text and 'socks5=127.0.0.1:' in second_text
   run('subscription','revoke',account)
   try:opener.open(second_url);raise AssertionError('revoked URL was accepted')
   except urllib.error.HTTPError as error:assert error.code==404
   snapshot=(state/'nodes.json').read_bytes();body.with_suffix('.fail').touch();run('source','sync',sid,code=1);assert (state/'nodes.json').read_bytes()==snapshot
   assert json.loads(run('source','list').stdout)[0]['failures']==1
   body.with_suffix('.fail').unlink();original=body.read_text();body.write_text('bad');run('source','sync',sid,code=1);assert (state/'nodes.json').read_bytes()==snapshot
   data=json.loads(original);data.reverse();data[0]['alias']='Renamed';data[0]['password']='rotated';data[0]['hostname']='8.8.4.4';body.write_text(json.dumps(data));run('source','sync',sid)
   changed=json.loads((state/'nodes.json').read_text());assert {n['upstream_id']:n['uuid'] for n in changed if n['source']==sid}==ids
   run('source','add','--name','two','--url','https://source.invalid/two?token-secret');sid2=json.loads(run('source','list').stdout)[1]['id'];run('source','sync',sid2);wait(lambda h:h['node_count']==5)
   assert len(set(n['uuid'] for n in json.loads((state/'nodes.json').read_text())))==5
   run('remove','Same',code=1)
   private_url=root/'url';private_url.write_text('https://source.invalid/rotated?token-secret');private_url.chmod(0o600)
   run('source','set',sid,'--name','rotated','--url-file',str(private_url),'--interval','120');run('source','sync',sid)
   assert {n['upstream_id']:n['uuid'] for n in json.loads((state/'nodes.json').read_text()) if n['source']==sid}==ids
   staged=root/'staged';staged.write_text('shadowsocks=9.9.9.10:443, method=chacha20-ietf-poly1305, password=fixture, tag=Staged');staged.chmod(0o600)
   run('import','--file',str(staged));run('source','sync',sid);assert health()['node_count']==5
   stage_id=next(n['uuid'] for n in json.loads((state/'nodes.json').read_text()) if n['host']=='9.9.9.10');run('remove',stage_id)
   run('subscription','create','--name','refresh-client')
   refresh_id=json.loads(run('subscription','list').stdout)[-1]['id'];refresh_url=run('subscription','url',refresh_id).stdout.strip()
   for poll in range(4):
    if poll:time.sleep(5)
    opener.open(refresh_url,timeout=12).read()
   refreshed=json.loads(body.read_text());refreshed[0]['alias']='Manual-refresh';body.write_text(json.dumps(refreshed))
   assert 'Manual-refresh' in opener.open(refresh_url,timeout=12).read().decode(), 'irregular request did not refresh source before responding'
   run('source','remove',sid);wait(lambda h:h['node_count']==3)
   run('source','remove',sid2);wait(lambda h:h['node_count']==1);assert json.loads((state/'nodes.json').read_text())==[local]
   run('stop');process.wait(timeout=15);assert process.returncode==0
   print('PASS: automatic sync, stable UUIDs, source isolation, duplicate-name output, failed snapshot preservation, rename/credential/address updates, UUID removal guidance, source deletion, multiple metered URLs, revocation, irregular GET refresh and graceful stop')
  finally:
   if process.poll() is None:
    process.terminate();process.wait(timeout=10)
if __name__=='__main__':main()

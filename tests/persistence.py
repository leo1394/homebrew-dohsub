"""Restart a temporary daemon; never use real subscription credentials or nodes."""
import json,os,pathlib,socket,subprocess,tempfile,time,urllib.request,urllib.error
ROOT=pathlib.Path(__file__).resolve().parents[1]
BINARY=pathlib.Path(os.environ.get('DOHSUB_TEST_BINARY',ROOT/'target/debug/dohsub')).resolve()
with tempfile.TemporaryDirectory(prefix='dohsub-persistence-') as directory:
 root=pathlib.Path(directory);root.chmod(0o700);env=dict(os.environ,DOHSUB_HOME=str(root))
 def write(path,value):path.write_text(json.dumps(value));path.chmod(0o600)
 def run(*args):
  r=subprocess.run([str(BINARY),*args],env=env,capture_output=True,text=True,timeout=15)
  assert r.returncode==0,(args[0],r.stderr)
  return r.stdout.strip()
 with socket.socket() as s:s.bind(('127.0.0.1',0));port=s.getsockname()[1]
 write(root/'config.json',{'doh':'https://8.8.8.8/dns-query','port':port})
 source=root/'fixture.conf';source.write_text('shadowsocks=8.8.8.8:443, method=aes-128-gcm, password=fixture-only, tag=Fixture');source.chmod(0o600)
 run('import','--file',str(source))
 for name,quota in [('finite','1'),('unlimited','0'),('exhausted','1'),('revoked','1')]:run('subscription','create','--name',name,'--quota',quota)
 accounts=json.loads((root/'accounts.json').read_text());ids={a['name']:a['id'] for a in accounts}
 # Seed historical usage before startup, independently of networking.
 for a in accounts:
  if a['name']=='finite':a['upload']=1<<30;a['download']=123
  if a['name']=='unlimited':a['upload']=9<<30;a['download']=456
  if a['name']=='exhausted':a['upload']=1<<30
 write(root/'accounts.json',accounts)
 run('subscription','add-quota',ids['finite'],'--quota','2')
 urls={name:run('subscription','url',identity) for name,identity in ids.items()}
 run('subscription','revoke',ids['revoked'])
 snapshot=(root/'accounts.json').read_bytes();status=json.loads(run('subscription','list'))
 opener=urllib.request.build_opener(urllib.request.ProxyHandler({}))
 def get(url):
  try:
   with opener.open(url,timeout=3) as response:return response.status,response.read()
  except urllib.error.HTTPError as e:return e.code,e.read()
 def start():
  p=subprocess.Popen([str(BINARY),'run'],env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
  deadline=time.monotonic()+10
  while time.monotonic()<deadline:
   try:
    if get(urls['default'])[0]==200:return p
   except OSError:pass
   if p.poll() is not None:raise AssertionError('temporary daemon startup failed')
   time.sleep(.05)
  p.kill();p.wait();raise AssertionError('temporary daemon startup timed out')
 p=None
 try:
  p=start();before={name:get(url) for name,url in urls.items()};gateway=(root/'gateway-port.json').read_bytes()
  assert before['finite'][0]==200 and before['unlimited'][0]==200
  assert before['exhausted'][0]==403 and before['revoked'][0]==404
  for abrupt in [False,True]:
   if abrupt:p.kill()
   else:run('stop')
   p.wait(timeout=15);p=None;p=start()
   assert (root/'accounts.json').read_bytes()==snapshot
   assert json.loads(run('subscription','list'))==status
   assert (root/'gateway-port.json').read_bytes()==gateway
   assert {name:get(url) for name,url in urls.items()}==before
   for name,identity in ids.items():
    if name!='revoked':assert run('subscription','url',identity)==urls[name]
  assert all((root/name).stat().st_mode&0o777==0o600 for name in ['accounts.json','gateway-port.json','config.json','token'])
  run('stop');p.wait(timeout=15);p=None
  print('PASS: graceful restart and forced process death preserve all URLs, credentials, added quotas, unlimited quotas, usage, exhaustion, revocation and gateway port')
 finally:
  if p is not None and p.poll() is None:p.kill();p.wait(timeout=10)

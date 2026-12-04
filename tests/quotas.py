"""Private temporary state only: quota CLI units, additions and preserved usage."""
import json,os,pathlib,subprocess,tempfile
ROOT=pathlib.Path(__file__).resolve().parents[1]
BINARY=pathlib.Path(os.environ.get('DOHSUB_TEST_BINARY',ROOT/'target/debug/dohsub')).resolve()
with tempfile.TemporaryDirectory(prefix='dohsub-quota-') as directory:
 root=pathlib.Path(directory);root.chmod(0o700);env=dict(os.environ,DOHSUB_HOME=str(root))
 def run(*args,code=0):
  result=subprocess.run([str(BINARY),'subscription',*args],env=env,capture_output=True,text=True,timeout=10)
  assert result.returncode==code,(args[0],result.returncode,result.stderr)
  return result.stdout
 run('create','--name','fixture','--quota','1.5G')
 path=root/'accounts.json';accounts=json.loads(path.read_text());a=accounts[-1];identity=a['id'];assert a['quota']==3*(1<<29)
 a['upload']=10;a['download']=20;path.write_text(json.dumps(accounts));before=dict(a)
 run('add-quota',identity,'--quota','2')
 a=json.loads(path.read_text())[-1];assert a['quota']==7*(1<<29)
 for key in ['upload','download','id','token','password','enabled']:assert a[key]==before[key]
 run('quota',identity,'--quota','5G');assert json.loads(path.read_text())[-1]['quota']==5*(1<<30)
 snapshot=path.read_bytes()
 for args in [('reset',identity),('add-quota',identity),('add-quota',identity,'--quota','0'),('quota',identity,'--quota','-1'),('quota',identity,'--quota','18446744073709551615G')]:
  run(*args,code=2);assert path.read_bytes()==snapshot
 run('quota',identity,'--quota','0');snapshot=path.read_bytes();run('add-quota',identity,'--quota','1',code=1);assert path.read_bytes()==snapshot
 assert json.loads(run('list'))[-1]['upload']==10
 print('PASS: G/decimal units, additive quota, preserved usage/credentials, removed reset, overflow rejection and unlimited quota')

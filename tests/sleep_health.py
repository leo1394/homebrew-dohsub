import json,os,pathlib,socket,subprocess,tempfile,time,urllib.request,uuid
BINARY=pathlib.Path(__file__).resolve().parents[1]/'target/debug/dohsub'
with tempfile.TemporaryDirectory(prefix='dohsub-sleep-') as temp:
 root=pathlib.Path(temp);root.chmod(0o700);bin=root/'bin';bin.mkdir();curl=bin/'curl';curl.write_text('#!/bin/sh\nexit 22\n');curl.chmod(0o700)
 env=dict(os.environ,DOHSUB_HOME=str(root),PATH=str(bin)+':'+os.environ['PATH'])
 def write(name,value):p=root/name;p.write_text(json.dumps(value));p.chmod(0o600)
 with socket.socket() as s:s.bind(('127.0.0.1',0));port=s.getsockname()[1]
 write('config.json',{'port':port,'doh':'https://8.8.8.8/dns-query'})
 nodes=[{'uuid':str(uuid.uuid4()),'source':'','upstream_id':'','host':'8.8.8.8' if i<2 else f'node{i}.example.com','port':443,'options':[['method','aes-128-gcm'],['password','fixture'],['tag',f'Node{i}']],'relay':None} for i in range(13)]
 write('nodes.json',nodes);write('node-health.json',{n['uuid']:{'state':'recovering','since':int(time.time())-(121 if i>=2 else 0)} for i,n in enumerate(nodes)})
 process=subprocess.Popen([str(BINARY),'run'],env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL);op=urllib.request.build_opener(urllib.request.ProxyHandler({}));base=f'http://127.0.0.1:{port}'
 try:
  end=time.monotonic()+15
  while time.monotonic()<end:
   try:token=(root/'token').read_text().strip();url=base+'/sub/'+token+'/nodes.conf';text=op.open(url,timeout=2).read().decode();break
   except (OSError,ValueError):time.sleep(.1)
  else:raise AssertionError('temporary daemon did not start')
  assert len(text.splitlines())==13 and text.count(' · unreachable')==11
  yaml=op.open(url+'?format=yaml').read().decode();assert yaml.count('"type":"socks5"')==13 and yaml.count(' · unreachable')==11
  health=json.load(op.open(base+'/health'));assert health['node_count']==health['published_node_count']==13
  assert sum(n['health']=='unreachable' for n in health['nodes'])==11
  log=(root/'subscription-diagnostics.jsonl').read_text();assert token not in log and all(json.loads(l)['returned']==13 for l in log.splitlines())
  result=subprocess.run([str(BINARY),'stop'],env=env,capture_output=True,timeout=15);assert result.returncode==0;process.wait(timeout=15)
  print('PASS: 13 nodes retained with only 2 addresses; 11 overdue nodes marked; text/YAML/health agree; token-free audit')
 finally:
  if process.poll() is None:process.kill();process.wait()

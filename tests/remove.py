"""Exercise batch removal and the terminal picker against synthetic nodes."""
import fcntl,json,os,pathlib,pty,select,struct,subprocess,tempfile,termios,time,uuid
binary=pathlib.Path(os.environ.get('DOHSUB_TEST_BINARY',pathlib.Path(__file__).resolve().parents[1]/'target/debug/dohsub')).resolve()
with tempfile.TemporaryDirectory() as tmp:
    state=pathlib.Path(tmp);env=dict(os.environ,DOHSUB_HOME=tmp,TERM='xterm');env.pop('NO_COLOR',None)
    nodes=[dict(uuid=str(uuid.uuid4()),source='',upstream_id='',host='localhost',port=80,options=[['tag',name]],relay=None) for name in ['same','same','third']]
    path=state/'nodes.json';path.write_text(json.dumps(nodes));path.chmod(0o600)
    def run(*args,ok=True):
        p=subprocess.run([binary,*args],env=env,stdin=subprocess.DEVNULL,capture_output=True)
        assert (p.returncode==0)==ok,p.stderr
    def ids():return [n['uuid'] for n in json.loads(path.read_text())]
    original=ids()
    for bad in ['missing','same']:run('remove',original[0],bad,ok=False)
    run('remove',ok=False);assert ids()==original and not (state/'nodes.previous.json').exists()
    run('remove',original[1],'third',original[1]);assert ids()==original[:1]
    run('restore');assert ids()==original
    def pick(keys,answer=None,plain=False):
        pid,fd=pty.fork()
        if pid==0:os.execve(binary,[str(binary),'remove'],dict(env,NO_COLOR="") if plain else env)
        fcntl.ioctl(fd,termios.TIOCSWINSZ,struct.pack('HHHH',30,110,0,0))
        end=time.monotonic()+6;screen=b''
        try:
            while time.monotonic()<end:
                if select.select([fd],[],[],.1)[0]:
                    try:chunk=os.read(fd,65536)
                    except OSError:break
                    screen+=chunk
                    if answer is not None and b'[y/N]' in screen:
                        assert ids()==original
                        os.write(fd,answer);answer=None
                    if b'\x1b[6n' in chunk:os.write(fd,b'\x1b[1;1R')
                    if b'Select nodes to remove' in screen and keys:
                        os.write(fd,keys);keys=b''
                child,status=os.waitpid(pid,os.WNOHANG)
                if child:pid=0;assert os.waitstatus_to_exitcode(status)==0;return screen
            child,status=os.waitpid(pid,os.WNOHANG)
            if child:pid=0;assert os.waitstatus_to_exitcode(status)==0;return screen
            raise AssertionError('picker timed out')
        finally:
            if pid:os.kill(pid,9);os.waitpid(pid,0)
            os.close(fd)
    pick(b'\x1b');pick(b'\x03');assert ids()==original
    snapshot=(state/'nodes.previous.json').read_bytes()
    screen=pick(b'\rAAkFjfq');assert ids()==original
    assert b'Select at least one' in screen and b'[f/Space|A]' in screen
    assert all(code in screen for code in [b'\x1b[1;97;42m',b'\x1b[1;37;41m',b'\x1b[1;32m',b'\x1b[1;31m'])
    screen=pick(b'A\r',b'\n',plain=True);assert b'\x1b[1;32m' not in screen and ids()==original
    pick(b'Ff\r',b'n\n');assert ids()==original and (state/'nodes.previous.json').read_bytes()==snapshot
    pick(b' \x1b[B \r',b'yes\n');assert ids()==original[2:]
    run('restore');assert ids()==original
    print('PASS: UUID batches, duplicates, atomic validation, restore, noninteractive input, picker cancellation and multi-select')

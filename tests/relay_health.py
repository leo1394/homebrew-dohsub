#!/usr/bin/env python3
"""Real helper/daemon health propagation across short TTL and resolver outages."""
import base64
import json
import os
from pathlib import Path
import signal
import socket
import subprocess
import tempfile
import time
import urllib.request
import urllib.error
from behavior import BINARY, MOCK, write


def main():
    with tempfile.TemporaryDirectory(prefix='ds-health-', dir='/private/tmp' if os.uname().sysname == 'Darwin' else '/tmp') as tmp:
        root = Path(tmp); root.chmod(0o700)
        fakebin = root/'bin'; fakebin.mkdir()
        mock = MOCK.replace('if os.environ.get(\'TEST_DOH_FAIL\'):', "if Path(os.environ['FAIL_FLAG']).exists():").replace('3600,4)', '5,4)')
        write(fakebin/'curl', mock, 0o700)
        state = root/'state'; state.mkdir(mode=0o700)
        with socket.socket() as sock:
            sock.bind(('127.0.0.1',0)); port = sock.getsockname()[1]
        write(state/'config.json', json.dumps({'doh':'https://8.8.8.8/dns-query','port':port,'interface':'dohsub-no-such-interface'}))
        key = base64.b64encode(bytes(16)).decode()
        write(root/'node.json',json.dumps([{'id':51,'protocol':'papaya','host':'fixture.example','port':443,'alias':'Health-Test','auth':{'server_key':key,'user_key':key}}]))
        flag = root/'fail'; flag.touch()
        env = dict(os.environ, DOHSUB_HOME=str(state), PATH=str(fakebin)+':'+os.environ['PATH'], FAIL_FLAG=str(flag), TEST_DNS_LOG=str(root/'dns.log'), TEST_PUBLIC_IPV4='8.8.8.8')
        def command(*args):
            result = subprocess.run([str(BINARY),*map(str,args)],env=env,capture_output=True,timeout=20)
            assert result.returncode == 0, 'CLI failed: '+args[0]
        def status():
            with socket.socket(socket.AF_UNIX) as sock:
                sock.settimeout(2);sock.connect(str(state/'control.sock'));sock.sendall(b'"status"\n');data=b''
                while b'\n' not in data:
                    chunk=sock.recv(65536)
                    if not chunk:break
                    data+=chunk
                return json.loads(data)
        def wait(predicate, seconds=15):
            deadline=time.monotonic()+seconds
            while time.monotonic()<deadline:
                value=status()
                if predicate(value):return value
                time.sleep(.1)
            raise AssertionError('Relay health did not reach expected state')
        command('import','--file',root/'node.json')
        write(state/'autoip-health.json',json.dumps({'prior-failure':['unreachable',int(time.time())]}))
        # Foreground startup must survive unavailable DoH.
        log = open(root/'service.log','w+')
        process = subprocess.Popen([str(BINARY),'run'],env=env,stdout=log,stderr=log)
        try:
            deadline=time.monotonic()+15
            while not (state/'control.sock').exists() and time.monotonic()<deadline:
                if process.poll() is not None:
                    log.flush();log.seek(0);raise AssertionError('Isolated daemon exited: '+log.read())
                time.sleep(.05)
            assert (state/'control.sock').exists(), 'Isolated daemon startup timed out'
            wait(lambda v:v['relay_health'] and next(iter(v['relay_health'].values()))['dns_state']=='retrying')
            assert status()['published_node_count']==1 and status()['status']=='partial'
            local_http=urllib.request.build_opener(urllib.request.ProxyHandler({}))
            token=(state/'token').read_text().strip()
            url=f'http://127.0.0.1:{port}/sub/{token}/nodes.conf?format=yaml'
            with local_http.open(url,timeout=2) as response:
                assert '127.0.0.1' in response.read().decode()

            flag.unlink()
            ready=wait(lambda v:next(iter(v['relay_health'].values()))['dns_state']=='ready')
            relay=next(iter(ready['relay_health'].values()))
            assert relay['upstream']=='unverified' and relay['last_success']==0
            assert relay['recovery_state']=='ready' and relay['tcp_retry_at']==0
            assert relay['dns_revision']>=1
            with local_http.open(url,timeout=2) as response:
                assert response.headers['Content-Type']=='application/yaml; charset=utf-8'
                payload=response.read().decode()
            node=json.loads(payload.splitlines()[1].strip()[2:])
            assert node['type']=='socks5' and node['server']=='127.0.0.1' and node['udp'] is False
            assert 'auth' not in node and 'server_key' not in payload
            def rejected_request():
                with socket.create_connection(('127.0.0.1',node['port']),timeout=2) as sock:
                    def receive(n):
                        value=b''
                        while len(value)<n:
                            part=sock.recv(n-len(value));assert part;value+=part
                        return value
                    sock.sendall(b'\x05\x01\x02');assert receive(2)==b'\x05\x02'
                    user=node['username'].encode();password=node['password'].encode()
                    sock.sendall(bytes([1,len(user)])+user+bytes([len(password)])+password)
                    assert receive(2)==b'\x01\x00'
                    sock.sendall(b'\x05\x01\x00\x01\x08\x08\x08\x08\x01\xbb')
                    assert receive(10)[1]==4
            for _ in range(10):rejected_request()
            wait(lambda v:next(iter(v['relay_health'].values()))['recovery_state']=='cooldown')
            recovery=next(iter(status()['relay_health'].values()))
            assert recovery['consecutive_failures']==3 and recovery['tcp_retry_at']>0
            assert recovery['failures']['interface_failed']==3, 'Requests bypassed recovery gate'
            initial=relay['dns_expires']
            wait(lambda v:next(iter(v['relay_health'].values()))['dns_expires']>initial,10)
            flag.touch()
            outage=wait(lambda v:next(iter(v['relay_health'].values()))['dns_expires']<=time.time() and next(iter(v['relay_health'].values()))['dns_state']=='retrying',15)
            assert outage['published_node_count']==1
            assert process.poll() is None, 'DNS outage killed the service'
            flag.unlink()
            wait(lambda v:next(iter(v['relay_health'].values()))['dns_state']=='ready',15)
            # Only the fixture daemon's long-lived engine is terminated.
            children=subprocess.check_output(['ps','-axo','pid=,ppid=,comm='],text=True)
            engines=[int(fields[0]) for line in children.splitlines()
                     if len(fields:=line.strip().split(None,2))==3 and fields[1]==str(process.pid)
                     and 'dohsub-relay-' in fields[2] and '--probe' not in subprocess.run(
                         ['ps','-o','args=','-p',fields[0]],capture_output=True,text=True).stdout]
            assert len(engines)==1
            os.kill(engines[0],signal.SIGKILL)
            wait(lambda v:next(iter(v['relay_health'].values()))['upstream']=='engine_exited')
            wait(lambda v:next(iter(v['relay_health'].values()))['dns_state']=='ready'
                 and next(iter(v['relay_health'].values()))['upstream']=='unverified')
            rejected_request()  # Same gateway address and credentials reach the replacement.
            assert status()['pid']==process.pid
            assert 'prior-failure' in json.loads((state/'autoip-health.json').read_text())
            os.kill(process.pid,signal.SIGSTOP)
            try:time.sleep(32)
            finally:os.kill(process.pid,signal.SIGCONT)
            wait(lambda _: 'prior-failure' not in json.loads((state/'autoip-health.json').read_text()),25)
            wait(lambda v:next(iter(v['relay_health'].values()))['dns_state']=='ready'
                 and next(iter(v['relay_health'].values()))['upstream']=='unverified',15)
            rejected_request()
            assert status()['pid']==process.pid
            command('stop');process.wait(timeout=15)
            assert process.returncode==0
            diagnostic=state/'relay-diagnostics.jsonl'
            rows=[json.loads(line) for line in diagnostic.read_text().splitlines()]
            assert diagnostic.stat().st_mode & 0o777 == 0o600
            assert any(row['health']['dns_state']=='retrying' for row in rows)
            assert any(row['health']['dns_revision']>=1 for row in rows)
            assert any(row['health']['recovery_state']=='cooldown' for row in rows)
            assert all(row['pid']==process.pid and row['time']>0 for row in rows)
            assert token not in diagnostic.read_text() and key not in diagnostic.read_text()
            print('Relay health: cold outage visible, automatic recovery, proactive TTL refresh, stable subscription during DNS expiry, graceful stop passed')
        finally:
            if process.poll() is None:
                try:command('stop');process.wait(timeout=15)
                except Exception:process.kill();process.wait()
            log.close()


if __name__ == '__main__':
    main()

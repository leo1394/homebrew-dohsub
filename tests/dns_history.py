"""Verify persistent last-known addresses through the relay resolver entry point."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
from behavior import BINARY, MOCK, write

with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    mock = root / 'curl'
    write(mock, MOCK, 0o700)
    endpoint = 'https://8.8.8.8/dns-query'
    def configure(url):
        write(root/'config.json', json.dumps({'port': 9000, 'doh': url, 'interface': 'en0'}))
    configure(endpoint)
    env = dict(os.environ, DOHSUB_HOME=tmp, PATH=tmp+':'+os.environ['PATH'],
               TEST_DNS_LOG=str(root/'queries'), TEST_PUBLIC_IPV4='8.8.4.4')
    def lookup(host, ok=True):
        proc = subprocess.run([BINARY, '__relay-resolve', '--interface', 'en0', '--host', host],
                              env=env, capture_output=True)
        assert (proc.returncode == 0) == ok, proc.stderr
        if ok:
            return json.loads(proc.stdout)
    assert lookup('relay.example')['ips'] == ['8.8.4.4']
    write(mock, '#!/bin/sh\nexit 7\n', 0o700)
    assert lookup('relay.example') == {'ips':['8.8.4.4'],'ttl':30}
    write(root/'dns-cache.json',json.dumps({'doh':endpoint,'cache':{'native.example':{'ip':'1.1.1.1','expires':1}}}))
    assert lookup('native.example')['ips'] == ['1.1.1.1']
    lookup('other.example', False)
    configure('https://1.1.1.1/dns-query')
    lookup('relay.example', False)
    configure(endpoint)
    write(mock, MOCK.replace("negative=host.startswith('missing.')","negative=True"), 0o700)
    lookup('relay.example', False)
    write(mock, '#!/bin/sh\nexit 7\n', 0o700)
    lookup('relay.example', False)
print('Verified relay history, expired legacy cache, cold miss, resolver isolation and negative invalidation.')

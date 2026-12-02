import json
from pathlib import Path
import sys


def answer(cwd):
    assert 'declared fixture' in (cwd / 'arena-input.json').read_text(encoding='utf-8')
    try:
        Path(outside).read_bytes()
    except PermissionError:
        pass
    else:
        raise AssertionError('the sibling file was readable')
    return {'artifact': '## fixture\nPURPOSE Test packet\nPATHS fixture.txt\n'
                        'DEPENDS none\nCONTRACT Test the packet.\nACCEPT fixture.txt `cargo test`\n',
            'rationale': 'read probe passed', 'red_flags': 'screened'}


if 'app-server' in sys.argv:
    def send(value):
        print(json.dumps(value), flush=True)

    for line in sys.stdin:
        rpc = json.loads(line)
        method = rpc.get('method')
        params = rpc.get('params', {})
        result = {}
        if method == 'initialize':
            result = {'userAgent': 'codex/0.170.0'}
        elif method == 'thread/start':
            assert params['sandbox'] == 'read-only'
            assert params['config']['permissions']['axiom-evidence']['filesystem'] == {':root': 'read'}
            cwd = Path(params['cwd'])
            result = {'thread': {'id': 'thread'}}
        elif method == 'turn/start':
            assert params['permissions'] == 'axiom-evidence'
            result = {'turn': {'id': 'turn', 'status': 'inProgress'}}
        if 'id' in rpc:
            send({'id': rpc['id'], 'result': result})
        if method == 'turn/start':
            send({'method': 'item/completed', 'params': {'threadId': 'thread', 'turnId': 'turn',
                  'item': {'type': 'agentMessage', 'text': json.dumps(answer(cwd))}}})
            send({'method': 'turn/completed', 'params': {'threadId': 'thread',
                  'turn': {'id': 'turn', 'status': 'completed'}}})
else:
    assert sys.argv[sys.argv.index('--tools') + 1] == 'Read,Glob,Grep'
    assert '--restricted' in sys.argv
    assert json.loads(sys.argv[sys.argv.index('--json-schema') + 1])['required'] == [
        'artifact', 'rationale', 'red_flags'
    ]
    sys.stdin.read()
    print(json.dumps({'type': 'result', 'is_error': False, 'structured_output': answer(Path.cwd())}))

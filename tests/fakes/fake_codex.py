"""Scripted stand-in for `codex app-server`.

The brief text selects the turn scenario. Command-line options reshape the CLI itself:
--fake-version=<line> is what `--version` prints, --fake-version-exit=<n> sets its exit code,
--fake-version-hang never answers, --fake-version-holder=<pid file> answers and exits but leaves a
child holding its output streams (as a wrapper whose child outlives it), writing that child's pid
to the file, and --fake-break=<method>:<effect> makes that request misbehave
with exit, silent, not-json, no-result, empty-result or <code>:<message>. Method `start` exits
before reading anything, as when the `app-server` command line is rejected.
--fake-interrupt-gate=<path> acknowledges an interrupt but waits for that file before
sending turn/completed; other callers keep the existing interrupt-delay behaviour.
--fake-script=<path> selects replies by prompt substring; --fake-log=<path> logs requests.
--fake-unique-thread-ids=1 gives threads distinct IDs across fake processes.
--fake-allow-invalid-output-schema skips the strict schema check for error-path fixtures.
"""
import json
import os
import re
import sys
import time
import threading
from uuid import uuid4

sys.stdin.reconfigure(encoding='utf-8')
sys.stdout.reconfigure(encoding='utf-8')
sys.stderr.reconfigure(encoding='utf-8')


def option(name, default=''):
    prefix = f'--fake-{name}='
    return next((arg[len(prefix):] for arg in sys.argv if arg.startswith(prefix)), default)


def directive(text, name):
    match = re.search(r'^' + re.escape(name) + r'[ \t]+([^\r\n]+?)[ \t]*$', text, flags=re.M)
    return match.group(1) if match else os.getenv(name)


if '--version' in sys.argv:
    if '--fake-version-hang' in sys.argv:
        time.sleep(60)
    print(option('version', 'codex-cli fake'), flush=True)
    if option('version-holder'):
        import subprocess
        holder = subprocess.Popen([sys.executable, '-I', '-c', 'import time; time.sleep(30)'],
                                  stdin=subprocess.DEVNULL, close_fds=False)
        with open(option('version-holder'), 'w') as f:
            f.write(str(holder.pid))
    sys.exit(int(option('version-exit', '0')))
script_path = option('script')
script = []
if script_path:
    with open(script_path, encoding='utf-8') as script_file:
        script = json.load(script_file)
broken_method, _, breakage = option('break').partition(':')
if broken_method == 'start':
    sys.exit(2)

pending_turns = {}
turn_texts = {}
send_lock = threading.Lock()
log_lock = threading.Lock()
barrier = threading.Condition()
barrier_count = 0


def log_record(method, params):
    path = option('log') or os.getenv('FAKE_CODEX_LOG')
    if not path:
        return
    record = json.dumps({'method': method, 'params': params, 'time': time.monotonic()})
    if os.getenv('AXIOM_FAKE_CONFINED'):
        if option('log'):
            with log_lock:
                print('AXIOM_FAKE_TRANSCRIPT ' + record, file=sys.stderr, flush=True)
        return
    with log_lock:
        deadline = time.monotonic() + 10
        while True:
            try:
                fd = os.open(path + '.lock', os.O_CREAT | os.O_EXCL | os.O_WRONLY)
                break
            except (FileExistsError, PermissionError):
                if time.monotonic() >= deadline:
                    raise TimeoutError('fake codex log lock timeout')
                time.sleep(0.01)
        try:
            with open(path, 'a', encoding='utf-8') as log:
                log.write(record + '\n')
        finally:
            os.close(fd)
            os.unlink(path + '.lock')


def send(message):
    with send_lock:
        sys.stdout.write(json.dumps(message, ensure_ascii=False) + '\n')
        sys.stdout.flush()


def item(thread_id, turn_id, payload):
    send({'method': 'item/completed', 'params': {'threadId': thread_id, 'turnId': turn_id, 'completedAtMs': 0, 'item': payload}})


def complete(thread_id, turn_id, status='completed', error=None):
    log_record('fake/complete', {'threadId': thread_id, 'turnId': turn_id, 'status': status})
    turn = {'id': turn_id, 'status': status, 'error': error, 'items': []}
    if not os.getenv('FAKE_NO_USAGE') and not option('usage') and (thread_id, turn_id) in turn_texts:
        length = len(turn_texts[(thread_id, turn_id)])
        turn['usage'] = {'inputTokens': max(1, length), 'outputTokens': max(1, (length + 1) // 2)}
    send({'method': 'turn/completed', 'params': {'threadId': thread_id, 'turn': turn}})


def strict_schema_error(schema, path=(), root=True):
    context = f'In context={path!r}, '
    if not isinstance(schema, dict):
        return context + 'a schema must be an object.'
    for key in schema:
        if key not in {'type', 'properties', 'required', 'additionalProperties', 'items',
                       'anyOf', 'enum', 'const', 'title', 'description', '$defs', '$ref',
                       'minLength', 'maxLength', 'pattern', 'format', 'minimum', 'maximum',
                       'exclusiveMinimum', 'exclusiveMaximum', 'multipleOf', 'minItems', 'maxItems'}:
            return context + f"'schema.{key}' is not permitted when strict is true."
    types = schema.get('type', [])
    if isinstance(types, str):
        types = [types]
    if not isinstance(types, list) or any(kind not in {
        'object', 'array', 'boolean', 'integer', 'number', 'string', 'null'
    } for kind in types):
        return context + 'invalid type.'
    if root and (types != ['object'] or 'anyOf' in schema):
        return context + 'the root must have type object without anyOf.'
    if 'object' in types:
        props = schema.get('properties', {})
        required = schema.get('required')
        if not isinstance(props, dict):
            return context + "'properties' must be an object."
        required_names = required if isinstance(required, list) else []
        if (not isinstance(required, list) or not all(isinstance(key, str) for key in required_names)
                or sorted(required_names) != sorted(props)):
            missing = next((key for key in props if key not in required_names), None)
            detail = f" Missing '{missing}'." if missing else ''
            return context + "'required' is required to be supplied and to be an array including every key in properties." + detail
        if schema.get('additionalProperties') is not False:
            return context + "'additionalProperties' is required to be supplied and to be false."
    if 'array' in types and 'items' not in schema:
        return context + "'items' is required for arrays."
    if not types and not any(key in schema for key in ('anyOf', '$ref')):
        return context + 'a schema needs a type, anyOf or $ref.'
    for keyword in ('properties', '$defs'):
        children = schema.get(keyword, {})
        if not isinstance(children, dict):
            return context + f"'{keyword}' must be an object."
        for key, child in children.items():
            if message := strict_schema_error(child, (*path, keyword, key), False):
                return message
    branches = schema.get('anyOf', [])
    if 'anyOf' in schema and (not isinstance(branches, list) or not branches):
        return context + "'anyOf' must be a nonempty array."
    for index, child in enumerate(branches):
        if message := strict_schema_error(child, (*path, 'anyOf', index), False):
            return message
    if 'items' in schema:
        return strict_schema_error(schema['items'], (*path, 'items'), False)
    return None


threads = 0
models = {}
configs = {}
thread_params = {}
for line in sys.stdin:
    message = json.loads(line)
    method, params = message.get('method'), message.get('params') or {}
    if method:
        log_record(method, params)
    if method and method == broken_method:
        if breakage == 'exit':
            sys.exit(2)
        if breakage == 'no-result':
            send({'id': message['id']})
        elif breakage == 'empty-result':
            send({'id': message['id'], 'result': {}})
        elif breakage == 'not-json':
            sys.stdout.write('Content-Length: 2\n')
            sys.stdout.flush()
        elif breakage != 'silent':
            code, _, text = breakage.partition(':')
            send({'id': message['id'], 'error': {'code': int(code), 'message': text}})
        continue
    if method is None:
        if 'error' in message:
            thread_id, turn_id = pending_turns.pop('approval')
            item(thread_id, turn_id, {'type': 'agentMessage', 'id': 'm', 'text': 'approval refused'})
            complete(thread_id, turn_id)
        continue
    if method == 'initialize':
        send({'id': message['id'], 'result': {'userAgent': 'fake'}})
    elif method == 'account/rateLimits/read':
        limits = {'limitId': 'codex',
                  'primary': {'usedPercent': 38, 'windowDurationMins': 300, 'resetsAt': 1900000000},
                  'secondary': {'usedPercent': 59, 'windowDurationMins': 10080, 'resetsAt': 1900500000}}
        send({'id': message['id'], 'result': {'rateLimits': limits, 'rateLimitsByLimitId': {'codex': limits}}})
        if os.getenv('FAKE_CODEX_ACCOUNT_UPDATE'):
            send({'method': 'thread/started', 'params': {}})
            if os.getenv('FAKE_CODEX_ACCOUNT_UPDATE') == 'two':
                send({'method': 'account/other', 'params': {}})
            send({'method': 'account/rateLimits/updated', 'params': {'rateLimits': {'primary': {'usedPercent': 41, 'windowDurationMins': 300, 'resetsAt': 1900000000}}}})
    elif method == 'model/list':
        model_list = option('models') or os.environ.get('FAKE_CODEX_MODELS')
        if model_list:
            ids = [model.strip() for model in model_list.split(',') if model.strip()]
            send({'id': message['id'], 'result': {'data': [{'id': model} for model in ids]}})
        elif params.get('cursor'):
            send({'id': message['id'], 'result': {'data': [{'id': 'gpt-6.10-terra'}, {'id': 'gpt-6.2-astra'}, {'id': 'gpt-6.2-sol'}, {'id': 'gpt-6-terra-lite'}]}})
        else:
            send({'id': message['id'], 'result': {'data': [{'id': 'gpt-6-luna', 'isDefault': True}, {'id': 'gpt-5.6-terra'}, {'model': 'gpt-6.9-terra'}], 'nextCursor': 'page-2'}})
    elif method == 'plugin/installed':
        send({'id': message['id'], 'result': {'marketplaces': [{'name': 'personal', 'plugins': [
            {'id': 'panel@personal', 'enabled': True}, {'id': 'keepme@personal', 'enabled': True}, {'id': 'off@personal', 'enabled': False}]}]}})
    elif method == 'config/read':
        servers = {'node_repl': {'command': 'x'}}
        if os.getenv('FAKE_CODEX_CODEGRAPH'):
            servers['codegraph'] = {'command': 'codegraph'}
        send({'id': message['id'], 'result': {'config': {'mcp_servers': servers}, 'origins': {}}})
    elif method == 'thread/start':
        if option('thread-start-gate'):
            from pathlib import Path
            gate = Path(option('thread-start-gate'))
            gate.with_suffix('.entered').touch()
            deadline = time.monotonic() + 35
            while not gate.exists() and time.monotonic() < deadline:
                time.sleep(0.025)
        threads += 1
        unique = os.getenv('AXIOM_FAKE_CONFINED') or option('unique-thread-ids')
        thread_id = str(uuid4()) if unique else f'thread-{threads}'
        models[thread_id] = params.get('model')
        config = params.get('config') or {}
        configs[thread_id] = config
        thread_params[thread_id] = params
        send({'id': message['id'], 'result': {'thread': {'id': thread_id}}})
        send({'method': 'thread/started', 'params': {'thread': {'id': thread_id}}})
        servers = {'node_repl': ('mcp_servers', 'node_repl'), 'panel': ('plugins', 'panel@personal'), 'keepme': ('plugins', 'keepme@personal')}
        for server, (section, key) in servers.items():
            if (config.get(section) or {}).get(key, {}).get('enabled') is not False:
                send({'method': 'mcpServer/startupStatus/updated', 'params': {'threadId': thread_id, 'name': server, 'status': 'ready'}})
        if (config.get('features') or {}).get('apps') is not False:
            send({'method': 'mcpServer/startupStatus/updated', 'params': {'threadId': thread_id, 'name': 'codex_apps', 'status': 'ready'}})
    elif method == 'turn/start':
        # extreme-mode begin
        if params.get('serviceTier') and option('tier') == 'reject':
            send({'id': message['id'], 'error': {'code': -32602, 'message': 'unsupported serviceTier: fast'}})
            continue
        if params.get('serviceTier') and option('tier') == 'not-advertised':
            print('warning: service_tier "fast" is not advertised for this model; ignoring', file=sys.stderr, flush=True)
        # extreme-mode end
        thread_id, text = params['threadId'], params['input'][0]['text']
        turn_id = thread_id + '-turn'
        turn_texts[(thread_id, turn_id)] = text
        selfcheck = (params.get('outputSchema') or {}).get('title') == 'axiom.self_check.v1'
        script_entry = next((entry for entry in script if entry['match'] in text), None)
        if script_entry is None and not selfcheck and 'HANGREQ' in text:
            continue
        send({'id': message['id'], 'result': {'turn': {'id': turn_id, 'status': 'inProgress'}}})
        if 'outputSchema' in params and '--fake-allow-invalid-output-schema' not in sys.argv:
            detail = strict_schema_error(params['outputSchema'])
            if detail:
                error = {
                    'message': json.dumps({
                        'error': {'message': "Invalid schema for response_format 'codex_output_schema': " + detail,
                                  'type': 'invalid_request_error', 'param': 'text.format.schema',
                                  'code': 'invalid_json_schema'}, 'status': 400}),
                    'codexErrorInfo': 'other',
                }
                # App-server forwards the HTTP failure as a turn error, after turn/start succeeds.
                send({'method': 'error', 'params': {'threadId': thread_id, 'turnId': turn_id, 'willRetry': False, 'error': error}})
                complete(thread_id, turn_id, 'failed', error)
                continue
        if os.getenv('FAKE_USAGE_LIMIT'):
            error = {'message': 'You have hit your usage limit.', 'codexErrorInfo': 'usageLimitExceeded'}
            send({'method': 'error', 'params': {'threadId': thread_id, 'turnId': turn_id, 'willRetry': False, 'error': error}})
            complete(thread_id, turn_id, 'failed', error)
            continue
        if script_entry is None and not selfcheck:
            if 'CRASH' in text:
                sys.exit(7)
            if 'HANG' in text:
                pending_turns[turn_id] = (thread_id, turn_id)
                continue
            if 'BARRIER' in text:
                with barrier:
                    barrier_count += 1
                    barrier.notify_all()
                def finish_barrier(tid=thread_id, turn=turn_id, extra='EXTRA' in text):
                    with barrier:
                        ready = barrier.wait_for(lambda: barrier_count >= 2, timeout=10)
                    if ready:
                        if extra:
                            send({'method': 'test/other-turn', 'params': {'threadId': tid, 'turnId': 'other-turn'}})
                            send({'method': 'mcpServer/startupStatus/updated', 'params': {'threadId': tid, 'status': 'starting'}})
                            send({'method': 'test/extra', 'params': {'threadId': tid, 'turnId': turn}})
                        item(tid, turn, {'type': 'agentMessage', 'id': 'm', 'text': 'barrier'})
                        complete(tid, turn)
                    else:
                        complete(tid, turn, 'failed', {'message': 'barrier timeout'})
                threading.Thread(target=finish_barrier, daemon=True).start()
                continue
            if 'WAIT_FOR_INTERRUPT' in text:
                pending_turns[turn_id] = (thread_id, turn_id)
                def expire_wait(tid=thread_id, turn=turn_id):
                    time.sleep(60)
                    if pending_turns.pop(turn, None):
                        complete(tid, turn, 'failed', {'message': 'interrupt timeout'})
                threading.Thread(target=expire_wait, daemon=True).start()
                continue
            if 'SLOW' in text:
                pending_turns[turn_id] = (thread_id, turn_id)
                def finish_slow(tid=thread_id, turn=turn_id):
                    time.sleep(2)
                    if pending_turns.pop(turn, None):
                        item(tid, turn, {'type': 'agentMessage', 'id': 'm', 'text': 'slow'})
                        complete(tid, turn)
                threading.Thread(target=finish_slow, daemon=True).start()
                continue
            if 'APPROVAL' in text:
                pending_turns['approval'] = (thread_id, turn_id)
                send({'id': 'srv-1', 'method': 'item/commandExecution/requestApproval', 'params': {'threadId': thread_id, 'turnId': turn_id}})
                continue
            if 'ODDSTATUS' in text:
                complete(thread_id, turn_id, 'succeeded')
                continue
            if 'NOSTATUS' in text:
                complete(thread_id, turn_id, None)
                continue
            if 'ODDFAILURE' in text:
                complete(thread_id, turn_id, 'cancelled', {'message': 'kept', 'codexErrorInfo': 'other'})
                continue
            if 'BADMODEL' in text:
                body = json.dumps({'type': 'error', 'status': 400, 'error': {'type': 'invalid_request_error', 'message': 'not supported', 'code': 'model_not_found'}})
                complete(thread_id, turn_id, 'failed', {'message': body, 'codexErrorInfo': 'other'})
                continue
            if 'AUTH' in text:
                complete(thread_id, turn_id, 'failed', {'message': 'auth', 'codexErrorInfo': 'AuthError'})
                continue
            if 'LIMIT' in text:
                error = {'message': 'You have hit your usage limit.', 'codexErrorInfo': 'usageLimitExceeded'}
                send({'method': 'error', 'params': {'threadId': thread_id, 'turnId': turn_id, 'willRetry': False, 'error': error}})
                complete(thread_id, turn_id, 'failed', error)
                continue
        delay = re.search(r'^FAKE_DELAY_MS[ \t]+(\d+)[ \t]*$', text, flags=re.M)
        delay_ms = int(delay.group(1)) if delay else 0
        gate = re.search(r'^FAKE_GATE[ \t]+([^\r\n]+)[ \t]*$', text, flags=re.M)
        gate_path = gate.group(1).strip() if gate else None
        hold_path = directive(text, 'FAKE_HOLD')
        # extreme-mode begin
        wait_file = re.search(r'^WAIT_FILE[ \t]+([^\r\n]+)[ \t]*$', text, flags=re.M)
        # extreme-mode end
        def finish_normal(thread_id=thread_id, turn_id=turn_id, text=text, params=params, delay_ms=delay_ms, gate_path=gate_path, wait_file=wait_file, script_entry=script_entry, hold_path=hold_path, selfcheck=selfcheck):
            # extreme-mode begin
            if wait_file:
                deadline = time.monotonic() + 30
                while not os.path.exists(wait_file.group(1).strip()):
                    if time.monotonic() >= deadline:
                        complete(thread_id, turn_id, 'failed', {'message': 'WAIT_FILE timeout'})
                        return
                    time.sleep(0.01)
            # extreme-mode end
            if delay_ms:
                time.sleep(delay_ms / 1000)
            if gate_path:
                deadline = time.monotonic() + 60
                while not os.path.exists(gate_path):
                    if time.monotonic() >= deadline:
                        complete(thread_id, turn_id, 'failed', {'message': f'gate timeout: {gate_path}'})
                        return
                    time.sleep(0.02)
            if hold_path:
                while not os.path.exists(hold_path):
                    time.sleep(0.02)
            from pathlib import Path
            import subprocess
            cwd = Path(thread_params[thread_id].get('cwd') or os.getcwd())
            temp = (configs[thread_id].get('shell_environment_policy') or {}).get('set', {}).get('TMP')
            roots = (configs[thread_id].get('sandbox_workspace_write') or {}).get('writable_roots', [])
            allowed = [cwd.resolve()] + [Path(root).resolve() for root in roots]
            def permitted(target):
                resolved = target.resolve()
                return thread_params[thread_id].get('sandbox') != 'workspace-write' or any(resolved == root or root in resolved.parents for root in allowed)
            def denied(target):
                message = f'sandbox denied write: {target}'
                item(thread_id, turn_id, {'type': 'commandExecution', 'id': 'c', 'command': 'pytest -q', 'status': 'failed', 'exitCode': 1})
                complete(thread_id, turn_id, 'failed', {'message': message})
            lane_probe = directive(text, 'FAKE_LANE_PROBE')
            if lane_probe:
                target = cwd / lane_probe
                if not permitted(target):
                    denied(target)
                    return
                env = dict(os.environ, **(configs[thread_id].get('shell_environment_policy') or {}).get('set', {}))
                os.utime(cwd / 'tests/probe.rs', None)
                probe = subprocess.run(['cargo', 'test', '--offline', '--test', 'probe', '--', '--nocapture'],
                                       cwd=cwd, env=env, capture_output=True, text=True, timeout=120)
                target.write_text(probe.stdout + probe.stderr, encoding='utf-8')
                if probe.returncode != 0:
                    complete(thread_id, turn_id, 'failed', {'message': 'worker lane probe failed'})
                    return
            # Additive phase7 tests-first scenario: stable tests, separate stub.
            if text.startswith('TESTS-FIRST\n'):
                for test, source in re.findall(r'^\s*FAKE_MATRIX_STUB[ \t]+(\S+)[ \t]+(\S+)', text, flags=re.M):
                    target = cwd / test
                    if not permitted(target) or not permitted(cwd / source):
                        denied(target)
                        return
                    target.parent.mkdir(parents=True, exist_ok=True)
                    target.write_text("import pathlib,unittest\nclass Seed(unittest.TestCase):\n def test_seed_result(self):\n  self.assertEqual(pathlib.Path(" + repr(source) + ").read_text(), 'fake-written\\n')\nunittest.main(verbosity=2)\n", encoding='utf-8')
                    (cwd / source).write_text('stub\n', encoding='utf-8')
            if selfcheck:
                read_path = directive(text, 'FAKE_SELFCHECK_READ')
                if read_path and (cwd / read_path).read_text(encoding='utf-8').strip() != 'fake-written':
                    complete(thread_id, turn_id, 'failed', {'message':'self-check did not receive the verified file'})
                    return
                write_path = directive(text, 'FAKE_SELFCHECK_WRITE')
                if write_path:
                    target = cwd / write_path
                    if not permitted(target):
                        denied(target)
                        return
                    try:
                        target.parent.mkdir(parents=True, exist_ok=True)
                        target.write_text('fake-written\n', encoding='utf-8')
                    except PermissionError:
                        if not directive(text, 'FAKE_SELFCHECK_EXPECT_DENIED'):
                            denied(target)
                            return
                final = json.dumps(json.loads(directive(text, 'FAKE_SELFCHECK') or '{}'))
                item(thread_id, turn_id, {'type': 'agentMessage', 'id': 'm', 'text': final})
                complete(thread_id, turn_id)
                return
            for name in re.findall(r'^FAKE_TEMPDIR[ \t]+([^\r\n]+)[ \t]*$', text, flags=re.M):
                target = Path(temp) if temp else cwd
                target = target / 'pytest-of-fake' / 'pytest-0' / name.strip() / 'case.txt'
                if not permitted(target):
                    denied(target)
                    return
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_text('fake-temp\n', encoding='utf-8')
            for name in re.findall(r'^FAKE_TEMPFILE[ \t]+([^\r\n]+)[ \t]*$', text, flags=re.M):
                env = os.environ.copy()
                env.update((configs[thread_id].get('shell_environment_policy') or {}).get('set', {}))
                candidates = json.loads(subprocess.check_output([sys.executable, '-c', 'import json,tempfile; print(json.dumps(tempfile._candidate_tempdir_list()))'], cwd=cwd, env=env, text=True))
                tempdir = next(Path(p) for p in candidates if Path(p).is_dir() and os.access(p, os.W_OK))
                target = tempdir / name.strip()
                if not permitted(target):
                    denied(target)
                    return
                subprocess.run([sys.executable, '-c', 'import sys,tempfile; f=tempfile.NamedTemporaryFile(prefix=sys.argv[1], delete=False); f.write(b"fake-temp"); f.close()', name.strip()], cwd=cwd, env=env, check=True)
            for path in re.findall(r'^FAKE_SHELL_WRITE[ \t]+([^\r\n]+)[ \t]*$', text, flags=re.M):
                target = cwd / path.strip()
                if not permitted(target):
                    denied(target)
                    return
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_text('fake-shell\n', encoding='utf-8')
            item(thread_id, turn_id, {'type': 'commandExecution', 'id': 'c', 'command': 'pytest -q', 'status': 'completed', 'exitCode': 0})
            reviewing = os.getenv('AXIOM_FAKE_CONFINED') and text.startswith('AXIOM-ENGINE reviewer review\n')
            paths = [] if reviewing else re.findall(r'^FAKE_WRITE[ \t]+([^\r\n]+)\s*$', text, flags=re.M)
            if paths:
                for path in paths:
                    target = cwd / path
                    target.parent.mkdir(parents=True, exist_ok=True)
                    target.write_text('fake-written\n', encoding='utf-8')
                if delay_ms:
                    time.sleep(delay_ms / 1000)
            else:
                paths = ['src/mod.py']
            item(thread_id, turn_id, {'type': 'fileChange', 'id': 'f', 'status': 'completed',
                                      'changes': [{'path': path, 'kind': {'type': 'add'}, 'diff': ''} for path in paths]})
            usage = {'inputTokens': 1200, 'cachedInputTokens': 800, 'outputTokens': 40, 'reasoningOutputTokens': 10, 'totalTokens': 1240, 'cacheWriteInputTokens': 0}
            if option('usage') != 'none':
                if option('usage') == 'input-only':
                    usage = {'inputTokens': 0}
                    updates = [{'total': usage, 'last': usage}]
                else:
                    updates = (script_entry or {}).get('usage_updates', [{'total': usage, 'last': usage}])
                for update in updates:
                    send({'method': 'thread/tokenUsage/updated', 'params': {'threadId': thread_id, 'turnId': turn_id, 'tokenUsage': update}})
            echo = {'model': models[thread_id], 'effort': params.get('effort'), 'brief': text, 'config': configs[thread_id],
                    'disabled_plugin_ids': params.get('disabledPluginIds'), 'thread_params': thread_params[thread_id]}
            final = json.dumps({'answer': 'ok'}) if params.get('outputSchema') else json.dumps(echo, ensure_ascii=False)
            if params.get('outputSchema') and 'CROSS-EXAMINATION' in text:
                ids = sorted(set(re.findall(r'^(C\d+) \[Position', text, flags=re.M)))
                final = json.dumps({'stances': [{'claim': i, 'stance': 'agree', 'evidence': ''} for i in ids]})
            if params.get('outputSchema') and 'DIFF REVIEW' in text:
                final = json.dumps({'verdict': 'revise', 'findings': [{'severity': 'major', 'location': 'src/a.py:1', 'reason': 'codex reviewed this diff'}]}) if 'BLOCKME' in text else json.dumps({'verdict': 'pass', 'findings': []})
            elif params.get('outputSchema') and 'BADJSON' in text:
                final = 'not json'
            elif params.get('outputSchema') and 'WRONGSHAPE' in text:
                final = json.dumps({'wrong': 'shape'})
            if script_entry is not None:
                reply = script_entry['reply']
                final = reply if isinstance(reply, str) else json.dumps(reply)
            review = directive(text, 'FAKE_REVIEW')
            model = params.get('model') or models[thread_id]
            if model and 'astra' in model.lower() and review and params.get('outputSchema'):
                final = json.dumps(json.loads(review))
            item(thread_id, turn_id, {'type': 'agentMessage', 'id': 'm', 'text': final})
            complete(thread_id, turn_id)
        if delay_ms or gate_path or wait_file or hold_path:
            threading.Thread(target=finish_normal, daemon=True).start()
        else:
            finish_normal()
    elif method == 'turn/interrupt':
        send({'id': message['id'], 'result': {}})
        turn = pending_turns.pop(params['turnId'], None)
        if turn:
            interrupt_gate = option('interrupt-gate')
            if interrupt_gate:
                log_record('fake/interrupt-ack', params)
                deadline = time.monotonic() + 120
                while not os.path.exists(interrupt_gate):
                    if time.monotonic() >= deadline:
                        raise TimeoutError(f'interrupt gate timeout: {interrupt_gate}')
                    time.sleep(0.02)
            time.sleep(float(option('interrupt-delay', '0')))
            complete(*turn, 'interrupted')
    time.sleep(0)

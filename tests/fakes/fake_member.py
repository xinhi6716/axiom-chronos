"""Stand-in for a council member: `claude -p` for Fable (it sees --strict-mcp-config), `agy` for Argon.

--fake-log=<path> appends one JSON line per call. --fake-script=<path> selects answers by prompt substring.
--fake-scenario=<a,b,...> scripts the call:
quota, crash, garbage, wrong-shape, no-usage, unpriced, r1-near-cap, r1-over-cap, r2-over-cap,
r2-garbage, r2-quota, result-only, disagree, disagree-bare, hang, shape-top, shape-object, huge, argon-tokens,
empty-response (agy: success with an empty response), prose (Fable: a reply with no JSON),
empty-items (after a refused read, a valid but empty `{"items":[]}` with the refusal on record).
A prompt line `READ-EVIDENCE <path>` reads that file under the CLI's own confinement (see may_read);
in a research investigation (its prompt carries `Findings schema:`) the answer is one finding.
"""
import json
import os
import re
import sys
import time

sys.stdin.reconfigure(encoding='utf-8')
sys.stdout.reconfigure(encoding='utf-8')
sys.stderr.reconfigure(encoding='utf-8')


def option(name, default=''):
    prefix = f'--fake-{name}='
    return next((arg[len(prefix):] for arg in sys.argv if arg.startswith(prefix)), default)


scenario = set(filter(None, option('scenario').split(',')))
argv = [arg for arg in sys.argv[1:] if not arg.startswith('--fake-')]
is_fable = '--strict-mcp-config' in argv
role = 'fable' if is_fable else 'argon'
agy_stream = not is_fable and '--input-format' in argv
if is_fable:
    prompt = sys.stdin.read()
elif agy_stream:
    message = json.loads(sys.stdin.readline())
    if message.get('event') != 'user':
        print(json.dumps({'event': 'result', 'result': {'status': 'ERROR', 'response': '', 'error': 'stream input message is missing the "event" field'}}))
        sys.exit(0)
    prompt = message['message']['content'][0]['text']
else:
    prompt = argv[-1]


def agy_out(envelope):
    """agy prints the envelope itself, or wraps it in a result event on stream-json."""
    print(json.dumps({'event': 'result', 'result': envelope} if agy_stream else envelope, ensure_ascii=False))
phase_match = re.search(r'COUNCIL PHASE ([ABC])', prompt)
phase = phase_match[1] if phase_match else ''
round_match = re.search(r'COUNCIL ROUND (\d+)', prompt)
round_n = int(round_match[1]) if round_match else (2 if 'CROSS-EXAMINATION' in prompt else 1)
round2 = round_n > 1 or phase == 'C'
log = option('log')
if log:
    keep = {k: os.environ.get(k) for k in ('AXIOM_ADVANCED_RESEARCH', 'CLAUDE_CODE_PROMPT_CACHE_TTL', 'CLAUDECODE')}
    record = json.dumps({'role': role, 'round': round_n, 'phase': phase, 'pid': os.getpid(), 'argv': argv, 'prompt': prompt, 'env': keep, 'cwd': os.getcwd()}, ensure_ascii=False)
    if os.getenv('AXIOM_FAKE_CONFINED'):
        print('AXIOM_FAKE_TRANSCRIPT ' + record, file=sys.stderr, flush=True)
if log and not os.getenv('AXIOM_FAKE_CONFINED'):
    # Two members start at once and an append is not atomic on Windows.
    deadline = time.monotonic() + 10
    while True:
        try:
            lock = os.open(log + '.lock', os.O_CREAT | os.O_EXCL | os.O_WRONLY)
            break
        except (FileExistsError, PermissionError):
            if time.monotonic() > deadline:
                raise
            time.sleep(0.01)
    try:
        with open(log, 'a', encoding='utf-8') as f:
            f.write(record + '\n')
    finally:
        os.close(lock)
        os.remove(log + '.lock')


def position():
    text = 'x' * 5000 if 'huge' in scenario else 'tighten the check'
    count = 14 if 'huge' in scenario else 2
    return {
        'summary': f'{role} summary',
        'coverage': {'read': ['src/mod.py'], 'not_read': []},
        'changes': [{'id': f'{role}{n}', 'area': 'design', 'location': f'src/{role}{n}.py', 'evidence': f'{role} SECRET-RAW evidence {n}',
                     'problem': f'{role} problem {n} {text}', 'change': f'claude and fable fix {n}', 'verify': 'run tests'} for n in range(count)],
        'out_of_scope': [],
    }


def stances():
    ids = sorted(set(re.findall(r'^(C\d+) \[Position', prompt, flags=re.M)))
    stance, evidence = 'agree', ''
    if 'disagree' in scenario:
        stance, evidence = 'disagree', 'src/mod.py:12 contradicts this claim'
    if 'disagree-bare' in scenario:
        stance, evidence = 'disagree', 'no'
    return {'stances': [{'claim': i, 'stance': stance, 'evidence': evidence} for i in ids]}


answer = stances() if round2 else position()
if phase:
    answer = stances()
    answer['approved'] = 'disagree' not in scenario and 'disagree-bare' not in scenario
    if is_fable and phase == 'A' and round_n == 1 and 'no-claims' not in scenario:
        answer['claims'] = [{'claim': c['change'] + ' ' + c['problem'], 'evidence': c['evidence']} for c in position()['changes']]
    elif not is_fable and 'add-claims' in scenario:
        answer['claims'] = [{'claim': c['change'] + ' ' + c['problem'], 'evidence': c['evidence']} for c in position()['changes']]
    else:
        answer['claims'] = []
    if 'settle' in scenario and phase == 'C':
        ids = sorted(set(re.findall(r'^(C\d+) \[Position', prompt, flags=re.M)))
        answer['resolutions'] = [{'claim': i, 'decision': 'accepted' if 'accept' in scenario else 'rejected', 'reason': 'src/mod.py:12 already covers this', 'change': 'bound the cache at 100 entries' if 'accept' in scenario else ''} for i in ids]
    if 'resolve-a' in scenario and round_n > 1:
        answer['approved'] = True
        for item in answer['stances']: item['stance'], item['evidence'] = 'agree', ''
    if 'approve-with-rebuttal' in scenario: answer['approved'] = True

if 'DIFF REVIEW' in prompt:
    answer = {'verdict': 'revise', 'findings': [{'severity': 'major', 'location': 'src/a.py:1', 'reason': 'agy reviewed this diff'}]} if 'BLOCKME' in prompt else {'verdict': 'pass', 'findings': []}
if 'missing-approval' in scenario:
    answer.pop('approved', None)
if 'partial-review' in scenario:
    answer['stances'] = []
if 'wrong-shape' in scenario:
    answer = {'wrong': 'shape'}
script_path = option('script')
if script_path:
    with open(script_path, encoding='utf-8') as script_file:
        script = json.load(script_file)
    script_entry = next((entry for entry in script if entry['match'] in prompt), None)
    if script_entry is not None:
        answer = script_entry['reply']


def flag(name):
    return next((argv[i + 1] for i, arg in enumerate(argv[:-1]) if arg == name), None)


def may_read(path):
    """The real CLIs' confinement: agy reads its workspace (cwd and each --add-dir); claude reads
    only with the Read tool, anywhere under a bare allow, or cwd and --add-dir under --restricted."""
    if is_fable:
        if 'Read' not in (flag('--tools') or '').split(','):
            return False
        if '--restricted' not in argv:
            return 'Read' in (flag('--allowedTools') or '').split(',')
    target = os.path.normcase(os.path.realpath(path))
    roots = [os.getcwd()] + [argv[i + 1] for i, arg in enumerate(argv[:-1]) if arg == '--add-dir']
    for root in roots:
        root = os.path.normcase(os.path.realpath(root)).rstrip(os.sep)
        if target == root or target.startswith(root + os.sep):
            return True
    return False


# A prompt line `READ-EVIDENCE <path>` makes the member read that file and answer with it.
refused = []
evidence = re.search(r'^READ-EVIDENCE (.+?)\s*$', prompt, flags=re.M)
if evidence:
    path = evidence[1]
    confined = os.getenv('AXIOM_FAKE_CONFINED') and (not is_fable or 'Read' in (flag('--tools') or '').split(','))
    if confined or may_read(path):
        try:
            with open(path, encoding='utf-8') as evidence_file:
                answer = {'answer': evidence_file.read().strip()}
            if 'Findings schema:' in prompt:
                answer = {'items': [{'claim': answer['answer'], 'source': path, 'confidence': 'high'}]}
        except (PermissionError, FileNotFoundError):
            refused = [path]
    else:
        refused = [path]
garbage = ('fail-third' in scenario and round_n == 3) or 'garbage' in scenario or (round2 and 'r2-garbage' in scenario)
out_of_quota = 'quota' in scenario or (round2 and 'r2-quota' in scenario)

if 'hang' in scenario:
    time.sleep(60)
if 'crash' in scenario:
    print('boom', file=sys.stderr)
    sys.exit(3)

if not is_fable:
    repair = 'REPAIR: The previous review failed validation:' in prompt
    if 'repair-once' in scenario and not repair or 'repair-bad' in scenario and not repair:
        print('not JSON: 初回')
        sys.exit(0)
    if 'repair-long' in scenario and not repair:
        print(json.dumps({'stances': [], 'x' * 350: 1}))
        sys.exit(0)
    if 'repair-schema' in scenario and not repair:
        print('{"wrong":true}')
        sys.exit(0)
    if 'repair-bad' in scenario and repair:
        print('{"stances":false}')
        sys.exit(0)
    if 'raw-valid' in scenario or repair and ('repair-once' in scenario or 'repair-schema' in scenario or 'repair-long' in scenario):
        print('{"stances":[{"claim":"C01","stance":"agree","evidence":"src/a.rs:12"}]}')
        sys.exit(0)
    if out_of_quota:
        print('Error: RESOURCE_EXHAUSTED: You have exceeded your quota', file=sys.stderr)
        sys.exit(1)
    if garbage:
        print('this is not json')
        sys.exit(0)
    if refused or 'empty-response' in scenario:
        # What agy printed in the 3.0.0 wish: success, an empty response, the refused read.
        denied = [{'action': 'read_file', 'display_name': 'ReadFile'}] if refused else []
        response = '{"items":[]}' if refused and 'empty-items' in scenario else ''
        agy_out({'conversation_id': 'fake', 'status': 'SUCCESS', 'response': response, 'num_turns': 1,
                 'usage': {'input_tokens': 16250, 'output_tokens': 1110, 'total_tokens': 17360},
                 'denied_actions': denied})
        sys.exit(0)
    tokens = 900_000 if 'argon-tokens' in scenario else 1234
    if 'shape-top' in scenario:
        agy_out(answer)
    elif 'shape-object' in scenario:
        agy_out({'output': answer, 'usageMetadata': {'promptTokenCount': 1000, 'candidatesTokenCount': 234}})
    elif 'usage-breakdown' in scenario:
        agy_out({'status': 'SUCCESS', 'response': json.dumps(answer, ensure_ascii=False),
                 'usage': {'total_tokens': tokens, 'input_tokens': tokens - 234,
                           'cached_input_tokens': 0, 'output_tokens': 234}})
    elif agy_stream:
        agy_out({'status': 'SUCCESS', 'response': json.dumps(answer, ensure_ascii=False), 'usage': {'total_tokens': tokens}})
    else:
        print(json.dumps({'result': json.dumps(answer, ensure_ascii=False), 'usage': {'total_tokens': tokens}}, ensure_ascii=False))
    sys.exit(0)

print('unrecognized_model: claude-fable-5-2', file=sys.stderr, flush=True)
if 'raw-test' in scenario:
    print('{"type":"assistant","message":{"id":"fixed","model":"claude-fable-5-2","content":[],"usage":{"input_tokens":1000,"output_tokens":500}}}')
    print(json.dumps({'type':'result','is_error':False,'result':json.dumps(answer, ensure_ascii=False, separators=(',', ':'))}, ensure_ascii=False, separators=(',', ':')))
    sys.exit(0)


def emit(event):
    print(json.dumps(event, ensure_ascii=False), flush=True)


emit({'type': 'system', 'subtype': 'init', 'session_id': 'member'})
if 'r1-over-cap' in scenario and not round2 or 'r2-over-cap' in scenario and round2:
    # The stream's output count stays tiny; only the content shows how much was generated.
    emit({'type': 'assistant', 'message': {'id': 'big', 'model': 'claude-fable-5-2', 'content': [{'type': 'text', 'text': 'x' * 600_000}], 'usage': {'input_tokens': 10, 'output_tokens': 1}}})
    time.sleep(30)
    sys.exit(0)
usage = {'input_tokens': 1000, 'cache_read_input_tokens': 2000, 'cache_creation_input_tokens': 4000, 'output_tokens': 500}
model = 'claude-experimental-x' if 'unpriced' in scenario else 'claude-fable-5-2'
message_id = 'r2' if round2 else 'r1'
if 'no-usage' not in scenario and 'result-only' not in scenario:
    # Stream-json repeats a message's usage on each content block.
    for _ in range(3):
        emit({'type': 'assistant', 'message': {'id': message_id, 'model': model, 'content': [], 'usage': usage}})
if out_of_quota:
    emit({'type': 'result', 'is_error': True, 'result': "You've hit your usage limit", 'total_cost_usd': 99.0})
    sys.exit(1)
if garbage:
    emit({'type': 'result', 'is_error': False, 'result': 'no json here', 'total_cost_usd': 99.0})
    sys.exit(0)
closing = {'type': 'result', 'is_error': False, 'result': json.dumps(answer, ensure_ascii=False), 'total_cost_usd': 99.0}
if refused:
    closing['result'] = f'I could not read {refused[0]}: the read was refused.'
    closing['permission_denials'] = [{'tool_name': 'Read', 'tool_use_id': 'toolu_fake', 'tool_input': {'file_path': refused[0]}}]
    if 'empty-items' in scenario:
        closing['result'] = '{"items":[]}'
if 'prose' in scenario:
    closing['result'] = 'I cannot produce that JSON: I have no findings to report.'
if 'r1-near-cap' in scenario and not round2:
    # The true total arrives only here, as it does from stream-json.
    closing['usage'] = {'input_tokens': 1000, 'output_tokens': 115_000}
if 'result-only' in scenario:
    # Usage only in the closing event: 75k output tokens, $3.00 a run.
    closing['usage'] = {'input_tokens': 0, 'output_tokens': 75_000}
emit(closing)

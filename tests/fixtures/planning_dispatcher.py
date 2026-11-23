import json, re, sys, time

prompt = sys.stdin.read()
model = sys.argv[sys.argv.index('--model') + 1] if '--model' in sys.argv else ''
print('AXIOM_FAKE_TRANSCRIPT ' + json.dumps({'prompt': prompt, 'model': model}), file=sys.stderr, flush=True)


def reply(answer):
    print(json.dumps({'type': 'result', 'subtype': 'success', 'is_error': False, 'result': json.dumps(answer)}))
    sys.exit()


def block(name, paths, serves, depends='none'):
    first = paths.split()[0]
    reason = '' if depends == 'none' else f'DEPENDS_REASON {depends}: calls fn {depends}() from {first}\n'
    return (f'## {name}\nPURPOSE fixture {name}\nPATHS {paths}\nDEPENDS {depends}\n{reason}CONTRACT USAGE fn {name}()\n'
            f'DOC {first}\nACCEPT {first} `echo accepted`\nSERVES {serves}\n\n')


if 'Return artifact, rationale and red_flags' in prompt:
    items = re.findall(r'### (Cli\w+)', prompt)
    if model.startswith('claude-fable'):
        artifact = block('fixture-whole', 'src/lib.rs src/extra.rs', ' '.join(items))
    else:
        artifact = ('ALTERNATIVES one merged module owning both files\n\n' + block('fixture-core', 'src/lib.rs', items[0])
                    + block('fixture-extra', 'src/extra.rs', ' '.join(items[1:])))
    reply({'artifact': artifact, 'rationale': f'{model} fixture arm', 'red_flags': 'screened'})

request = json.loads(next(line for line in prompt.splitlines() if line.startswith('Request: '))[9:])

if request.get('phase') == 'plan':
    reply({'decision': 'ruled plan', 'reason': 'fixture planning', 'action': 'plan',
           'content': '### Cli17 Change the fixture\n\nChange it.\n\n### Cli29 Verify the change\n\nVerify it.\n'})

if request.get('phase') == 'map':
    line = next((line for line in prompt.splitlines() if line.startswith('MAP ARENA: ')), None)
    arena = json.loads(line[len('MAP ARENA: '):]) if line else {'candidates': [], 'rubric': []}
    submitted = [arm for arm in arena['candidates'] if arm['status'] == 'submitted']
    if len({arm['family'] for arm in submitted}) >= 2:
        base = max(submitted, key=lambda arm: arm['artifact'].count('PATHS '))
        synthesis = {
            'base': base['label'],
            'reason': 'the split keeps ownership disjoint',
            'convergence': 'every arm serves each saved plan item',
            'rejections': [arm['label'] + ': merges two owners' for arm in submitted if arm is not base],
            'scores': [{'candidate': arm['label'], 'criterion': criterion, 'score': 5 if arm is base else 3,
                        'reason': 'fixture score'} for arm in submitted for criterion in arena['rubric']],
            'grafts': [],
        }
        reply({'decision': 'arena map', 'reason': 'fixture synthesis', 'action': 'map',
               'content': base['artifact'], 'synthesis': synthesis})
    plan = re.search(r'(?m)^PLAN ITEMS \(astra/plan-final\.md\):\n((?:- [^\n]+\n)+)', prompt)
    serves = ' '.join(re.findall(r'(?m)^- (\S+)', plan[1])) if plan else 'missing-plan-items'
    reply({'decision': 'single-file map', 'reason': 'fixture mapping', 'action': 'map',
           'content': block('fixture-single', 'src/lib.rs', serves)})

if request.get('role') == 'architect':
    if '--hold' in sys.argv:
        time.sleep(60)
    entry = re.search(r'(?ms)^MODULE ENTRY BEGIN\n(.*?)^MODULE ENTRY END$', prompt)
    fields = dict(re.findall(r'(?m)^([A-Z_]+) (.*)$', entry[1])) if entry else {}
    paths = fields.get('PATHS', 'missing-module-entry')
    depends = fields.get('DEPENDS', 'none')
    stem = paths.split()[0].rsplit('/', 1)[-1].split('.')[0]
    interfaces = '' if depends == 'none' else f'  INTERFACES {depends}\n'
    reply({'decision': 'fixture brief', 'reason': 'fixture briefing', 'action': 'brief',
           'content': (f'GOAL Implement module {request["module"]}.\nRISK trivial\nSCOPE {paths}\n'
                       f'VERIFY cargo test --test {stem}\nSERVES {fields.get("SERVES", "missing-serves")}\n'
                       f'CONTRACT {fields.get("CONTRACT", "missing-contract")}\nTEST_MATRIX\n'
                       f'  core | behaviour | {paths.split()[0]}::fixture | fixture stays callable | cargo test --test {stem}\n'
                       f'CONTEXT\n  PATHS {paths}\n  FILE_MAP {paths}\n{interfaces}  GRAPH_PACKET unavailable\n')})

reply({'decision': 'dispatch mapped modules', 'reason': 'fixture dispatch'})

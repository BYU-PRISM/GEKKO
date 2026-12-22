"""Stand-in for the AMPL program, for the tests of gekko-rust.

Called as AMPL is: `fake_ampl.py <script>` in the folder of the model. It
understands only the script that gekko-rust writes: it checks the lines
`model`, `option solver`, `option <solver>_options` and `solve`, and for
each `printf` line it writes the value of the name to the output file:
the value given in fake_values.txt of that folder (lines `name value`),
or the value after `:=` in the model file. `solve_result` is `solved`
unless the solver option result=<text> is given.
"""
import os
import re
import sys

NUMBERS = {'solved': 0, 'solved?': 100, 'infeasible': 200, 'unbounded': 300, 'limit': 400, 'failure': 500}

with open(sys.argv[1]) as f:
    script = f.read().split('\n')
model = re.fullmatch(r"model '(.+)';", script[0]).group(1)
solver = re.fullmatch(r"option solver '(.+)';", script[1]).group(1)
options = re.fullmatch(r"option (\w+)_options '(.*)';", script[2])
if options.group(1) != os.path.splitext(os.path.basename(solver))[0]:
    sys.exit('options are not those of the solver')
if script[3] != 'solve;':
    sys.exit('expected solve;')
options = dict(pair.split('=', 1) for pair in options.group(2).split())

values = {}
with open(model) as f:
    for line in f:
        declared = re.match(r'(?:param|var) (\w+).* := ([^;]+);', line)
        if declared:
            values[declared.group(1)] = declared.group(2)
        named = re.match(r'(?:minimize|maximize) (\w+):', line)
        if named:
            values[named.group(1)] = '0'
if os.path.exists('fake_values.txt'):
    with open('fake_values.txt') as f:
        values.update(line.split() for line in f if line.strip())
if 'missing' in options:
    del values[options['missing']]

result = options.get('result', 'solved')
print('fake ampl: solver %s, %d options' % (solver, len(options)))
if 'stop' in options:
    print('fake ampl: syntax error')
    sys.exit(2)
out = {}
for line in script[4:]:
    if not line or line.startswith('close '):
        continue
    wanted = re.fullmatch(r'printf "(\w+) (%\S+)\\n", (\w+) > \'(.+)\';', line)
    if wanted is None:
        sys.exit('line not understood: ' + line)
    name, form, item, path = wanted.groups()
    if name != item:
        sys.exit('name and value differ: ' + line)
    if item == 'solve_result':
        text = result
    elif item == 'solve_result_num':
        text = str(NUMBERS.get(result, 999))
    elif item in values:
        text = repr(float(values[item]))
    else:
        continue
    out.setdefault(path, []).append('%s %s\n' % (name, text))
for path, lines in out.items():
    with open(path, 'w') as f:
        f.writelines(lines)

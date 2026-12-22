"""Stand-in for an AMPL-interface solver, for the tests of gekko-rust.

Called as a solver is: `fake_solver.py <stub> -AMPL name=value ...` in the
folder of the model. It solves nothing. It reads <stub>.nl and writes
<stub>.sol with, for each variable, the value given by name in the file
fake_values.txt of that folder (lines `name value`), or the first guess of
the .nl file. The names come from <stub>.col. The arguments are written
to fake_args.txt.

The file is also read as a whole, with a reader written for this script
from the description of the format: the value of each constraint and of
the objective at the returned values (the expression plus the linear
part) is written to fake_eval.txt, lines `name value kind bound` with the
kind and the bound of the `r` segment (4 equal, 1 at most, 2 at least) and
a line `objective value`, so that a test can compare them with values
calculated another way.

Options: result=<solve_result_num>, nosol=1 (write no .sol file),
short=1 (leave out the last value).
"""
import math
import os
import sys

stub = sys.argv[1]
if sys.argv[2] != '-AMPL':
    sys.exit('expected -AMPL')
with open('fake_args.txt', 'w') as f:
    f.write('\n'.join(sys.argv[1:]) + '\n')
options = dict(arg.split('=', 1) for arg in sys.argv[3:] if '=' in arg)

with open(stub + '.nl') as f:
    lines = f.read().split('\n')
if not lines[0].startswith('g3 1 1 0'):
    sys.exit('not a text .nl file')
counts = lines[1].split()
n_var, n_con = int(counts[0]), int(counts[1])
x = [0.0] * n_var
start = lines.index('x%d' % n_var)
for line in lines[start + 1:start + 1 + n_var]:
    position, value = line.split()
    x[int(position)] = float(value)
with open(stub + '.col') as f:
    names = f.read().split()
if os.path.exists('fake_values.txt'):
    with open('fake_values.txt') as f:
        given = dict(line.split() for line in f if line.strip())
    for position, name in enumerate(names):
        if name in given:
            x[position] = float(given[name])


# ---- read the whole file and calculate the constraints and the objective

UNARY = {
    13: math.floor, 14: math.ceil, 15: abs, 16: lambda a: -a, 37: math.tanh, 38: math.tan,
    39: math.sqrt, 40: math.sinh, 41: math.sin, 42: math.log10, 43: math.log, 44: math.exp,
    45: math.cosh, 46: math.cos, 47: math.atanh, 49: math.atan, 50: math.asinh, 51: math.asin,
    52: math.acosh, 53: math.acos,
}
BINARY = {
    0: lambda a, b: a + b, 1: lambda a, b: a - b, 2: lambda a, b: a * b, 3: lambda a, b: a / b,
    5: lambda a, b: a ** b, 22: lambda a, b: a < b, 23: lambda a, b: a <= b, 24: lambda a, b: a == b,
    28: lambda a, b: a >= b, 29: lambda a, b: a > b, 30: lambda a, b: a != b,
}
MANY = {11: min, 12: max, 54: sum}


class Reader:
    def __init__(self, lines, position):
        self.lines = lines
        self.position = position

    def line(self):
        self.position += 1
        return self.lines[self.position - 1]

    def expression(self):
        line = self.line()
        kind, rest = line[0], line[1:]
        if kind == 'n':
            return float(rest)
        if kind == 'v':
            return x[int(rest)]
        if kind != 'o':
            sys.exit('not an expression: ' + line)
        code = int(rest)
        if code in UNARY:
            return UNARY[code](self.expression())
        if code in BINARY:
            a = self.expression()
            return BINARY[code](a, self.expression())
        if code in MANY:
            count = int(self.line())
            return MANY[code]([self.expression() for _ in range(count)])
        if code == 35:
            test = self.expression()
            then = self.expression()
            other = self.expression()
            return then if test else other
        sys.exit('operator not known: ' + line)


def evaluate():
    n_obj = int(counts[2])
    body = [0.0] * n_con
    bound = [None] * n_con
    objective = [0.0] * n_obj
    reader = Reader(lines, 10)
    while reader.position < len(lines) and lines[reader.position]:
        head = reader.line()
        kind = head[0]
        if kind == 'C':
            body[int(head[1:])] += reader.expression()
        elif kind == 'O':
            number, sense = head[1:].split()
            if sense != '0':
                sys.exit('the objective is not minimized')
            objective[int(number)] += reader.expression()
        elif kind == 'r':
            for number in range(n_con):
                bound[number] = reader.line().split()
        elif kind in 'xbk':
            size = {'x': n_var, 'b': n_var, 'k': n_var - 1}[kind]
            reader.position += size
        elif kind in 'JG':
            number, size = head[1:].split()
            for _ in range(int(size)):
                position, coefficient = reader.line().split()
                if kind == 'J':
                    body[int(number)] += float(coefficient) * x[int(position)]
                else:
                    objective[int(number)] += float(coefficient) * x[int(position)]
        else:
            sys.exit('segment not known: ' + head)
    with open(stub + '.row') as f:
        rows = f.read().split()
    with open('fake_eval.txt', 'w') as f:
        for name, value, limit in zip(rows, body, bound):
            if limit[0] not in ('1', '2', '4'):
                sys.exit('bounds of a constraint not known: ' + ' '.join(limit))
            f.write('%s %r %s %s\n' % (name, value, limit[0], limit[1]))
        for value in objective:
            f.write('objective %r\n' % value)


evaluate()

result = int(options.get('result', 0))
print('fake solver: %d variables, %d constraints' % (n_var, n_con))
if 'nosol' in options:
    print('fake solver: no solution file')
    sys.exit(3)
if 'short' in options:
    x = x[:-1]
with open(stub + '.sol', 'w') as f:
    f.write('\nfake solver: result %d\n\nOptions\n3\n1\n1\n0\n' % result)
    f.write('%d\n%d\n%d\n%d\n' % (n_con, n_con, n_var, len(x)))
    for _ in range(n_con):
        f.write('0\n')
    for value in x:
        f.write('%r\n' % value)
    f.write('objno 0 %d\n' % result)

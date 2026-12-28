function test_solver_selection()
%TEST_SOLVER_SELECTION Checks of the four-solver list (APOPT, BPOPT, IPOPT, CPOPT).
%   Run from this folder:  test_solver_selection
%   Set APM_EXE to a local apm executable to include the solves with
%   APOPT, BPOPT and IPOPT; without it only the checks that need no
%   solve are run.

addpath(fullfile(fileparts(mfilename('fullpath')), 'src'));

% Objects with binary variables keep a solver that enforces them
for name = {'APOPT', 'CPOPT', 'cpopt'}
    m = Gekko();
    x = m.Var(1, -5, 5);
    m.solver = name{1};
    m.abs3(x);
    m.sign3(x);
    assert(strcmp(m.solver, name{1}), 'abs3 replaced solver %s', name{1});
end
for number = [1 3]
    m = Gekko();
    x = m.Var(1, -5, 5);
    m.solver = number;
    m.abs3(x);
    assert(isequal(m.solver, number), 'abs3 replaced solver %d', number);
end

% ... and replace one that relaxes them
for name = {'IPOPT', 'BPOPT', 'ALL'}
    m = Gekko();
    x = m.Var(1, -5, 5);
    m.solver = name{1};
    m.abs3(x);
    assert(strcmp(m.solver, 'APOPT'), 'abs3 kept solver %s', name{1});
end
m = Gekko();
x = m.Var(1, -5, 5);
m.solver = 5;
m.sign3(x);
assert(strcmp(m.solver, 'APOPT'), 'sign3 kept solver 5');

% Retired and unknown solvers stop before anything is written
for value = {6, 7, 8, 'MINOS', 'snopt'}
    expect_error(value{1}, 'Retired solver');
end
for value = {9, -1, 2.5, 'GUROBI', [1 3]}
    expect_error(value{1}, 'Solver');
end

% CPOPT runs on this computer only
m = simple_model();
m.solver = 'CPOPT';
m.remote = true;
message = solve_error(m);
assert(contains(message, 'm.remote = false'), 'CPOPT with remote: %s', message);
assert(isempty(m.lastSolveDir), 'files were written for a remote CPOPT solve');

% The solver number and option file that reach apm
if isempty(getenv('APM_EXE'))
    fprintf('APM_EXE is not set: solves skipped\n');
else
    cases = {'APOPT', 1; 'bpopt', 2; 'IPOPT', 3; 1, 1; 2, 2; 5, 3; 3, 4; 'CPOPT', 4};
    for k = 1:size(cases, 1)
        [m, x] = simple_model();
        m.solver = cases{k, 1};
        m.solve();
        assert(solver_written(m) == cases{k, 2}, 'solver %d was not written', cases{k, 2});
        assert(abs(x.value(end) - 2) < 1e-5, 'solver %d did not solve x = 2', cases{k, 2});
    end
end

% Option file names, read from the model text that solve writes
files = {1, 'apopt.opt'; 5, 'ipopt.opt'; 'CPOPT', 'cpopt.opt'; 3, 'cpopt.opt'};
for k = 1:size(files, 1)
    m = simple_model();
    m.solver = files{k, 1};
    m.solver_options = {'max_iter 50'};
    solve_error(m);
    text = fileread(fullfile(m.lastSolveDir, 'gk_model.apm'));
    assert(contains(text, ['File ' files{k, 2}]), '%s was not written', files{k, 2});
    assert(contains(text, 'max_iter 50'), 'solver option was not written');
end
m = simple_model();
m.solver = 'CPOPT';
solve_error(m);
assert(solver_written(m) == 4, 'solver 4 was not written');

fprintf('test_solver_selection passed\n');
end

function [m, x] = simple_model()
m = Gekko();
x = m.Var(1, 0, 10);
m.Equation(x == 2);
end

function message = solve_error(m)
% Message of the error that solve raises, or '' if it finishes
message = '';
try
    m.solve();
catch err
    message = err.message;
end
end

function expect_error(solver, expected)
m = simple_model();
m.solver = solver;
message = solve_error(m);
assert(contains(message, expected), 'solver %s: got "%s"', mat2str(solver), message);
assert(isempty(m.lastSolveDir), 'files were written for a rejected solver');
end

function number = solver_written(m)
text = fileread(fullfile(m.lastSolveDir, 'gk_model.dbs'));
token = regexp(text, 'solver\s*=\s*(\d+)', 'tokens', 'once', 'ignorecase');
assert(~isempty(token), 'no solver line in the options file');
number = str2double(token{1});
end

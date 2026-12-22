// Node's posix path over a table of arguments (`node path-cases.js > path-cases.json`): the answers the strict reader's
// path functions (strict/posix.rs) and the reference (configvalue.py) are held to. null: the answer needs the working
// folder, which the reader does not know (resolve or relative with no absolute argument).
const path = require('path').posix;
const cases = [
  ['join', ['a', 'b']], ['join', ['', '/outside/lib']], ['join', ['..', '..', '..', 'outside']], ['join', ['']],
  ['join', ['', '']], ['join', ['.']], ['join', ['./']], ['join', ['a/']], ['join', ['/', 'a']], ['join', ['/a', '/b']],
  ['join', ['a', '/b/']], ['join', ['/a', '..', '..', 'b']], ['join', ['a', '..', '..']], ['join', ['//a//', 'b//']],
  ['join', ['a', '', 'b']], ['join', ['a/./b', '../c']], ['join', ['/']], ['join', ['..']], ['join', ['../', '/x']],
  ['join', ['libs', 'x']], ['join', ['ios', '.']], ['join', ['a', '...']], ['join', ['.a', '..b']],
  ['resolve', ['/a', 'b']], ['resolve', ['/a', '/b', 'c']], ['resolve', ['/a/', '']], ['resolve', ['/', '..', '..']],
  ['resolve', ['/a', 'b/', '../c/']], ['resolve', ['x', '/y', 'z']], ['resolve', ['/a//b', './c']], ['resolve', ['/']],
  ['dirname', ['/outside/lib/package.json']], ['dirname', ['']], ['dirname', ['/']], ['dirname', ['//']],
  ['dirname', ['a']], ['dirname', ['a/']], ['dirname', ['/a']], ['dirname', ['/a/b/']], ['dirname', ['a//b']],
  ['dirname', ['a/b/..']], ['dirname', ['//a']], ['dirname', ['libs/x/package.json']], ['dirname', ['/a/b//']],
  ['dirname', ['.']], ['dirname', ['..']], ['dirname', ['/outside/a/b']],
  ['basename', ['/a/b.js']], ['basename', ['/a/b/']], ['basename', ['']], ['basename', ['///']], ['basename', ['a']],
  ['basename', ['/a/b.js', '.js']], ['basename', ['/a/b.js', 'b.js']], ['basename', ['b.js', 'b.js']],
  ['basename', ['/a/b.js/', '.js']], ['basename', ['/a/b.js', 'x.js']], ['basename', ['a', 'longer']],
  ['basename', ['///', '/']], ['basename', ['/a/.js', '.js']], ['basename', ['/a/b', '']], ['basename', ['aaa', 'a']],
  ['basename', ['/a/b.js//', 'b.js']],
  ['relative', ['/a', '/outside']], ['relative', ['/a/b', '/a/b/c']], ['relative', ['/a/bc', '/a/b']],
  ['relative', ['/', '/a']], ['relative', ['/a/b', '/']], ['relative', ['/a', '/a/']], ['relative', ['/a', '/ab']],
  ['relative', ['a', 'a']], ['relative', ['/x/y/z', '/x/q']], ['relative', ['/', '/']],
];
// Answers that need the working folder: resolve or relative with no absolute argument.
const cwdCases = [['resolve', ['libs/x']], ['resolve', ['a', 'b']], ['relative', ['a', '/b']], ['relative', ['/a', 'b']]];
const out = cases.map(([f, args]) => ({f, args, node: path[f](...args)}))
  .concat(cwdCases.map(([f, args]) => ({f, args, node: null})));
process.stdout.write('[\n' + out.map((c) => JSON.stringify(c)).join(',\n') + '\n]\n');

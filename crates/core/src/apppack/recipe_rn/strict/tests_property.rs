//! The property test: random mutations of configs the grammar reads, with a fixed seed. On every one the reader is
//! linear and gives one answer twice, and where the grammar reads a text whole the scan finds nothing in it and both
//! name one set of variables. Against Node (`tests_node.rs`, ignored: Node is the reference evaluation, not on CI's
//! runner), every text read whole evaluates to the values the reader says, its places among them.

use super::super::lex::lex;
use super::super::scan::scan;
use super::tests::accepted;
use super::*;

/// The reader's two halves on one text: what the grammar says (its doubts, its variables) and what the scan says (its
/// refusals, its variables).
type Halves = (
    Vec<(usize, String)>,
    BTreeSet<String>,
    Vec<(usize, String)>,
    BTreeSet<String>,
);

fn halves(text: &str) -> Option<Halves> {
    let chars: Vec<char> = text.chars().collect();
    let (toks, lines) = lex(&chars).ok()?;
    let found = scan(&toks);
    let mut r = Reader::new(&toks, lines);
    r.program();
    Some((r.doubts, r.env, found.offs, found.env))
}

/// A deterministic generator (xorshift64*), so a seed names a run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn pick<'a>(&mut self, of: &[&'a str]) -> &'a str {
        of[self.below(of.len())]
    }
}

/// Configs the grammar reads, each CommonJS so Node can run it: the seeds the mutations start from. The last five
/// give folders the ways a wrong hit once hid one: spread into an entry, set through a statement, spelled by path
/// functions of strings, and a dependency's podspec and script phases.
pub(super) const SEEDS: [&str; 17] = [
    "module.exports = {project: {ios: {sourceDir: 'apple'}}, dependencies: {x: {platforms: {ios: process.env.NO_X ? null : {}}}}};",
    "const path = require('path');\nmodule.exports = {dependencies: {x: {root: path.join(__dirname, 'libs/x')}}};",
    "module.exports = {dependencies: {...(process.env.NO_FLIPPER ? {'react-native-flipper': {platforms: {ios: null}}} : {})}};",
    "const config = {project: {ios: {sourceDir: 'apple'}}, dependencies: {}};\nif (process.env.HYBRID) {\n  config.dependencies['x'] = {platforms: {ios: null}};\n}\nmodule.exports = config;",
    "const path = require('path');\nconst dependencies = {};\nif (process.env.EXTRA === '1') {\n  dependencies['lib-b'] = {root: path.resolve(__dirname, 'libs/b')};\n}\nmodule.exports = {dependencies, assets: ['./fonts']};",
    "const path = require('path');\nconst rootOf = (name) => path.dirname(require.resolve(`${name}/package.json`, {paths: [__dirname]}));\nmodule.exports = {dependencies: {'lib-b': {root: rootOf('lib-b')}, '@s/c': {root: rootOf('@s/c')}}};",
    "'use strict';\nmodule.exports = {reactNativePath: '../react-native', project: {ios: {sourceDir: '.'}, android: {sourceDir: '../../'}}};",
    "const isTV = process.env?.EXPO_TV === '1';\nmodule.exports = {dependencies: {'expo-x': {platforms: {ios: isTV ? null : {}, android: !isTV && null}}}};",
    "module.exports = {dependency: {platforms: {android: {sourceDir: './native/android'}, ios: {}}}, project: {ios: {sourceDir: './native/iosTest'}, windows: {sourceDir: 'native\\\\w'}}};",
    "const name = 'x';\nconst extra = {};\nmodule.exports = {dependencies: {[name]: {root: __dirname, platforms: {ios: {...extra, scriptPhases: [...[]]}}}}};",
    "module.exports = {dependencies: {x: {root: require('path').dirname(require.resolve('x/package.json'))}}, codegenConfig: {name: 'S', jsSrcsDir: `./codegen`}};",
    "const {join, dirname} = require('node:path');\nconst root = join(__dirname, '..');\nmodule.exports = {dependencies: {x: {root: dirname(join(root, 'x', 'package.json'))}}, a: process.env['A'] || process.env.B && 'b' || null};",
    "const Y = {root: '../libs/y'};\nmodule.exports = {dependencies: {x: {...Y, platforms: {ios: null}}, z: {...(process.env.Z ? Y : {})}}};",
    "const path = require('path');\nmodule.exports = {dependencies: {x: {root: path.join('..', 'libs', 'x')}, y: {root: path.dirname('/repo/libs/y/package.json')}}, reactNativePath: path.resolve('/repo', 'node_modules/react-native/')};",
    "const path = require('path');\nconst D = {};\nD.x = {...{root: path.relative('/repo/app', '/repo/libs/x')}};\nD['y'] = {root: path.basename('/a/libs.js', '.js')};\nmodule.exports = {dependencies: D};",
    "const {join, resolve} = require('path');\nconst R = process.env.R ? join('', '/repo/libs/r/') : resolve('/repo/app', '..', 'libs', 'r');\nmodule.exports = {dependencies: {r: {root: R}, s: {root: join(__dirname, 'libs', '.', 's')}}};",
    "const path = require('path');\nconst pods = {podspecPath: path.join(__dirname, 'vendor', 'x', 'X.podspec')};\nmodule.exports = {dependencies: {x: {platforms: {ios: {...pods, scriptPhases: [{name: 'a', script: 'echo'}], configurations: ['Debug']}}}, y: {platforms: {ios: process.env.NO_Y ? null : {podspecPath: path.resolve('/repo/vendor/y/Y.podspec')}}}}};",
];

/// Tokens a mutation inserts: punctuation, names that reach code or the environment, strings (path segments among
/// them), numbers, templates.
const VOCABULARY: [&str; 53] = [
    "{",
    "}",
    "(",
    ")",
    "[",
    "]",
    ",",
    ":",
    ";",
    ".",
    "?.",
    "...",
    "=",
    "?",
    "!",
    "&&",
    "||",
    "??",
    "===",
    "+",
    "\n",
    "process",
    "env",
    "require",
    "module",
    "exports",
    "constructor",
    "__proto__",
    "this",
    "path",
    "sourceDir",
    "project",
    "ios",
    "dependencies",
    "root",
    "'x'",
    "'../x'",
    "'constructor'",
    "1",
    "`t`",
    "`${'a'}`",
    "__dirname",
    "if",
    "const",
    "'/outside'",
    "''",
    "'.'",
    "'..'",
    "'a/'",
    "['root']",
    "podspecPath",
    "scriptPhases",
    "path",
];

/// A text as tokens again, a line break where one stood.
fn render(toks: &[super::super::lex::Token]) -> String {
    use super::super::lex::Tok;
    let quote = |s: &str| {
        format!(
            "'{}'",
            s.replace('\\', "\\\\")
                .replace('\'', "\\'")
                .replace('\n', "\\n")
        )
    };
    let tick = |s: &str| {
        s.replace('\\', "\\\\")
            .replace('`', "\\`")
            .replace("${", "\\${")
    };
    let mut out = String::new();
    for t in toks {
        out.push(if t.nl { '\n' } else { ' ' });
        match &t.tok {
            Tok::Ident(w) => out.push_str(w),
            Tok::Str(s) => out.push_str(&quote(s)),
            Tok::Num => out.push('1'),
            Tok::Tmpl(s) => out.push_str(&format!("`{}`", tick(s))),
            Tok::Head(s) => out.push_str(&format!("`{}${{", tick(s))),
            Tok::Mid(s) => out.push_str(&format!("}}{}${{", tick(s))),
            Tok::Tail(s) => out.push_str(&format!("}}{}`", tick(s))),
            Tok::P(p) => out.push_str(p),
        }
    }
    out
}

/// A mutation of `seed`: one or two of a value wrapped in a construct, a line break inserted, a token deleted, doubled,
/// swapped with the next, or one of `VOCABULARY` inserted; or, one time in eight, a soup of the vocabulary's tokens.
fn mutant(rng: &mut Rng, seed: &str) -> String {
    use super::super::lex::Tok;
    if rng.below(8) == 0 {
        return (0..1 + rng.below(24))
            .map(|_| rng.pick(&VOCABULARY))
            .collect::<Vec<_>>()
            .join(" ");
    }
    let mut text = seed.to_string();
    for _ in 0..1 + usize::from(rng.below(4) == 0) {
        let chars: Vec<char> = text.chars().collect();
        let Ok((mut toks, _)) = lex(&chars) else {
            break;
        };
        if toks.is_empty() {
            break;
        }
        let at = rng.below(toks.len());
        let (before, after) = (render(&toks[..at]), render(&toks[at..]));
        text = match rng.below(20) {
            0..=7 => {
                // A value wrapped: the token at or after `at` that is a string, a number, a template or a name.
                let value = (at..toks.len()).find(|&i| {
                    matches!(
                        toks[i].tok,
                        Tok::Str(_) | Tok::Num | Tok::Tmpl(_) | Tok::Ident(_)
                    )
                });
                let Some(v) = value else { continue };
                let (open, close) = [
                    ("(", ")"),
                    ("!(", ")"),
                    ("process.env.W ? (", ") : null"),
                    ("[", "]"),
                    ("{a: ", "}"),
                    ("(process.env.V || ", ")"),
                    ("`${", "}`"),
                    ("...(", ")"),
                    ("{root: ", "}"),
                    ("require('path').join('..', ", ")"),
                    ("require('path').dirname(", ")"),
                    ("{...{root: ", "}}"),
                    ("{platforms: {ios: {podspecPath: ", "}}}"),
                ][rng.below(13)];
                format!(
                    "{} {open}{}{close} {}",
                    render(&toks[..v]),
                    render(&toks[v..v + 1]),
                    render(&toks[v + 1..])
                )
            }
            8..=10 => format!("{before}\n{after}"),
            11 | 12 => {
                toks.remove(at);
                render(&toks)
            }
            13 | 14 => {
                toks.insert(at, toks[at].clone());
                render(&toks)
            }
            15 | 16 if at + 1 < toks.len() => {
                toks.swap(at, at + 1);
                render(&toks)
            }
            _ => format!("{before} {} {after}", rng.pick(&VOCABULARY)),
        };
    }
    text
}

/// The mutants of a run: `count` of them from `seed`.
pub(super) fn mutants(seed: u64, count: usize) -> Vec<String> {
    let mut rng = Rng(seed);
    (0..count)
        .map(|_| {
            let s = SEEDS[rng.below(SEEDS.len())];
            mutant(&mut rng, s)
        })
        .collect()
}

// Slow by design: 4,000 mutated configs read and scanned in a debug build; 5.2 s at the shards' 4 threads.
#[test]
fn what_the_grammar_reads_the_scan_finds_nothing_in_and_both_name_one_set_of_variables() {
    // A fixed-seed slice of the property test, no Node: on every mutant the reader is linear, gives one answer twice,
    // and wherever the grammar reads a text whole the scan finds no refusal and names the same variables. Every seed
    // itself is read whole.
    for seed in SEEDS {
        assert!(accepted(&read(seed)), "{seed}: {:?}", read(seed));
    }
    let (mut whole, mut cases) = (0, 0);
    for text in mutants(20_261_115, 4000) {
        cases += 1;
        let n = text.chars().count().max(1);
        assert!(steps(&text) <= 64 * n + 64, "{text:?}");
        assert_eq!(read(&text), read(&text), "{text:?}");
        let Some((doubts, env, offs, scanned)) = halves(&text) else {
            continue;
        };
        if doubts.is_empty() {
            whole += 1;
            assert!(
                offs.is_empty(),
                "the grammar read a text the scan refuses: {text:?} {offs:?}"
            );
            assert_eq!(env, scanned, "{text:?}");
        }
    }
    assert!(
        whole > 400 && whole < cases,
        "{whole} of {cases} read whole"
    );
}

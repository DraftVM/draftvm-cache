//! A Rock app's `rock.config.*`: Rock's `config` command, which its Podfile runs, replaces `project.ios` with what
//! `platformIOS(...)` gives cli-config-apple's `getProjectConfig` against the config's folder, or its literal `root`
//! (rock `packages/platform-ios/src/lib/platformIOS.ts`, `packages/config/src/lib/config.ts` at cb08140c). A string
//! literal `sourceDir` there joins rule 1's union; anything the scan cannot read for sure is a doubt.

use super::rock::{rock, Rock};
use super::strict::MAX_CHARS;
use super::tests_config::pick;

const HEAD: &str = "import { platformIOS } from '@rock-js/platform-ios';\nimport { platformAndroid } from \
                    '@rock-js/platform-android';\nimport { pluginMetro } from '@rock-js/plugin-metro';\n";

fn config(platforms: &str, rest: &str) -> String {
    format!("{HEAD}\nexport default {{\n  bundler: pluginMetro(),\n  platforms: {{\n    {platforms}\n  }},\n{rest}}};\n")
}

#[test]
fn a_literal_source_dir_in_platform_ios_joins_rule_1() {
    let rock = config(
        "ios: platformIOS({ sourceDir: './native/ios' }),\n    android: platformAndroid({ sourceDir: 'droid', \
         appName: 'a' }),",
        "  remoteCacheProvider: null,\n  usePrebuiltRNCore: false,\n  fingerprint: { extraSources: ['x'], env: \
         ['Y'] },\n",
    );
    let chosen = pick(&[
        ("rock.config.mjs", &rock),
        ("native/ios/Podfile", "pod"),
        ("native/ios/App.swift", "s"),
    ])
    .expect("no refusal");
    assert_eq!(chosen.tree_because, None);
    assert!(chosen.ios_dirs.contains("native/ios") && chosen.ios_dirs.contains("ios"));
    // With no sourceDir, cli-config-apple searches the config's folder as the CLI does: nothing joins for the app
    // there; for an app below it (the checkout's example app) Rock would search the folder above: a doubt.
    let bare = config("ios: platformIOS(),", "");
    let chosen = pick(&[("rock.config.mjs", &bare)]).expect("no refusal");
    assert_eq!(
        chosen.tree_because.as_deref(),
        Some("rock.config.mjs: names no sourceDir, so Rock searches the repo root, above the app")
    );
    // For the app at the config's own folder, that search is the one the CLI makes: no folder joins.
    let alone = pick(&[
        ("rock.config.mjs", &bare),
        (
            "packages/lib/example/package.json",
            "{\"name\": \"example\"}",
        ),
    ])
    .expect("no refusal");
    assert_eq!(alone.tree_because, None);
    assert!(
        alone.ios_dirs.contains("ios") && !alone.ios_dirs.contains(""),
        "{:?}",
        alone.ios_dirs
    );
    // A literal root moves the folder sourceDir is read from.
    let rooted = config(
        "ios: platformIOS({ sourceDir: 'ios' }),",
        "  root: './app',\n",
    );
    let chosen = pick(&[
        ("rock.config.ts", &rooted),
        ("app/ios/Podfile", "pod"),
        ("app/ios/A.swift", "s"),
    ])
    .expect("no refusal");
    assert_eq!(chosen.tree_because, None);
    assert!(chosen.ios_dirs.contains("app/ios"), "{:?}", chosen.ios_dirs);
    // A line comment a carriage return or a line separator ends, as JavaScript ends it.
    for end in ["\r", "\u{2028}"] {
        let text = format!("// head{end}{rock}");
        let chosen = pick(&[
            ("rock.config.mjs", &text),
            ("native/ios/Podfile", "pod"),
            ("native/ios/App.swift", "s"),
        ])
        .expect("no refusal");
        assert_eq!(chosen.tree_because, None, "{end:?}");
        assert!(chosen.ios_dirs.contains("native/ios"), "{end:?}");
    }
}

#[test]
fn each_key_rock_s_config_takes_is_read() {
    let head = format!(
        "{HEAD}import {{ pluginRepack }} from '@rock-js/plugin-repack';\nimport {{ providerGitHub }} from \
         '@rock-js/provider-github';\n"
    );
    let want = Ok(Rock {
        root: Some("app".to_string()),
        source_dir: Some("n/ios".to_string()),
        ios: true,
    });
    for provider in ["null", "'github'", "providerGitHub()"] {
        let text = format!(
            "{head}export default {{\n  root: 'app',\n  reactNativePath: './rn',\n  reactNativeVersion: '0.87',\n  \
             usePrebuiltRNCore: true,\n  remoteCacheProvider: {provider},\n  bundler: pluginMetro(),\n  plugins: \
             [pluginMetro(), pluginRepack(),],\n  fingerprint: {{ extraSources: ['a', 'b'], env: ['C'] }},\n  \
             platforms: {{\n    ios: platformIOS({{ port: 8081, sourceDir: 'n/ios', dev: true, x: null, y: ['a', \
             'b'] }}),\n    android: platformAndroid({{ port: 1, z: 'z' }}),\n  }},\n}};\n"
        );
        assert_eq!(rock(&text), want, "{provider}");
        // The longest config the reader reads, and one character more.
        let full = format!("{text}{}", " ".repeat(MAX_CHARS - text.chars().count()));
        assert_eq!(rock(&full), want, "{provider} at the cap");
        let past = format!("{full} ");
        let why = format!("line 1: a config of more than {MAX_CHARS} characters");
        assert_eq!(rock(&past), Err(why), "{provider} past the cap");
    }
    // An empty string names no folder.
    for root in ["''", "\"\""] {
        let text = config("ios: platformIOS(),", &format!("  root: {root},\n"));
        let why = rock(&text).expect_err("an empty root");
        assert!(why.ends_with("is no shape the reader reads: imports of Rock's packages, then export default {...}"), "{why}");
    }
}

#[test]
fn the_nearest_rock_config_above_an_app_is_the_one_it_reads() {
    // Rock searches up from where it runs: an app package with none of its own reads the root's, from the root.
    let rock = config(
        "ios: platformIOS({ sourceDir: './apps/m/native/ios' }),",
        "",
    );
    let chosen = pick(&[
        ("rock.config.mjs", &rock),
        (
            "apps/m/package.json",
            "{\"name\": \"m\", \"dependencies\": {\"react-native\": \"0.87.1\"}}",
        ),
        ("apps/m/ios/Podfile", "pod"),
        ("apps/m/native/ios/M.swift", "s"),
    ])
    .expect("no refusal");
    assert_eq!(chosen.tree_because, None);
    assert!(
        chosen.ios_dirs.contains("apps/m/native/ios"),
        "{:?}",
        chosen.ios_dirs
    );
}

#[test]
fn a_rock_config_the_scan_cannot_read_for_sure_is_a_doubt() {
    const SHAPE: &str =
        "is no shape the reader reads: imports of Rock's packages, then export default {...}";
    let ios = |arg: &str| config(&format!("ios: platformIOS({arg}),"), "");
    // Each names a sourceDir where it reads one, so the doubt is the shape's, not a search from above an app.
    let lit = "platformIOS({ sourceDir: 'n/ios' })";
    let cases = [
        ("a computed sourceDir", ios("{ sourceDir: path.join('a', 'ios') }"), SHAPE),
        ("a spread", ios("{ ...base }"), SHAPE),
        ("another key holding code", ios("{ sourceDir: 'n/ios', assets: [x] }"), SHAPE),
        (
            "a variable",
            format!("{HEAD}const ios = {lit};\nexport default {{ platforms: {{ ios }} }};\n"),
            SHAPE,
        ),
        (
            "platformIOS under another key",
            config(&format!("ios: {lit},\n    tv: platformIOS(),"), ""),
            SHAPE,
        ),
        (
            "two ios keys, the last of which JavaScript keeps",
            config(&format!("ios: {lit},\n    ios: platformIOS(),"), ""),
            "calls platformIOS more than once",
        ),
        (
            "platformIOS under another name",
            "import { platformIOS as apple } from '@rock-js/platform-ios';\nexport default { platforms: { ios: \
             apple({ sourceDir: 'n/ios' }) } };\n"
                .to_string(),
            SHAPE,
        ),
        (
            "platforms built elsewhere",
            format!("{HEAD}export default {{ platforms: makePlatforms() }};\n"),
            SHAPE,
        ),
        (
            "a root from the environment",
            config(&format!("ios: {lit},"), "  root: process.env.ROOT,\n"),
            SHAPE,
        ),
        (
            "a reactNativePath it resolves",
            config(&format!("ios: {lit},"), "  reactNativePath: require.resolve('react-native'),\n"),
            SHAPE,
        ),
        (
            "a plugin of Rock's that rewrites the native project",
            format!(
                "{HEAD}import {{ pluginExpoConfigPlugins }} from '@rock-js/plugin-expo-config-plugins';\nexport \
                 default {{ plugins: [pluginExpoConfigPlugins()], platforms: {{ ios: {lit} }} }};\n"
            ),
            SHAPE,
        ),
        (
            "a plugin from elsewhere",
            format!(
                "{HEAD}import {{ custom }} from 'my-plugin';\nexport default {{ plugins: [custom()], platforms: {{ \
                 ios: {lit} }} }};\n"
            ),
            SHAPE,
        ),
        (
            "commands",
            config(&format!("ios: {lit},"), "  commands: [{ name: 'x', description: 'y', action: () => {} }],\n"),
            SHAPE,
        ),
        (
            "sourceDir twice, the last of which JavaScript keeps",
            ios("{ sourceDir: 'n/ios', sourceDir: 'b' }"),
            "names sourceDir more than once",
        ),
        (
            "root twice",
            config(&format!("ios: {lit},"), "  root: './a',\n  root: '.',\n"),
            "names root more than once",
        ),
        (
            "code beside the export",
            format!("{HEAD}const x = 1;\nexport default {{ platforms: {{ ios: {lit} }} }};\n"),
            SHAPE,
        ),
    ];
    for (construct, text, why) in cases {
        let found = pick(&[
            ("rock.config.mjs", &text),
            ("n/ios/Podfile", "pod"),
            ("a/ios/A.swift", "s"),
        ]);
        let because = found.expect("no refusal").tree_because.unwrap_or_default();
        assert!(
            because.starts_with("rock.config.mjs line ") && because.ends_with(why),
            "{construct}: {because}"
        );
    }
    // The tokenizer reads a CR as the line terminator it is.
    let head = "import { platformIOS } from '@rock-js/platform-ios';\n";
    for (construct, text) in [
        ("an alias", "import { platformAndroid as platformIOS } from '@rock-js/platform-android';\nexport default {platforms: {ios: platformIOS({sourceDir: 'n/ios'})}};\n".to_string()),
        ("defineConfig", format!("{head}import {{ defineConfig }} from '@rock-js/config';\nexport default defineConfig({{platforms: {{ios: platformIOS()}}}});\n")),
        ("a re-export", "export { default } from './rock.base.js';\n".to_string()),
        ("a spread", format!("{head}export default {{...base, platforms: {{ios: platformIOS({{sourceDir: 'n/ios'}})}}}};\n")),
        ("code after the export", format!("{head}export default {{platforms: {{ios: platformIOS({{sourceDir: 'n/ios'}})}}}};\nconsole.log(1);\n")),
        ("platformIOS from another module", "import { platformIOS } from '@rock-js/platform-android';\nexport default {platforms: {ios: platformIOS({sourceDir: 'n/ios'})}};\n".to_string()),
    ] {
        let found = pick(&[("rock.config.mjs", &text), ("n/ios/Podfile", "pod")]).expect("no refusal");
        let because = found.tree_because.unwrap_or_default();
        assert!(because.ends_with(SHAPE), "{construct}: {because}");
    }
    let cr = format!("// x\r{head}\rexport default {{platforms: {{ios: platformIOS({{sourceDir: 'n/ios'}})}}}};\r");
    let chosen = pick(&[("rock.config.mjs", &cr), ("n/ios/Podfile", "pod")]).expect("no refusal");
    assert_eq!(chosen.tree_because, None);
    assert!(chosen.ios_dirs.contains("n/ios"));
    // Two configs in one folder, and one in a folder that is no package's, are doubts too.
    let bare = config("ios: platformIOS({ sourceDir: 'n/ios' }),", "");
    let files = |a: &'static str, b: Option<&'static str>| {
        let mut f = vec![(a, bare.as_str()), ("n/ios/Podfile", "pod")];
        f.extend(b.map(|b| (b, bare.as_str())));
        f
    };
    let two = pick(&files("rock.config.mjs", Some("rock.config.js"))).expect("no refusal");
    assert!(two
        .tree_because
        .is_some_and(|b| b.contains("Rock sets the iOS project there")));
    let stray = pick(&files("apps/rock.config.ts", None)).expect("no refusal");
    assert!(stray
        .tree_because
        .is_some_and(|b| b.contains("Rock sets the iOS project there")));
}

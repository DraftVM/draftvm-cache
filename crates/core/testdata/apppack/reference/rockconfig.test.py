#!/usr/bin/env python3
"""The table test of rockconfig.py: python3 -I rockconfig.test.py (exit 1 on any failing case).

Made-up rock.config.* texts in Rock's own shape (its template and test apps at cb08140c), each with what the reader
reads or the doubt, which names its line. The Rust port is checked on the same shapes by apppack/recipe_rn/tests_rock.rs.
"""
import importlib.util
import sys
from pathlib import Path

_spec = importlib.util.spec_from_file_location("rockconfig", Path(__file__).with_name("rockconfig.py"))
_k = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(_k)

HEAD = ("import { platformIOS } from '@rock-js/platform-ios';\nimport { platformAndroid } from '@rock-js/platform-android';"
        "\nimport { pluginMetro } from '@rock-js/plugin-metro';\n")
READ = [
    (HEAD + "export default {\n  bundler: pluginMetro(),\n  platforms: {\n    ios: platformIOS({ sourceDir: './native/ios' }),"
     "\n    android: platformAndroid({ sourceDir: 'droid', appName: 'a' }),\n  },\n  remoteCacheProvider: null,\n  "
     "usePrebuiltRNCore: false,\n  fingerprint: { extraSources: ['x'], env: ['Y'] },\n};\n", (None, "./native/ios", True)),
    (HEAD + "export default { platforms: { ios: platformIOS() } };", (None, None, True)),
    (HEAD + "export default { root: './app', platforms: { ios: platformIOS({ sourceDir: 'ios' }) } };", ("./app", "ios", True)),
    (HEAD + "export default { bundler: pluginMetro() };", (None, None, False)),
]
DOUBT = [
    HEAD + "export default { platforms: { ios: platformIOS({ sourceDir: path.join('a', 'ios') }) } };",
    HEAD + "export default { platforms: { ios: platformIOS({ ...base }) } };",
    HEAD + "export default { platforms: { ios: platformIOS({ sourceDir: 'ios', assets: [x] }) } };",
    HEAD + "const ios = platformIOS({ sourceDir: 'n/ios' });\nexport default { platforms: { ios } };",
    HEAD + "export default { platforms: { ios: platformIOS(), tv: platformIOS() } };",
    HEAD + "export default { platforms: { ios: platformIOS({ sourceDir: 'a' }), ios: platformIOS() } };",
    "import { platformIOS as apple } from '@rock-js/platform-ios';\nexport default { platforms: { ios: apple() } };",
    HEAD + "export default { platforms: makePlatforms() };",
    HEAD + "export default { root: process.env.ROOT, platforms: { ios: platformIOS() } };",
    HEAD + "export default { reactNativePath: require.resolve('react-native') };",
    HEAD + "import { pluginExpoConfigPlugins } from '@rock-js/plugin-expo-config-plugins';\nexport default { plugins: "
           "[pluginExpoConfigPlugins()] };",
    HEAD + "import { custom } from 'my-plugin';\nexport default { plugins: [custom()] };",
    HEAD + "export default { commands: [{ name: 'x', description: 'y', action: () => {} }] };",
    HEAD + "const x = 1;\nexport default { platforms: { ios: platformIOS() } };",
    "module.exports = {};",
]

# a key named twice is a doubt, though JavaScript keeps the last; a line comment ends at a
# carriage return or a line separator, as JavaScript ends it.
EXACT = [
    (HEAD + "export default { platforms: { ios: platformIOS({ sourceDir: 'a', sourceDir: 'b' }) } };",
     "line 4: names sourceDir more than once"),
    (HEAD + "export default { root: './a', root: '.', platforms: { ios: platformIOS() } };",
     "line 4: names root more than once"),
    ("// x\r" + HEAD + "export default { platforms: { ios: platformIOS({ sourceDir: 'apple' }) } };", (None, "apple", True)),
    ("// x\u2028" + HEAD + "export default { platforms: { ios: platformIOS({ sourceDir: 'apple' }) } };",
     (None, "apple", True)),
]


def main():
    cases = [(f"read: {t[len(HEAD):][:60]!r}", _k.rock(t) == want) for t, want in READ]
    cases += [(f"doubt: {t[-60:]!r}", isinstance(_k.rock(t), str)) for t in DOUBT]
    cases += [(f"exact: {t[-60:]!r}", _k.rock(t) == want) for t, want in EXACT]
    bad = [name for name, ok in cases if not ok]
    for name, ok in cases:
        print(("ok   " if ok else "FAIL ") + name)
    print(f"{len(cases) - len(bad)} of {len(cases)} passed")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())

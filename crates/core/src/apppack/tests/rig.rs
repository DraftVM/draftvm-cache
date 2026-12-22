//! One lane's world for the app pack's tests: a React Native checkout, the cache root, a kept tree with its product
//! and its build database.

use crate::apppack::testrepo::{build_db, names, ns, target, tree, Repo, LOCK, PACKAGE_JSON};
use crate::apppack::*;
use crate::buildcache::Namespace;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// A build's environment by name, as `Request::env` asks it.
type EnvLookup = dyn Fn(&str) -> Option<OsString> + Send + Sync;

pub struct Rig {
    /// The environment the build would run with, by name: none but what a test sets.
    pub env: Arc<Mutex<BTreeMap<String, String>>>,
    lookup: Box<EnvLookup>,
    pub repo: Repo,
    pub root: PathBuf,
    pub derived: PathBuf,
    pub app: PathBuf,
    pub packs: AppPacks,
    pub ns: Namespace,
    pub target: Target,
}

impl Rig {
    pub fn new(name: &str) -> Rig {
        let top = crate::tests::temp(name);
        let _ = fs::remove_dir_all(&top);
        fs::create_dir_all(&top).expect("the folder");
        let top = top.canonicalize().expect("the folder's path");
        let repo = Repo::at(top.join("ws"));
        repo.write(".gitignore", "local.cfg\nnode_modules/\n");
        // What npm leaves to say what it installed: without it a lockfile says only what was asked for.
        repo.write("node_modules/.package-lock.json", "installed");
        repo.write("package.json", PACKAGE_JSON);
        repo.write("package-lock.json", LOCK);
        repo.write("ios/Podfile", "pod");
        repo.write("ios/App.xcodeproj/project.pbxproj", "p");
        repo.write("src/App.tsx", "app");
        repo.write("config/build.yml", "flags: 1\n");
        repo.commit();
        let root = top.join("cache");
        let derived = root.join("derived/lane-1/repo/27B52");
        let app = derived.join("Build/Products/Debug-iphonesimulator/App.app");
        let env: Arc<Mutex<BTreeMap<String, String>>> = Arc::default();
        let seen = Arc::clone(&env);
        let rig = Rig {
            env,
            lookup: Box::new(move |name| {
                let env = seen.lock().unwrap_or_else(|e| e.into_inner());
                env.get(name).map(OsString::from)
            }),
            packs: AppPacks::open(&root).expect("the store"),
            ns: ns(),
            target: target(),
            repo,
            root,
            derived,
            app,
        };
        rig.product("binary 1");
        build_db(&rig.derived, &[]);
        rig
    }

    /// The product a build leaves: a plist, an executable, a framework with a link, an empty folder.
    pub fn product(&self, binary: &str) {
        let _ = fs::remove_dir_all(&self.app);
        for (path, body) in [
            ("Info.plist", "plist"),
            ("App", binary),
            ("Frameworks/X.framework/X", "x"),
        ] {
            fs::create_dir_all(self.app.join(path).parent().expect("a parent"))
                .expect("the folder");
            fs::write(self.app.join(path), body).expect("the file");
            fs::set_permissions(self.app.join(path), fs::Permissions::from_mode(0o644))
                .expect("chmod");
        }
        fs::set_permissions(self.app.join("App"), fs::Permissions::from_mode(0o755))
            .expect("chmod");
        fs::create_dir_all(self.app.join("PlugIns")).expect("an empty folder");
        std::os::unix::fs::symlink("X", self.app.join("Frameworks/X.framework/Current"))
            .expect("a link");
    }

    pub fn req(&self) -> Request<'_> {
        Request {
            ns: &self.ns,
            toolchain: "tools",
            target: &self.target,
            checkout: &self.repo.dir,
            always: false,
            env: &*self.lookup,
        }
    }

    /// Sets a variable of the build's environment, or unsets it.
    pub fn set_env(&self, name: &str, value: Option<&str>) {
        let mut env = self.env.lock().unwrap_or_else(|e| e.into_inner());
        match value {
            Some(value) => drop(env.insert(name.to_string(), value.to_string())),
            None => drop(env.remove(name)),
        }
    }

    pub fn built(&self) -> Built<'_> {
        Built {
            lane: "lane-1",
            // Now: every file a test wrote before this call is the build's input, none a later change.
            boundary: std::time::SystemTime::now(),
            derived_data: &self.derived,
            cache_root: &self.root,
            developer_dir: Path::new("/Applications/Xcode-27.2.0.app/Contents/Developer"),
            facts: "{\"bundleId\":\"com.x\"}",
        }
    }

    /// The miss a lookup answers: its key, why, and what the lookup deleted.
    pub fn missed(&self) -> (PackKey, Miss, Vec<String>) {
        match self.packs.decide(&self.req()) {
            Decision::Miss { key, miss, dropped } => (key, miss, dropped),
            other => panic!("not a miss: {other:?}"),
        }
    }

    /// The miss a first lookup answers, as its key.
    pub fn miss(&self) -> PackKey {
        self.missed().0
    }

    /// The product recorded under `key` by a build that started now.
    pub fn record(&self, key: &PackKey) -> Recorded {
        self.record_at(key, std::time::SystemTime::now())
    }

    /// The product recorded under `key` by a build that started at `started`.
    pub fn record_at(&self, key: &PackKey, started: std::time::SystemTime) -> Recorded {
        let built = Built {
            boundary: started,
            ..self.built()
        };
        self.packs
            .record(&self.req(), key, &self.app, &built)
            .expect("recorded")
    }

    /// A lookup, the build's product recorded under its key, and that key.
    pub fn build(&self) -> PackKey {
        let key = self.miss();
        let recorded = self.record(&key);
        assert!(matches!(recorded, Recorded::Stored), "{recorded:?}");
        key
    }

    pub fn hit(&self) -> Pack {
        match self.packs.decide(&self.req()) {
            Decision::Hit { pack } => pack,
            other => panic!("not a hit: {other:?}"),
        }
    }

    pub fn is_hit(&self) -> bool {
        matches!(self.packs.decide(&self.req()), Decision::Hit { .. })
    }

    /// The hit materialised into a folder of the cache root, entry by entry.
    pub fn served(&self) -> BTreeMap<String, String> {
        let into = self.root.join("out");
        fs::create_dir_all(&into).expect("the folder");
        let bundle = self.packs.materialize(&self.hit(), &into);
        tree(&bundle.expect("materialised"))
    }

    /// The miss of a lookup whose inputs changed: its key and what changed.
    pub fn changed(&self) -> (PackKey, Changed) {
        match self.missed() {
            (key, Miss::InputsChanged { changed, .. }, _) => (key, changed),
            other => panic!("not a change of inputs: {other:?}"),
        }
    }

    /// Why a lookup is off.
    pub fn off(&self) -> (PackOff, String) {
        match self.packs.decide(&self.req()) {
            Decision::Off { reason, detail } => (reason, detail),
            other => panic!("not off: {other:?}"),
        }
    }

    /// The build database's node of a file of the checkout.
    pub fn node(&self, rel: &str) -> String {
        format!("N{}", self.repo.dir.join(rel).display())
    }

    pub fn keys(&self) -> Vec<String> {
        names(&self.packs.dir().join("keys"))
    }
}

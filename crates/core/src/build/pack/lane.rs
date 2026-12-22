//! When a build has a pack lookup at all, and what the lookup is of: the device, the namespace, the request's
//! digest and the target. Every way to none is an `off` with its reason; none is an error.

use super::super::{build_dir, xcodebuild_var, BuildRequest};
use super::product::MOVERS;
use super::{Tools, Wanted};
use crate::apppack::checks::Version;
use crate::apppack::device::simctl::Udid;
use crate::apppack::device::Devices;
use crate::apppack::{AppPacks, Destination, Request, Target};
use crate::buildcache::{AgentArgs, BuildCache, Env, Namespace, ALWAYS};
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

/// One device's lane through the pack: everything a lookup, a record and a start need.
pub(super) struct Lane<'a> {
    pub(super) packs: AppPacks,
    pub(super) devices: Devices,
    pub(super) udid: &'a Udid,
    pub(super) runtime: Version,
    pub(super) ns: Namespace,
    pub(super) toolchain: String,
    pub(super) target: Target,
    pub(super) checkout: PathBuf,
    pub(super) always: bool,
    pub(super) cache: &'a BuildCache,
    /// The lane's kept tree, beside which the seconds of its last passing build are kept (`times::last_build`).
    pub(super) kept_tree: &'a Path,
    pub(super) plutil: &'a Path,
    /// A variable as `xcodebuild` will get it, which the key reads where a config names one.
    xcodebuild_env: Variables<'a>,
}

/// A variable's value by its name, `None` unset.
type Variables<'a> = Box<dyn Fn(&str) -> Option<OsString> + Sync + 'a>;

impl<'a> Lane<'a> {
    /// The lane of `wanted.device` for the admitted arguments `agent` and the request's digest `asked`, built with
    /// `env`, or why this build has no lookup: the `off` reason and one sentence.
    pub(super) fn ready(
        tools: &Tools<'a>,
        req: &BuildRequest,
        app: &str,
        cache: &'a BuildCache,
        env: &'a Env,
        wanted: &'a Wanted,
        (agent, asked): &(AgentArgs, String),
    ) -> Result<Lane<'a>, (&'static str, String)> {
        let Some(udid) = &wanted.device else {
            return Err(("no_device", "no --device was given".into()));
        };
        if let Some(action) = agent.actions().find(|a| !["build", "clean"].contains(a)) {
            let why = format!("the arguments ask for {action}, and a pack answers a build only");
            return Err(("not_a_build", why));
        }
        // A hit cannot put the app where such a build asks for it, nor can `find` read it there: no lookup, no record.
        let moved = |name: &&str| agent.sets(name) || agent.xcconfig_sets(name);
        if let Some(name) = MOVERS.iter().copied().find(moved) {
            let why = format!(
                "the build sets {name}, which makes the app outside the kept tree's products folder, so no pack \
                 stands for it"
            );
            return Err(("product_moved", why));
        }
        let device = match tools.simctl.device(udid) {
            Ok(Some(device)) => device,
            Ok(None) => {
                let why = format!("the device set has no device {}", udid.as_str());
                return Err(("no_device", why));
            }
            Err(e) => return Err(("no_device", format!("the devices could not be listed: {e}"))),
        };
        if !device.booted {
            let why = format!("device {} is not booted", udid.as_str());
            return Err(("no_device", why));
        }
        let Some(runtime) = device.ios() else {
            let why = format!("device {} runs {}, not iOS", udid.as_str(), device.runtime);
            return Err(("no_device", why));
        };
        let no_store = |e: io::Error| match e.kind() {
            io::ErrorKind::PermissionDenied => ("store_untrusted", e.to_string()),
            _ => ("no_store", format!("the app store cannot be used: {e}")),
        };
        let packs = AppPacks::open(&cache.root).map_err(no_store)?;
        let devices = Devices {
            simctl: tools.simctl.clone(),
            dir: packs.shared().join("devices"),
        };
        let archs = ALWAYS.iter().find(|(k, _)| *k == "ARCHS").map(|(_, v)| *v);
        let destination = match req.destination.contains("Simulator") {
            true => Destination::Simulator {
                device_type: device.device_type,
                runtime: device.runtime,
            },
            false => Destination::Device,
        };
        Ok(Lane {
            packs,
            devices,
            udid,
            runtime,
            ns: cache.namespace(app),
            toolchain: asked.to_string(),
            target: Target {
                scheme: req.scheme.clone(),
                configuration: req.configuration.clone(),
                archs: archs.unwrap_or_default().to_string(),
                destination,
            },
            checkout: build_dir(req),
            always: wanted.always,
            cache,
            kept_tree: &env.derived_data,
            plutil: tools.plutil,
            xcodebuild_env: Box::new(|name| xcodebuild_var(env, &wanted.environment, name)),
        })
    }

    pub(super) fn request(&self) -> Request<'_> {
        Request {
            ns: &self.ns,
            toolchain: &self.toolchain,
            target: &self.target,
            checkout: &self.checkout,
            always: self.always,
            env: &*self.xcodebuild_env,
        }
    }
}

//! The three protos in `proto/` compiled with the protoc that `protoc-bin-vendored` ships (macOS arm64 and Linux x86_64
//! among its targets), so neither a Mac nor CI's ubuntu runner needs a system protoc.

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // SAFETY: a build script is one thread; nothing else reads the environment while it is set.
    unsafe { std::env::set_var("PROTOC", protoc_bin_vendored::protoc_bin_path()?) };
    // BTreeMap for `Value.entries`: a value's bytes on disk are then one encoding, so a repeated put compares equal.
    tonic_prost_build::configure()
        .btree_map(".")
        // `cas-stats --json` prints the reply as it is, so the field names are written once, in the proto.
        .type_attribute(
            ".draftvm.buildcache.v1.StatsReply",
            "#[derive(serde::Serialize)]",
        )
        .compile_protos(
            &[
                "proto/compilation_caching_kv.proto",
                "proto/compilation_caching_cas.proto",
                "proto/counts.proto",
            ],
            &["proto"],
        )?;
    Ok(())
}

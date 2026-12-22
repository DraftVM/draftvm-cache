//! The generated messages and services of `proto/` (build.rs).

/// `compilation_cache_service.keyvalue.v1`: `KeyValueDB`, the action cache.
pub mod kv {
    tonic::include_proto!("compilation_cache_service.keyvalue.v1");
}

/// `compilation_cache_service.cas.v1`: `CASDBService`, the blobs.
pub mod cas {
    tonic::include_proto!("compilation_cache_service.cas.v1");
}

/// `draftvm.buildcache.v1`: `Counts`, ours.
pub mod counts {
    tonic::include_proto!("draftvm.buildcache.v1");
}

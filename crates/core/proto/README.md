# Protocol files

- `compilation_caching_kv.proto` and `compilation_caching_cas.proto` are copied unchanged, licence header included (Apache-2.0 WITH LLVM-exception), from [Swift's LLVM fork](https://github.com/swiftlang/llvm-project/tree/fb5f84d903a3b4e7aea15cd5666598a46f56c833/llvm/lib/RemoteCachingService/RemoteCacheProto), branch `swift/release/6.4.2`. Their licence is in `LICENSE-LLVM.txt`. Don't edit them; replace them from a newer commit.
- `counts.proto` is ours: hit and miss counts and the store's state.

`build.rs` compiles all three with a vendored `protoc`.

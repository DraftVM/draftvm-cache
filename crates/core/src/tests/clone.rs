//! Blobs as APFS clones through the socket: a large `Load` asked to disk is a path in the lane's spool holding the
//! blob's bytes, every other `Load` and every failed clone is inline bytes, and a `Save` by `file_path` lands a clone
//! that later writes to the plugin's file do not reach. Off APFS every clone falls back, and the tests check the
//! fallback instead.

use super::{scratch, start, uid};
use crate::client::{connect, counts, stats};
use crate::rpc::cas::casdb_service_client::CasdbServiceClient;
use crate::rpc::cas::{
    cas_bytes, cas_load_response, cas_save_response, CasBlob, CasBytes, CasDataId, CasLoadRequest,
    CasSaveRequest,
};
use crate::store::{clone_supported, hex};
use sha2::{Digest, Sha256};
use std::fs;
use std::os::unix::fs::{symlink, DirBuilderExt};
use std::path::{Path, PathBuf};
use tonic::transport::Channel;

type Cas = CasdbServiceClient<Channel>;

async fn save(c: &mut Cas, contents: cas_bytes::Contents) -> Vec<u8> {
    let r = c
        .save(CasSaveRequest {
            data: Some(CasBlob {
                blob: Some(CasBytes {
                    contents: Some(contents),
                }),
            }),
        })
        .await
        .unwrap()
        .into_inner();
    match r.contents {
        Some(cas_save_response::Contents::CasId(id)) => id.id,
        other => panic!("Save answered {other:?}"),
    }
}

/// What a `Load` answered: the inline bytes, or the path it named.
#[derive(Debug, PartialEq)]
enum Got {
    Bytes(Vec<u8>),
    Path(PathBuf),
}

async fn load(c: &mut Cas, id: &[u8], write_to_disk: bool) -> Got {
    let r = c
        .load(CasLoadRequest {
            cas_id: Some(CasDataId { id: id.to_vec() }),
            write_to_disk,
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(r.outcome, cas_load_response::Outcome::Success as i32);
    match r.contents {
        Some(cas_load_response::Contents::Data(b)) => match b.blob.and_then(|b| b.contents) {
            Some(cas_bytes::Contents::Data(d)) => Got::Bytes(d),
            Some(cas_bytes::Contents::FilePath(p)) => Got::Path(p.into()),
            None => panic!("a Load with no bytes"),
        },
        other => panic!("Load answered {other:?}"),
    }
}

fn spool(root: &Path) -> PathBuf {
    root.join("spool").join(uid().to_string())
}

fn make_spool(root: &Path) {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(spool(root))
        .unwrap();
}

#[tokio::test]
async fn a_large_load_asked_to_disk_is_a_clone_in_the_lanes_spool() {
    let root = scratch("clone-load");
    let clones = clone_supported(&root);
    assert!(
        clones || !cfg!(target_os = "macos"),
        "a Mac's temp folder is APFS: these tests must clone there"
    );
    let s = start(&root).await;
    make_spool(&root);
    let mut cas = Cas::new(connect(&s.socket).await.unwrap());
    let big: Vec<u8> = (0..65_536).map(|i| (i % 251) as u8).collect();
    let id = save(&mut cas, cas_bytes::Contents::Data(big.clone())).await;
    let small = save(&mut cas, cas_bytes::Contents::Data(vec![7; 65_535])).await;

    let got = load(&mut cas, &id, true).await;
    let c = counts(&s.socket, uid()).await.unwrap();
    assert_eq!(
        c.bytes_out, 65_536,
        "a Load counts its blob's length out, as a clone or as bytes"
    );
    if clones {
        let Got::Path(p) = &got else {
            panic!("a large Load to disk on APFS: {got:?}")
        };
        assert!(p.starts_with(spool(&root)), "{}", p.display());
        assert!(p
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with(&hex(&id)));
        assert_eq!(
            fs::read(p).unwrap(),
            big,
            "the clone holds the blob's bytes"
        );
        // The plugin deletes the file once it holds it; the store's blob is untouched by that.
        fs::remove_file(p).unwrap();
        assert_eq!(load(&mut cas, &id, false).await, Got::Bytes(big.clone()));
    } else {
        assert_eq!(
            got,
            Got::Bytes(big.clone()),
            "off APFS a Load falls back to bytes"
        );
    }
    assert_eq!(
        load(&mut cas, &id, false).await,
        Got::Bytes(big.clone()),
        "not asked to disk: bytes"
    );
    assert_eq!(
        load(&mut cas, &small, true).await,
        Got::Bytes(vec![7; 65_535]),
        "under 64 KiB: bytes"
    );

    // No spool, then a spool that is a link: bytes, each counted, the first logged.
    fs::remove_dir(spool(&root)).unwrap();
    assert_eq!(load(&mut cas, &id, true).await, Got::Bytes(big.clone()));
    let elsewhere = root.join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    symlink(&elsewhere, spool(&root)).unwrap();
    assert_eq!(
        load(&mut cas, &id, true).await,
        Got::Bytes(big.clone()),
        "a linked spool is never followed"
    );
    assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
    assert_eq!(
        load(&mut cas, &id, true).await,
        Got::Bytes(big.clone()),
        "still linked: bytes"
    );

    let st = stats(&s.socket).await.unwrap();
    let fallbacks = if clones { 3 } else { 4 };
    assert_eq!(
        (st.loads_cloned, st.clone_fallbacks),
        (u64::from(clones), fallbacks)
    );
    let log = fs::read_to_string(&s.log).unwrap();
    assert_eq!(log.matches("a clone failed").count(), 1, "{log}");
    s.stop().await;
}

/// After a restart the store serves before it hashes: an unhashed blob is never cloned out, its first Load is bytes,
/// hashed on the way, and the next is a clone.
#[tokio::test]
async fn an_unhashed_blob_goes_as_bytes_once_then_as_a_clone() {
    let root = scratch("clone-unhashed");
    let clones = clone_supported(&root);
    let s = start(&root).await;
    make_spool(&root);
    let mut cas = Cas::new(connect(&s.socket).await.unwrap());
    let big = vec![3; 131_072];
    let id = save(&mut cas, cas_bytes::Contents::Data(big.clone())).await;
    s.stop().await;

    let s = start(&root).await;
    let mut cas = Cas::new(connect(&s.socket).await.unwrap());
    assert_eq!(stats(&s.socket).await.unwrap().unverified, 1);
    assert_eq!(
        load(&mut cas, &id, true).await,
        Got::Bytes(big.clone()),
        "unhashed: bytes"
    );
    let second = load(&mut cas, &id, true).await;
    assert_eq!(matches!(second, Got::Path(_)), clones, "{second:?}");
    s.stop().await;
}

/// A `Save` by `file_path` lands a clone: the blob's id is its bytes' hash, the plugin's file stays, and the plugin
/// writing that file afterwards changes nothing in the store.
#[tokio::test]
async fn a_save_by_file_path_lands_a_clone_the_plugins_later_writes_do_not_reach() {
    let root = scratch("clone-save");
    let clones = clone_supported(&root);
    let s = start(&root).await;
    let plugin = root.join("plugin").join("a").join("27B52");
    fs::create_dir_all(&plugin).unwrap();
    let mut cas = Cas::new(connect(&s.socket).await.unwrap());
    let blob = vec![0x5a; 70_000];
    let file = plugin.join("temp-1-leaf.1.v1.lnk");
    fs::write(&file, &blob).unwrap();
    let id = save(
        &mut cas,
        cas_bytes::Contents::FilePath(file.display().to_string()),
    )
    .await;
    assert_eq!(id, Sha256::digest(&blob).to_vec());
    assert!(
        fs::exists(&file).unwrap(),
        "the service never moves the plugin's file"
    );
    fs::write(&file, b"the plugin reused its file").unwrap();
    assert_eq!(load(&mut cas, &id, false).await, Got::Bytes(blob));
    let st = stats(&s.socket).await.unwrap();
    assert_eq!(
        (st.saves_cloned, st.clone_fallbacks),
        (u64::from(clones), u64::from(!clones))
    );
    let tmp = root.join("store/27B52/tmp");
    assert_eq!(
        fs::read_dir(&tmp).map(|d| d.count()).unwrap_or(0),
        0,
        "no temporary file is left"
    );
    s.stop().await;
}

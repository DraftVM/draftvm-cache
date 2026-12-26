//! The static checks against hand-made products: the table of refusals, Mach-O headers byte by byte from Apple's
//! headers, and `read` through a fake `plutil` (everywhere) and the real one (macOS).
use super::*;
use crate::tests::scratch;
use std::fs;
use std::path::PathBuf;

const RUNTIME: Version = Version([27, 0, 0]);

fn product() -> Product {
    Product {
        bundle_id: "dev.draftvm.Shopper".into(),
        platform: "iphonesimulator".into(),
        xcode_build: "27B52".into(),
        min_os: Version([17, 0, 0]),
        arm64: true,
    }
}

#[test]
fn a_product_failing_a_static_check_is_refused_with_its_reason() {
    let with = |change: fn(&mut Product)| {
        let mut p = product();
        change(&mut p);
        check(&p, "27B52", RUNTIME)
    };
    assert_eq!(with(|_| ()), Ok(()));
    assert_eq!(
        with(|p| p.platform = "iphoneos".into()),
        Err(Invalid::DeviceBuild)
    );
    assert_eq!(with(|p| p.arm64 = false), Err(Invalid::NoArm64));
    assert_eq!(
        with(|p| p.xcode_build = "27A9275".into()),
        Err(Invalid::OtherXcodeBuild)
    );
    assert_eq!(with(|p| p.min_os = Version([27, 0, 0])), Ok(()));
    assert_eq!(with(|p| p.min_os = Version([26, 5, 9])), Ok(()));
    assert_eq!(
        with(|p| p.min_os = Version([27, 0, 1])),
        Err(Invalid::MinOsAboveRuntime)
    );
    assert_eq!(
        with(|p| p.min_os = Version([27, 1, 0])),
        Err(Invalid::MinOsAboveRuntime)
    );
    assert_eq!(
        with(|p| p.min_os = Version([28, 0, 0])),
        Err(Invalid::MinOsAboveRuntime)
    );
    let all = |p: &mut Product| {
        p.platform = "iphoneos".into();
        p.arm64 = false;
        p.xcode_build = "1".into();
        p.min_os = Version([99, 0, 0]);
    };
    assert_eq!(with(all), Err(Invalid::DeviceBuild));
    assert_eq!(
        with(|p| {
            p.arm64 = false;
            p.xcode_build = "1".into();
            p.min_os = Version([99, 0, 0]);
        }),
        Err(Invalid::NoArm64)
    );
    assert_eq!(
        with(|p| {
            p.xcode_build = "1".into();
            p.min_os = Version([99, 0, 0]);
        }),
        Err(Invalid::OtherXcodeBuild)
    );
}

#[test]
fn the_reasons_are_the_results_words() {
    assert_eq!(Invalid::DeviceBuild.as_str(), "device_build");
    assert_eq!(Invalid::NoArm64.as_str(), "no_arm64");
    assert_eq!(Invalid::MinOsAboveRuntime.as_str(), "min_os_above_runtime");
    assert_eq!(Invalid::OtherXcodeBuild.as_str(), "other_xcode_build");
}

#[test]
fn a_version_is_one_to_three_numbers_and_nothing_else() {
    assert_eq!("17".parse(), Ok(Version([17, 0, 0])));
    assert_eq!("17.4".parse(), Ok(Version([17, 4, 0])));
    assert_eq!("17.4.1".parse(), Ok(Version([17, 4, 1])));
    for no in ["", "17.", ".4", "17.4.1.2", "17.x", "v17", "17 .4", "-1"] {
        assert!(no.parse::<Version>().is_err(), "{no:?}");
    }
    assert!(Version([26, 5, 0]) < Version([27, 0, 0]));
    assert!(Version([27, 0, 1]) > Version([27, 0, 0]));
}

/// A version reads as a runtime's name writes it, the patch only when there is one: an uploaded app's refusal names both.
#[test]
fn a_version_reads_as_a_runtime_names_it() {
    assert_eq!(Version([26, 5, 0]).to_string(), "26.5");
    assert_eq!(Version([27, 0, 0]).to_string(), "27.0");
    assert_eq!(Version([26, 5, 1]).to_string(), "26.5.1");
    assert_eq!(Version([26, 0, 1]).to_string(), "26.0.1");
}

// Mach-O headers as the files hold them. A thin 64-bit file is little-endian: MH_MAGIC_64 0xfeedfacf, then the CPU
// type. A fat file is big-endian: the magic, the slice count, then per slice the CPU type, subtype, offset, size and
// alignment (32-bit offsets under FAT_MAGIC, 64-bit and a reserved word under FAT_MAGIC_64).
pub(crate) const ARM64_LE: [u8; 4] = [0x0c, 0x00, 0x00, 0x01];
const X86_64_LE: [u8; 4] = [0x07, 0x00, 0x00, 0x01];
const ARM64_BE: [u8; 4] = [0x01, 0x00, 0x00, 0x0c];
const X86_64_BE: [u8; 4] = [0x01, 0x00, 0x00, 0x07];

pub(crate) fn thin(cpu: [u8; 4]) -> Vec<u8> {
    let mut v = vec![0xcf, 0xfa, 0xed, 0xfe];
    v.extend(cpu);
    v.extend([0u8; 24]);
    v
}

fn fat(magic_last: u8, entry: usize, cpus: &[[u8; 4]]) -> Vec<u8> {
    let mut v = vec![0xca, 0xfe, 0xba, magic_last, 0, 0, 0, cpus.len() as u8];
    for cpu in cpus {
        v.extend(cpu);
        v.extend(vec![0u8; entry - 4]);
    }
    v
}

#[test]
fn an_arm64_slice_is_found_in_thin_and_fat_files_and_nowhere_else() {
    assert!(arm64_slice(&thin(ARM64_LE)));
    assert!(!arm64_slice(&thin(X86_64_LE)));
    assert!(
        !arm64_slice(&thin(ARM64_BE)),
        "a thin file's CPU is little-endian"
    );
    assert!(arm64_slice(&fat(0xbe, 20, &[X86_64_BE, ARM64_BE])));
    assert!(arm64_slice(&fat(0xbe, 20, &[ARM64_BE, X86_64_BE])));
    assert!(!arm64_slice(&fat(0xbe, 20, &[X86_64_BE])));
    assert!(
        !arm64_slice(&fat(0xbe, 20, &[X86_64_BE, ARM64_LE])),
        "a fat file's CPU is big-endian"
    );
    assert!(arm64_slice(&fat(0xbf, 32, &[X86_64_BE, ARM64_BE])));
    assert!(!arm64_slice(&fat(0xbf, 32, &[X86_64_BE, X86_64_BE])));
    // The count bounds the walk: a slice past it is no slice.
    let mut one_of_two = fat(0xbe, 20, &[X86_64_BE, ARM64_BE]);
    one_of_two[7] = 1;
    assert!(!arm64_slice(&one_of_two));
    // The CPU type is the entry's first word only: arm64's value as a subtype is not a slice.
    let mut subtype = fat(0xbe, 20, &[X86_64_BE]);
    subtype[12..16].copy_from_slice(&ARM64_BE);
    assert!(!arm64_slice(&subtype));
    // A 32-bit thin file (MH_MAGIC 0xfeedface), a script, nothing.
    let mut thin32 = thin(ARM64_LE);
    thin32[0] = 0xce;
    assert!(!arm64_slice(&thin32));
    assert!(!arm64_slice(b"#!/bin/sh\nexit 0\n"));
    assert!(!arm64_slice(b""));
}

/// A header is a product's bytes, which an agent's build writes: every cut of every fixture answers, and a count of
/// four billion slices ends at the bytes held.
#[test]
fn a_cut_or_lying_header_has_no_slice_and_ends() {
    for whole in [
        thin(ARM64_LE),
        fat(0xbe, 20, &[X86_64_BE, ARM64_BE]),
        fat(0xbf, 32, &[X86_64_BE, ARM64_BE]),
    ] {
        for cut in 0..whole.len() {
            let _ = arm64_slice(&whole[..cut]);
        }
        // Cut before the arm64 slice's CPU type is whole: not found.
        assert!(!arm64_slice(&whole[..7]));
    }
    let lying = [
        0xca, 0xfe, 0xba, 0xbe, 0xff, 0xff, 0xff, 0xff, 0x01, 0x00, 0x00, 0x07,
    ];
    let t0 = std::time::Instant::now();
    assert!(!arm64_slice(&lying));
    let mut found = lying.to_vec();
    found.extend([0u8; 16]);
    found.extend(ARM64_BE);
    assert!(arm64_slice(&found));
    // Four billion steps would take seconds; the walk is three.
    assert!(t0.elapsed() < std::time::Duration::from_secs(2));
}

/// macOS's own `ls` is a fat file with an arm64 slice (arm64e, the same CPU type).
#[cfg(target_os = "macos")]
#[test]
fn a_real_fat_binary_has_its_arm64_slice() {
    let mut head = Vec::new();
    File::open("/bin/ls")
        .unwrap()
        .take(HEAD)
        .read_to_end(&mut head)
        .unwrap();
    assert!(arm64_slice(&head));
}

/// A fake `plutil` that answers only the call `string_at` makes, from a list of `KEY=VALUE` lines, with the real
/// tool's exit 1 and message for a key it lacks; `KEY=` is an empty string, a newline and exit 0 as the real tool's.
pub(crate) fn fake_plutil(dir: &Path) -> PathBuf {
    let path = dir.join("plutil");
    crate::tests::script(
        &path,
        r#"#!/bin/sh
[ "$1 $3 $4 $5 $6 $7" = "-extract raw -expect string -o -" ] && [ $# -eq 8 ] || { echo "fake plutil: $*" >&2; exit 2; }
grep -q "^$2=" "$8" || { echo "$8: Could not extract value, error: No value at that key path or invalid key path: $2" >&2; exit 1; }
sed -n "s/^$2=//p" "$8"
"#,
    );
    path
}

pub(crate) const INFO: &str =
    "CFBundleIdentifier=dev.draftvm.Shopper\nCFBundleExecutable=Shopper\n\
                    DTPlatformName=iphonesimulator\nDTXcodeBuild=27B52\nMinimumOSVersion=17.0\n";

/// `<dir>/Shopper.app` with `info` as its `Info.plist` and a thin arm64 executable.
fn app(dir: &Path, info: &str) -> PathBuf {
    let app = dir.join("Shopper.app");
    fs::create_dir_all(&app).unwrap();
    fs::write(app.join("Info.plist"), info).unwrap();
    fs::write(app.join("Shopper"), thin(ARM64_LE)).unwrap();
    app
}

#[test]
fn a_products_facts_are_read_from_its_info_plist_and_executable() {
    let dir = scratch("apppack-checks-read");
    let plutil = fake_plutil(&dir);
    let app = app(&dir, INFO);
    assert_eq!(read(&plutil, &app).unwrap(), product());
    fs::write(app.join("Shopper"), thin(X86_64_LE)).unwrap();
    assert!(!read(&plutil, &app).unwrap().arm64);
}

/// A product that cannot be judged is an error naming what is missing, never a product with a guess in it.
#[test]
fn a_product_that_cannot_be_read_is_an_error() {
    let dir = scratch("apppack-checks-unreadable");
    let plutil = fake_plutil(&dir);
    for key in [
        "CFBundleIdentifier",
        "CFBundleExecutable",
        "DTPlatformName",
        "DTXcodeBuild",
        "MinimumOSVersion",
    ] {
        let without: String = INFO
            .lines()
            .filter(|l| !l.starts_with(key))
            .map(|l| format!("{l}\n"))
            .collect();
        let e = read(&plutil, &app(&dir, &without)).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidData, "{key}");
        assert!(e.to_string().contains(&format!("no string {key}")), "{e}");
        // An empty string is no value of a product's either.
        let e = read(&plutil, &app(&dir, &format!("{without}{key}=\n"))).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidData, "{key} empty");
        assert!(e.to_string().contains(&format!("no string {key}")), "{e}");
    }
    let e = read(&plutil, &app(&dir, &INFO.replace("17.0", "seventeen"))).unwrap_err();
    assert!(
        e.to_string().contains("\"seventeen\" is no OS version"),
        "{e}"
    );
    // The executable's name never leaves the `.app`: a file beside it with a valid header is not read.
    fs::write(dir.join("outside"), thin(ARM64_LE)).unwrap();
    for name in ["../outside", "/bin/ls", "a/b", ".."] {
        let named = INFO.replace(
            "CFBundleExecutable=Shopper",
            &format!("CFBundleExecutable={name}"),
        );
        let e = read(&plutil, &app(&dir, &named)).unwrap_err();
        assert!(e.to_string().contains("is not a file name"), "{name}: {e}");
    }
    let app = app(&dir, INFO);
    fs::remove_file(app.join("Shopper")).unwrap();
    assert_eq!(
        read(&plutil, &app).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
    fs::remove_file(app.join("Info.plist")).unwrap();
    assert!(read(&plutil, &app).is_err());
}

/// A value is `plutil`'s exit 0 and a string, an empty one too; words beside a failure are no value.
#[test]
fn a_key_is_read_only_from_a_call_that_succeeded() {
    let dir = scratch("apppack-checks-string");
    let plutil = dir.join("plutil");
    let answer = |script: &str| {
        crate::tests::script(&plutil, &format!("#!/bin/sh\n{script}\n"));
        string_at(&plutil, Path::new("Info.plist"), "DTXcodeBuild").map_err(|e| e.to_string())
    };
    assert_eq!(answer("echo 27B52"), Ok("27B52".into()));
    assert_eq!(
        answer("printf '27B52 \\n\\n'"),
        Ok("27B52 \n".into()),
        "only the tool's own newline goes"
    );
    assert_eq!(answer("echo"), Ok(String::new()), "an empty string");
    assert!(
        answer("echo 27B52; exit 1").is_err(),
        "words beside a failure"
    );
    assert_eq!(
        answer("echo 'expected to be string but is array' >&2; exit 1"),
        Err("Info.plist has no string DTXcodeBuild: expected to be string but is array".into())
    );
}

/// The real `plutil` reads an XML and a binary `Info.plist` to the product the fake's lines give, a date and an
/// array beside the strings (what `-convert json` fails on), and refuses a key of another type.
#[cfg(target_os = "macos")]
#[test]
fn the_real_plutil_reads_xml_and_binary_lists_as_the_fake_does() {
    let dir = scratch("apppack-checks-plutil");
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>dev.draftvm.Shopper</string>
<key>CFBundleExecutable</key><string>Shopper</string>
<key>DTPlatformName</key><string>iphonesimulator</string>
<key>DTXcodeBuild</key><string>27B52</string>
<key>MinimumOSVersion</key><string>17.0</string>
<key>Built</key><date>2026-11-13T00:00:00Z</date>
<key>UIDeviceFamily</key><array><integer>1</integer></array>
</dict></plist>
"#;
    let app = app(&dir, xml);
    assert_eq!(read(Path::new(PLUTIL), &app).unwrap(), product());
    let converted = crate::one_spawn::status(
        Command::new(PLUTIL)
            .args(["-convert", "binary1"])
            .arg(app.join("Info.plist")),
    )
    .unwrap();
    assert!(converted.success());
    assert!(fs::read(app.join("Info.plist"))
        .unwrap()
        .starts_with(b"bplist00"));
    assert_eq!(read(Path::new(PLUTIL), &app).unwrap(), product());
    let e = string_at(Path::new(PLUTIL), &app.join("Info.plist"), "UIDeviceFamily").unwrap_err();
    assert!(e.to_string().contains("no string UIDeviceFamily"), "{e}");
}

#[test]
fn extract_key_preserves_absent_vs_non_string_classification() {
    let info = Path::new("Info.plist");
    assert_eq!(
        extract_key(info, "K", Some(crate::cf::Pref::String("v".into()))).unwrap(),
        "v"
    );
    let missing = extract_key(info, "K", Some(crate::cf::Pref::Missing)).unwrap_err();
    assert_eq!(missing.kind(), io::ErrorKind::InvalidData);
    assert!(missing.to_string().contains(ABSENT), "{missing}");
    for other in [Some(crate::cf::Pref::NonString), None] {
        let e = extract_key(info, "K", other).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidData);
        assert!(!e.to_string().contains(ABSENT), "{e}");
    }
}

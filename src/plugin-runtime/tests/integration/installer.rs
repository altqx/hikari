use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use crate::common::{TempDir, TestSigner};
use hikari_minisign::Refusal;
use hikari_plugin_protocol::registry::FolderGrantRecord;
use hikari_plugin_runtime::installer::{
    Change, InstallRefusalKind, Installer, PluginFolders, keeps_its_key,
};
use hikari_plugin_runtime::package::{PackageFile, PackageProblemKind};
use hikari_plugin_runtime::program_clean_up::ProgramCleanUp;
use serde_json::json;

fn make_installer(root: &TempDir) -> Installer {
    Installer::new(
        PluginFolders {
            plugins: root.path.join("plugins"),
            data: root.path.join("plugin-data"),
            cache: root.path.join("cache"),
            compiled: root.path.join("compiled"),
            registry: root.path.join("plugins.json"),
        },
        1,
    )
}

fn pf(path: &str, data: &[u8]) -> PackageFile {
    PackageFile {
        path: path.to_owned(),
        data: data.to_vec(),
    }
}

fn manifest_json(id: &str, version: &str, extra: &str) -> String {
    format!(
        r#"{{"id": "{id}", "name": "Hello", "version": "{version}", "api": 1, "wasm": "plugin.wasm", "authors": ["Ana"]{extra}}}"#
    )
}

fn package_files(id: &str, version: &str, extra: &str) -> Vec<PackageFile> {
    vec![
        pf(
            "hikari-plugin.json",
            manifest_json(id, version, extra).as_bytes(),
        ),
        pf(
            "plugin.wasm",
            format!("return {{ version = '{version}' }}").as_bytes(),
        ),
    ]
}

fn package_bytes(id: &str, version: &str) -> Vec<u8> {
    format!("archive:{id}:{version}").into_bytes()
}

#[test]
fn an_unsigned_package_installs_unverified() {
    let dir = TempDir::new("inst1");
    let inst = make_installer(&dir);
    let bytes = package_bytes("com.example.hello", "1.0.0");
    let review = inst
        .review(
            &bytes,
            package_files("com.example.hello", "1.0.0", ""),
            None,
        )
        .expect("reviews");
    assert_eq!(review.change, Change::Install);
    assert!(review.signer.is_none());
    assert!(!review.needs_retrust);
    inst.install(&review, false).expect("installs");

    let reg = inst.registry().expect("registry");
    let entry = reg.get("com.example.hello").expect("installed");
    assert_eq!(entry.version, "1.0.0");
    assert!(entry.enabled);
    assert!(entry.key.is_none());
    assert!(
        inst.code_folder("com.example.hello")
            .join("plugin.wasm")
            .is_file()
    );
    assert!(inst.data_folder("com.example.hello").is_dir());
}

#[cfg(unix)]
#[test]
fn only_the_programs_in_the_manifest_can_run_after_an_install() {
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new("inst-programs");
    let inst = make_installer(&dir);
    let id = "com.example.hello";
    let tool = json!({"id": "tool", "title": "Tool", "platforms": {hikari_plugin_runtime::package::this_platform(): {"path": "bin/tool"}}});
    let extra = format!(
        r#", "permissions": {{"programs": "Runs it"}}, "contributes": {{"programs": [{tool}]}}"#
    );
    let mut files = package_files(id, "1.0.0", &extra);
    files.extend([pf("bin/tool", b"tool"), pf("bin/other", b"other")]);
    let review = inst
        .review(&package_bytes(id, "1.0.0"), files, None)
        .expect("reviews");
    inst.install(&review, false).expect("installs");

    let can_run = |file: &str| {
        let installed = inst.code_folder(id).join(file);
        fs::metadata(installed).unwrap().permissions().mode() & 0o111 != 0
    };
    assert!(can_run("bin/tool"));
    assert!(!can_run("bin/other") && !can_run("plugin.wasm"));
}

#[test]
fn a_signed_package_pins_its_key() {
    let dir = TempDir::new("inst2");
    let inst = make_installer(&dir);
    let author = TestSigner::numbered(1);
    let extra = format!(r#", "publicKey": "{}""#, author.public.text());
    let bytes = package_bytes("com.example.hello", "1.0.0");
    let sig = author.sign(&bytes, "file:hello.hikariplugin");
    let review = inst
        .review(
            &bytes,
            package_files("com.example.hello", "1.0.0", &extra),
            Some(&sig),
        )
        .expect("reviews");
    assert_eq!(review.signer, Some(author.public));
    inst.install(&review, false).expect("installs");

    let reg = inst.registry().expect("registry");
    assert_eq!(
        reg.get("com.example.hello").unwrap().key.as_deref(),
        Some(author.public.text().as_str())
    );
}

#[test]
fn rolling_back_and_undoing_it_restore_the_key_each_version_was_installed_with() {
    let id = "com.example.hello";
    let signers = [1, 2].map(TestSigner::numbered);
    let key = |signer: Option<&TestSigner>| signer.map(|signer| signer.public.text());
    let (a, b) = (Some(&signers[0]), Some(&signers[1]));
    for (label, first, second) in [
        ("inst-back-unsigned", None, b),
        ("inst-back-other", a, b),
        ("inst-back-same", a, a),
    ] {
        let dir = TempDir::new(label);
        let inst = make_installer(&dir);
        for (version, signer) in [("1.0.0", first), ("2.0.0", second)] {
            let bytes = package_bytes(id, version);
            let extra = key(signer).map(|key| format!(r#", "publicKey": "{key}""#));
            let files = package_files(id, version, &extra.unwrap_or_default());
            let signature = signer.map(|signer| signer.sign(&bytes, "file:hello.hikariplugin"));
            let review = inst.review(&bytes, files, signature.as_deref()).unwrap();
            inst.install(&review, true).unwrap();
        }
        for expected in [first, second] {
            inst.roll_back(id, false).unwrap();
            let pinned = inst.registry().unwrap()[id].key.clone();
            assert_eq!(pinned, key(expected), "{label}");
            let manifest = inst.installed_manifest(id).unwrap();
            assert!(keeps_its_key(pinned.as_deref(), &manifest), "{label}");
        }
    }
}

#[test]
fn an_update_keeps_data_and_settings_and_clears_the_cache() {
    let dir = TempDir::new("inst3");
    let inst = make_installer(&dir);
    let extra = r#", "contributes": {"settings": [{"id": "limit", "title": "Limit", "type": "integer", "default": 5}]}"#;
    let r1 = inst
        .review(
            &package_bytes("com.example.hello", "1.0.0"),
            package_files("com.example.hello", "1.0.0", extra),
            None,
        )
        .unwrap();
    inst.install(&r1, false).unwrap();
    inst.set_setting("com.example.hello", "limit", json!(42))
        .unwrap();
    fs::write(
        inst.data_folder("com.example.hello").join("keep.txt"),
        b"ok",
    )
    .unwrap();
    fs::create_dir_all(inst.cache_folder("com.example.hello")).unwrap();
    fs::write(inst.cache_folder("com.example.hello").join("tmp"), b"x").unwrap();

    let r2 = inst
        .review(
            &package_bytes("com.example.hello", "1.1.0"),
            package_files("com.example.hello", "1.1.0", extra),
            None,
        )
        .unwrap();
    assert_eq!(r2.change, Change::Update);
    assert_eq!(r2.installed_version, "1.0.0");
    inst.install(&r2, false).unwrap();

    assert!(
        inst.data_folder("com.example.hello")
            .join("keep.txt")
            .is_file()
    );
    assert!(!inst.cache_folder("com.example.hello").exists());
    let reg = inst.registry().unwrap();
    assert_eq!(
        reg["com.example.hello"].settings.get("limit"),
        Some(&json!(42))
    );
}

#[test]
fn reinstall_and_downgrade_are_named() {
    let dir = TempDir::new("inst4");
    let inst = make_installer(&dir);
    let r = inst
        .review(
            &package_bytes("com.example.hello", "2.0.0"),
            package_files("com.example.hello", "2.0.0", ""),
            None,
        )
        .unwrap();
    inst.install(&r, false).unwrap();

    let same = inst
        .review(
            &package_bytes("com.example.hello", "2.0.0"),
            package_files("com.example.hello", "2.0.0", ""),
            None,
        )
        .unwrap();
    assert_eq!(same.change, Change::Reinstall);

    let older = inst
        .review(
            &package_bytes("com.example.hello", "1.5.0"),
            package_files("com.example.hello", "1.5.0", ""),
            None,
        )
        .unwrap();
    assert_eq!(older.change, Change::Downgrade);
}

#[test]
fn a_tampered_package_is_refused() {
    let dir = TempDir::new("inst8");
    let inst = make_installer(&dir);
    let k1 = TestSigner::numbered(1);
    let mut b1 = package_bytes("com.example.hello", "1.0.0");
    let sig = k1.sign(&b1, "v1");
    b1[0] ^= 0xFF;
    let err = inst
        .review(
            &b1,
            package_files(
                "com.example.hello",
                "1.0.0",
                &format!(r#", "publicKey": "{}""#, k1.public.text()),
            ),
            Some(&sig),
        )
        .unwrap_err();
    assert_eq!(err.kind, InstallRefusalKind::Signature);
    assert_eq!(err.signature, Some(Refusal::BadSignature));
}

#[test]
fn a_bad_manifest_is_refused_before_anything_is_written() {
    let dir = TempDir::new("inst11");
    let inst = make_installer(&dir);
    let err = inst
        .review(b"x", vec![pf("hikari-plugin.json", b"{not json")], None)
        .unwrap_err();
    assert_eq!(err.kind, InstallRefusalKind::Package);
    assert_eq!(
        err.package.as_ref().unwrap().kind,
        PackageProblemKind::Manifest
    );
    assert!(!inst.folders().plugins.exists());
    assert!(!inst.folders().registry.exists());
}

#[test]
fn uninstall_asks_whether_data_goes() {
    let dir = TempDir::new("inst12");
    let inst = make_installer(&dir);
    let r = inst
        .review(
            &package_bytes("com.example.hello", "1.0.0"),
            package_files("com.example.hello", "1.0.0", ""),
            None,
        )
        .unwrap();
    inst.install(&r, false).unwrap();
    fs::write(inst.data_folder("com.example.hello").join("d.txt"), b"keep").unwrap();

    inst.uninstall("com.example.hello", false).unwrap();
    assert!(!inst.code_folder("com.example.hello").exists());
    assert!(
        inst.data_folder("com.example.hello")
            .join("d.txt")
            .is_file()
    );

    inst.install(&r, false).unwrap();
    inst.uninstall("com.example.hello", true).unwrap();
    assert!(!inst.data_folder("com.example.hello").exists());
}

#[test]
fn grants_the_manifest_still_asks_for_survive_an_update() {
    let dir = TempDir::new("inst13");
    let inst = make_installer(&dir);
    let extra1 = r#", "permissions": {"files": [{"id": "out", "title": "Out", "reason": "Write", "writable": true}, {"id": "old", "title": "Old", "reason": "Read"}]}"#;
    let extra2 = r#", "permissions": {"files": [{"id": "out", "title": "Out", "reason": "Read only", "writable": false}]}"#;
    let r1 = inst
        .review(
            b"1",
            package_files("com.example.hello", "1.0.0", extra1),
            None,
        )
        .unwrap();
    inst.install(&r1, false).unwrap();
    inst.set_grant(
        "com.example.hello",
        "out",
        Some(FolderGrantRecord {
            path: "/tmp/out".to_owned(),
            writable: true,
        }),
    )
    .unwrap();
    inst.set_grant(
        "com.example.hello",
        "old",
        Some(FolderGrantRecord {
            path: "/tmp/old".to_owned(),
            writable: false,
        }),
    )
    .unwrap();

    let r2 = inst
        .review(
            b"2",
            package_files("com.example.hello", "1.1.0", extra2),
            None,
        )
        .unwrap();
    inst.install(&r2, false).unwrap();
    let reg = inst.registry().unwrap();
    let grants = &reg["com.example.hello"].grants;
    assert!(!grants.contains_key("old"));
    assert_eq!(grants["out"].path, "/tmp/out");
    assert!(!grants["out"].writable);
}

#[test]
fn installer_refuses_install_and_enable_when_min_hikari_is_newer() {
    let dir = TempDir::new("inst-min-hikari");
    let mut inst = make_installer(&dir);
    inst.set_app_version("0.1.0");

    let extra = r#", "hikari": ">=0.2.0""#;
    let err = inst
        .review(
            b"pkg",
            package_files("com.example.future", "1.0.0", extra),
            None,
        )
        .unwrap_err();
    assert_eq!(err.kind, InstallRefusalKind::NeedsNewerHikari);
    assert_eq!(err.detail, "Needs HikariSub 0.2.0");

    inst.set_app_version("0.2.0");
    let ok = inst
        .review(
            b"pkg",
            package_files("com.example.future", "1.0.0", extra),
            None,
        )
        .expect("0.2.0 satisfies >=0.2.0");
    inst.install(&ok, false).unwrap();
    inst.set_enabled("com.example.future", false).unwrap();

    inst.set_app_version("0.1.0");
    let enable_err = inst
        .set_enabled("com.example.future", true)
        .expect_err("older HikariSub cannot re-enable plugin");
    assert_eq!(enable_err, "Needs HikariSub 0.2.0");
}

#[test]
fn a_package_with_only_old_code_is_refused() {
    let dir = TempDir::new("inst-old-code");
    let inst = make_installer(&dir);
    let lua = r#"{"id": "com.example.hello", "name": "Hello", "version": "1.0.0", "api": 1, "main": "lua/main.lua", "authors": ["Ana"]}"#;
    let files = vec![
        pf("hikari-plugin.json", lua.as_bytes()),
        pf("lua/main.lua", b"return {}"),
    ];
    let refused = inst.review(b"pkg", files, None).unwrap_err();
    assert_eq!(refused.kind, InstallRefusalKind::OldCode);
}

#[test]
fn changes_made_at_the_same_time_are_all_kept() {
    let dir = TempDir::new("inst-parallel");
    let inst = make_installer(&dir);
    let ids: Vec<String> = (0..4).map(|n| format!("com.example.p{n}")).collect();
    let reviews: Vec<_> = ids
        .iter()
        .map(|id| {
            let files = package_files(id, "1.0.0", "");
            inst.review(&package_bytes(id, "1.0.0"), files, None)
                .unwrap()
        })
        .collect();
    std::thread::scope(|scope| {
        for (id, review) in ids.iter().zip(&reviews) {
            let inst = &inst;
            scope.spawn(move || {
                inst.install(review, false).unwrap();
                for _ in 0..20 {
                    inst.edit(id, |plugin| plugin.installed += 1).unwrap();
                }
            });
        }
    });
    let kept = inst.registry().unwrap();
    assert_eq!(kept.len(), ids.len());
    assert!(kept.values().all(|plugin| plugin.installed >= 21));
}

#[test]
fn only_downloads_nothing_needs_are_removed_and_nothing_outside_their_folder() {
    let dir = TempDir::new("inst-downloads");
    let inst = make_installer(&dir);
    let id = "com.example.hello";
    let platform = hikari_plugin_runtime::package::this_platform();
    let [previous, installed, old, running] = ["a", "b", "c", "d"].map(|c| c.repeat(64));
    for (version, sha256) in [("1.0.0", &previous), ("1.1.0", &installed)] {
        let download = json!({"url": "https://example.com/tool", "sha256": sha256, "size": 4});
        let tool =
            json!({"id": "tool", "title": "Tool", "platforms": {platform: {"download": download}}});
        let extra = format!(
            r#", "permissions": {{"programs": "Runs it"}}, "contributes": {{"programs": [{tool}]}}"#
        );
        let files = package_files(id, version, &extra);
        let review = inst.review(&package_bytes(id, version), files, None);
        inst.install(&review.expect("reviews"), false)
            .expect("installs");
    }

    let root = dir.path.join("plugin-programs");
    let gone = "com.example.gone";
    let program = |folder: PathBuf| {
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("tool"), b"tool").unwrap();
        folder.join("tool")
    };
    let kept = [&previous, &installed].map(|sha256| program(root.join(id).join(sha256)));
    let unneeded = [root.join(id).join(&old), root.join(gone).join(&old)].map(program);
    let in_use = program(root.join(gone).join(&running));
    let outside = [
        program(dir.path.join("documents").join(&old)),
        program(dir.path.join("plugin-data").join(gone)),
    ];
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let documents = dir.path.join("documents");
        symlink(&documents, root.join("com.example.linked")).unwrap();
        symlink(documents.join(&old), root.join(gone).join("e".repeat(64))).unwrap();
        symlink(&documents, root.join(".gone-1-1")).unwrap();
        symlink(&documents, unneeded[0].with_file_name("inner")).unwrap();
    }
    let clean = |copy: &ProgramCleanUp| {
        inst.with_needed_downloads(|needed| copy.set_aside(&needed))
            .expect("reads the plugins file");
        copy.delete_set_aside();
    };

    let this_copy = Arc::new(ProgramCleanUp::new(root.clone()));
    let other_copy = ProgramCleanUp::new(root.clone());
    other_copy.join_copies();
    clean(&this_copy);
    assert!(unneeded.iter().all(|file| file.is_file()));
    drop(other_copy);

    let program_runs = this_copy.hold(gone, &running);
    this_copy.take_due();
    clean(&this_copy);
    assert!(unneeded.iter().all(|file| !file.exists()));
    assert!(in_use.is_file());

    drop(program_runs);
    assert!(this_copy.take_due());
    clean(&this_copy);
    assert!(!in_use.exists());
    assert!(kept.iter().chain(&outside).all(|file| file.is_file()));

    #[cfg(unix)]
    {
        let linked_root = dir.path.join("linked-programs");
        std::os::unix::fs::symlink(dir.path.join("elsewhere"), &linked_root).unwrap();
        let elsewhere = program(dir.path.join("elsewhere").join(gone).join(&old));
        clean(&ProgramCleanUp::new(linked_root));
        assert!(elsewhere.is_file());
    }

    fs::write(&inst.folders().registry, "{").unwrap();
    let unread = inst.with_needed_downloads(|needed| this_copy.set_aside(&needed));
    assert!(unread.is_err() && kept.iter().all(|file| file.is_file()));
}

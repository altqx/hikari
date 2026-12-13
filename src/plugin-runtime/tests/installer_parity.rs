mod common;

use std::fs;

use common::{TempDir, TestSigner};
use hikari_minisign::Refusal;
use hikari_plugin_protocol::registry::{
    FolderGrantRecord, Revoked, Source, load_registry, save_registry,
};
use hikari_plugin_runtime::installer::{Change, InstallRefusalKind, Installer, PluginFolders};
use hikari_plugin_runtime::marketplace::{ListedVersion, Listing};
use hikari_plugin_runtime::package::{PackageFile, PackageProblemKind};
use serde_json::{Value, json};

fn make_installer(root: &TempDir) -> Installer {
    Installer::new(
        PluginFolders {
            plugins: root.path.join("plugins"),
            data: root.path.join("plugin-data"),
            cache: root.path.join("cache"),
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
        r#"{{"id": "{id}", "name": "Hello", "version": "{version}", "api": 1, "main": "lua/main.lua", "authors": ["Ana"]{extra}}}"#
    )
}

fn package_files(id: &str, version: &str, extra: &str) -> Vec<PackageFile> {
    vec![
        pf(
            "hikari-plugin.json",
            manifest_json(id, version, extra).as_bytes(),
        ),
        pf(
            "lua/main.lua",
            format!("return {{ version = '{version}' }}").as_bytes(),
        ),
    ]
}

fn package_bytes(id: &str, version: &str) -> Vec<u8> {
    format!("archive:{id}:{version}").into_bytes()
}

fn listing_for(id: &str, version: &str, signer: &TestSigner) -> (Listing, ListedVersion) {
    let lv = ListedVersion {
        version: version.to_owned(),
        api: 1,
        name: "Hello".to_owned(),
        ..Default::default()
    };
    let listing = Listing {
        id: id.to_owned(),
        author: "ana".to_owned(),
        author_name: "Ana".to_owned(),
        repo: "https://example.com/repo".to_owned(),
        public_key: signer.public,
        categories: vec![],
        revoked: None,
        versions: vec![lv.clone()],
    };
    (listing, lv)
}

// parity: PluginInstaller.AnUnsignedPackageInstallsUnverified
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
            .join("lua/main.lua")
            .is_file()
    );
    assert!(inst.data_folder("com.example.hello").is_dir());
}

// parity: PluginInstaller.ASignedPackagePinsItsKey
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

// parity: PluginInstaller.AnUpdateKeepsDataAndSettingsAndClearsTheCache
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

// parity: PluginInstaller.ReinstallAndDowngradeAreNamed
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

// parity: PluginInstaller.AKeyChangeOnUpdateIsRefusedUntilRetrusted
#[test]
fn a_key_change_on_update_is_refused_until_retrusted() {
    let dir = TempDir::new("inst5");
    let inst = make_installer(&dir);
    let k1 = TestSigner::numbered(1);
    let k2 = TestSigner::numbered(2);

    let b1 = package_bytes("com.example.hello", "1.0.0");
    let r1 = inst
        .review(
            &b1,
            package_files(
                "com.example.hello",
                "1.0.0",
                &format!(r#", "publicKey": "{}""#, k1.public.text()),
            ),
            Some(&k1.sign(&b1, "v1")),
        )
        .unwrap();
    inst.install(&r1, false).unwrap();

    let b2 = package_bytes("com.example.hello", "1.1.0");
    let r2 = inst
        .review(
            &b2,
            package_files(
                "com.example.hello",
                "1.1.0",
                &format!(r#", "publicKey": "{}""#, k2.public.text()),
            ),
            Some(&k2.sign(&b2, "v2")),
        )
        .unwrap();
    assert!(r2.needs_retrust);
    assert!(inst.install(&r2, false).is_err());
    inst.install(&r2, true).expect("installs when retrusted");
    assert_eq!(
        inst.registry().unwrap()["com.example.hello"].key.as_deref(),
        Some(k2.public.text().as_str())
    );
}

// parity: PluginInstaller.AnUpdateSignedByThePinnedKeyNeedsNoRetrustWhateverTheManifestSays
#[test]
fn an_update_signed_by_the_pinned_key_needs_no_retrust_whatever_the_manifest_says() {
    let dir = TempDir::new("inst6");
    let inst = make_installer(&dir);
    let k1 = TestSigner::numbered(1);
    let k2 = TestSigner::numbered(2);

    let b1 = package_bytes("com.example.hello", "1.0.0");
    let r1 = inst
        .review(
            &b1,
            package_files(
                "com.example.hello",
                "1.0.0",
                &format!(r#", "publicKey": "{}""#, k1.public.text()),
            ),
            Some(&k1.sign(&b1, "v1")),
        )
        .unwrap();
    inst.install(&r1, false).unwrap();

    let b2 = package_bytes("com.example.hello", "1.1.0");
    let r2 = inst
        .review(
            &b2,
            package_files(
                "com.example.hello",
                "1.1.0",
                &format!(r#", "publicKey": "{}""#, k2.public.text()),
            ),
            Some(&k1.sign(&b2, "v2")),
        )
        .unwrap();
    assert!(!r2.needs_retrust);
    assert_eq!(r2.signer, Some(k1.public));
    inst.install(&r2, false).expect("installs without retrust");
}

// parity: PluginInstaller.AnUnsignedUpdateOverASignedInstallNeedsRetrust
#[test]
fn an_unsigned_update_over_a_signed_install_needs_retrust() {
    let dir = TempDir::new("inst7");
    let inst = make_installer(&dir);
    let k1 = TestSigner::numbered(1);
    let b1 = package_bytes("com.example.hello", "1.0.0");
    let r1 = inst
        .review(
            &b1,
            package_files(
                "com.example.hello",
                "1.0.0",
                &format!(r#", "publicKey": "{}""#, k1.public.text()),
            ),
            Some(&k1.sign(&b1, "v1")),
        )
        .unwrap();
    inst.install(&r1, false).unwrap();

    let r2 = inst
        .review(
            &package_bytes("com.example.hello", "1.1.0"),
            package_files("com.example.hello", "1.1.0", ""),
            None,
        )
        .unwrap();
    assert!(r2.needs_retrust);
    assert!(inst.install(&r2, false).is_err());
    inst.install(&r2, true).expect("installs with retrust");
    assert!(inst.registry().unwrap()["com.example.hello"].key.is_none());
}

// parity: PluginInstaller.ATamperedPackageIsRefused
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

// parity: PluginInstaller.ASignatureByAnotherKeyThanTheManifestNamesIsRefused
#[test]
fn a_signature_by_another_key_than_the_manifest_names_is_refused() {
    let dir = TempDir::new("inst9");
    let inst = make_installer(&dir);
    let k1 = TestSigner::numbered(1);
    let k2 = TestSigner::numbered(2);
    let b1 = package_bytes("com.example.hello", "1.0.0");
    let err = inst
        .review(
            &b1,
            package_files(
                "com.example.hello",
                "1.0.0",
                &format!(r#", "publicKey": "{}""#, k1.public.text()),
            ),
            Some(&k2.sign(&b1, "v1")),
        )
        .unwrap_err();
    assert_eq!(err.kind, InstallRefusalKind::Signature);
    assert_eq!(err.signature, Some(Refusal::UntrustedKey));
}

// parity: PluginInstaller.ASignatureWithNoKeyToCheckItIsRefused
#[test]
fn a_signature_with_no_key_to_check_it_is_refused() {
    let dir = TempDir::new("inst10");
    let inst = make_installer(&dir);
    let k1 = TestSigner::numbered(1);
    let b1 = package_bytes("com.example.hello", "1.0.0");
    let err = inst
        .review(
            &b1,
            package_files("com.example.hello", "1.0.0", ""),
            Some(&k1.sign(&b1, "v1")),
        )
        .unwrap_err();
    assert_eq!(err.kind, InstallRefusalKind::SignedWithoutKey);
}

// parity: PluginInstaller.ABadManifestIsRefusedBeforeAnythingIsWritten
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

// parity: PluginInstaller.UninstallAsksWhetherDataGoes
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

// parity: PluginInstaller.GrantsTheManifestStillAsksForSurviveAnUpdate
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

// parity: PluginInstaller.SetGrantRemembersAndForgetsOnlyFoldersTheManifestAsksFor
#[test]
fn set_grant_remembers_and_forgets_only_folders_the_manifest_asks_for() {
    let dir = TempDir::new("inst14");
    let inst = make_installer(&dir);
    let extra = r#", "permissions": {"files": [{"id": "in", "title": "In", "reason": "Read", "writable": false}]}"#;
    let r = inst
        .review(
            b"1",
            package_files("com.example.hello", "1.0.0", extra),
            None,
        )
        .unwrap();
    inst.install(&r, false).unwrap();
    assert!(
        inst.set_grant(
            "com.example.hello",
            "unknown",
            Some(FolderGrantRecord {
                path: "/tmp".to_owned(),
                writable: false,
            }),
        )
        .is_err()
    );
    inst.set_grant(
        "com.example.hello",
        "in",
        Some(FolderGrantRecord {
            path: "/tmp/in".to_owned(),
            writable: true,
        }),
    )
    .unwrap();
    assert!(!inst.registry().unwrap()["com.example.hello"].grants["in"].writable);
    inst.set_grant("com.example.hello", "in", None).unwrap();
    assert!(
        inst.registry().unwrap()["com.example.hello"]
            .grants
            .is_empty()
    );
}

// parity: PluginInstaller.SetSettingChecksTheValueAgainstTheInstalledManifest
#[test]
fn set_setting_checks_the_value_against_the_installed_manifest() {
    let dir = TempDir::new("inst15");
    let inst = make_installer(&dir);
    let extra = r#", "contributes": {"settings": [{"id": "n", "title": "N", "type": "integer", "minimum": 1, "maximum": 10, "default": 5}]}"#;
    let r = inst
        .review(
            b"1",
            package_files("com.example.hello", "1.0.0", extra),
            None,
        )
        .unwrap();
    inst.install(&r, false).unwrap();
    assert!(
        inst.set_setting("com.example.hello", "nope", json!(1))
            .is_err()
    );
    assert!(
        inst.set_setting("com.example.hello", "n", json!(99))
            .is_err()
    );
    assert!(
        inst.set_setting("com.example.hello", "n", json!("hi"))
            .is_err()
    );
    inst.set_setting("com.example.hello", "n", json!(7))
        .unwrap();
    assert_eq!(
        inst.registry().unwrap()["com.example.hello"].settings["n"],
        json!(7)
    );
}

// parity: PluginInstaller.SettingsSurviveAnUpdateWhileTheyStillFit
#[test]
fn settings_survive_an_update_while_they_still_fit() {
    let dir = TempDir::new("inst16");
    let inst = make_installer(&dir);
    let e1 = r#", "contributes": {"settings": [{"id": "keep", "title": "K", "type": "integer", "default": 1}, {"id": "drop", "title": "D", "type": "integer", "default": 1}]}"#;
    let e2 = r#", "contributes": {"settings": [{"id": "keep", "title": "K", "type": "integer", "minimum": 1, "maximum": 10, "default": 1}, {"id": "drop", "title": "D", "type": "string", "default": "a"}]}"#;
    let r1 = inst
        .review(b"1", package_files("com.example.hello", "1.0.0", e1), None)
        .unwrap();
    inst.install(&r1, false).unwrap();
    inst.set_setting("com.example.hello", "keep", json!(5))
        .unwrap();
    inst.set_setting("com.example.hello", "drop", json!(5))
        .unwrap();

    let r2 = inst
        .review(b"2", package_files("com.example.hello", "1.1.0", e2), None)
        .unwrap();
    inst.install(&r2, false).unwrap();
    let settings = &inst.registry().unwrap()["com.example.hello"].settings;
    assert_eq!(settings.get("keep"), Some(&json!(5)));
    assert!(!settings.contains_key("drop"));
}

// parity: PluginInstaller.ASecretNeverLandsInTheRegistry
#[test]
fn a_secret_never_lands_in_the_registry() {
    let dir = TempDir::new("inst17");
    let inst = make_installer(&dir);
    let extra = r#", "contributes": {"settings": [{"id": "api-key", "title": "API Key", "type": "secret"}]}"#;
    let r = inst
        .review(
            b"1",
            package_files("com.example.hello", "1.0.0", extra),
            None,
        )
        .unwrap();
    inst.install(&r, false).unwrap();
    assert!(
        inst.set_setting("com.example.hello", "api-key", json!("tok"))
            .unwrap_err()
            .contains("keychain")
    );
    assert!(
        inst.registry().unwrap()["com.example.hello"]
            .settings
            .is_empty()
    );
}

// parity: PluginInstaller.AnUnreadableRegistryStopsEverything
#[test]
fn an_unreadable_registry_stops_everything() {
    let dir = TempDir::new("inst18");
    let inst = make_installer(&dir);
    fs::write(&inst.folders().registry, b"{broken json").unwrap();
    assert!(inst.registry().is_err());
    let err = inst
        .review(b"1", package_files("com.example.hello", "1.0.0", ""), None)
        .unwrap_err();
    assert_eq!(err.kind, InstallRefusalKind::Registry);
}

// parity: PluginInstaller.EachPluginKeepsTheOrderItWasFirstInstalledIn
#[test]
fn each_plugin_keeps_the_order_it_was_first_installed_in() {
    let dir = TempDir::new("inst19");
    let inst = make_installer(&dir);
    let r_a = inst
        .review(b"a", package_files("com.example.a", "1.0.0", ""), None)
        .unwrap();
    let r_b = inst
        .review(b"b", package_files("com.example.b", "1.0.0", ""), None)
        .unwrap();
    inst.install(&r_a, false).unwrap();
    inst.install(&r_b, false).unwrap();
    let reg = inst.registry().unwrap();
    assert!(reg["com.example.a"].installed < reg["com.example.b"].installed);
}

// parity: PluginInstaller.TheRegistryRoundTripsAndRefusesIdsThatAreNotIds
#[test]
fn the_registry_round_trips_and_refuses_ids_that_are_not_ids() {
    let dir = TempDir::new("inst20");
    let file = dir.path.join("plugins.json");
    let inst = make_installer(&dir);
    let r = inst
        .review(b"1", package_files("com.example.hello", "1.0.0", ""), None)
        .unwrap();
    inst.install(&r, false).unwrap();
    let reg = load_registry(&inst.folders().registry).unwrap();
    save_registry(&file, &reg).unwrap();
    assert_eq!(load_registry(&file).unwrap(), reg);

    fs::write(
        &file,
        br#"{"format": 1, "plugins": {"../bad": {"version": "1.0.0"}}}"#,
    )
    .unwrap();
    assert!(load_registry(&file).is_err());
}

// parity: PluginInstaller.AMarketplacePackageInstallsUnderItsListedKey
#[test]
fn a_marketplace_package_installs_under_its_listed_key() {
    let dir = TempDir::new("inst21");
    let inst = make_installer(&dir);
    let author = TestSigner::numbered(7);
    let (listing, lv) = listing_for("com.example.hello", "1.0.0", &author);
    let extra = format!(r#", "publicKey": "{}""#, author.public.text());
    let review = inst
        .review_listed(
            package_files("com.example.hello", "1.0.0", &extra),
            &listing,
            &lv,
            false,
        )
        .expect("reviews");
    assert_eq!(review.source, Source::Marketplace);
    assert_eq!(review.signer, Some(author.public));
    inst.install(&review, false).unwrap();
    let entry = &inst.registry().unwrap()["com.example.hello"];
    assert_eq!(entry.source, Source::Marketplace);
    assert_eq!(entry.key.as_deref(), Some(author.public.text().as_str()));
}

// parity: PluginInstaller.AMarketplacePackageMustBeTheListedOne
#[test]
fn a_marketplace_package_must_be_the_listed_one() {
    let dir = TempDir::new("inst22");
    let inst = make_installer(&dir);
    let author = TestSigner::numbered(7);
    let (listing, lv) = listing_for("com.example.hello", "1.0.0", &author);
    let extra = format!(r#", "publicKey": "{}""#, author.public.text());
    let err = inst
        .review_listed(
            package_files("com.example.other", "1.0.0", &extra),
            &listing,
            &lv,
            false,
        )
        .unwrap_err();
    assert_eq!(err.kind, InstallRefusalKind::Listing);
}

// parity: PluginInstaller.TheMarketplaceCannotMoveAPinnedKeyOrDowngrade
#[test]
fn the_marketplace_cannot_move_a_pinned_key_or_downgrade() {
    let dir = TempDir::new("inst23");
    let inst = make_installer(&dir);
    let k1 = TestSigner::numbered(1);
    let k2 = TestSigner::numbered(2);
    let (l1, lv2) = listing_for("com.example.hello", "2.0.0", &k1);
    let r = inst
        .review_listed(
            package_files(
                "com.example.hello",
                "2.0.0",
                &format!(r#", "publicKey": "{}""#, k1.public.text()),
            ),
            &l1,
            &lv2,
            false,
        )
        .unwrap();
    inst.install(&r, false).unwrap();

    let (l2, lv3) = listing_for("com.example.hello", "3.0.0", &k2);
    let moved = inst
        .review_listed(
            package_files(
                "com.example.hello",
                "3.0.0",
                &format!(r#", "publicKey": "{}""#, k2.public.text()),
            ),
            &l2,
            &lv3,
            false,
        )
        .unwrap_err();
    assert_eq!(moved.kind, InstallRefusalKind::Listing);

    let (l_old, lv1) = listing_for("com.example.hello", "1.0.0", &k1);
    let down = inst
        .review_listed(
            package_files(
                "com.example.hello",
                "1.0.0",
                &format!(r#", "publicKey": "{}""#, k1.public.text()),
            ),
            &l_old,
            &lv1,
            false,
        )
        .unwrap_err();
    assert_eq!(down.kind, InstallRefusalKind::Listing);
}

// parity: PluginInstaller.AnExplicitDowngradeFromTheListingInstalls
#[test]
fn an_explicit_downgrade_from_the_listing_installs() {
    let dir = TempDir::new("inst24");
    let inst = make_installer(&dir);
    let k1 = TestSigner::numbered(1);
    let extra = format!(r#", "publicKey": "{}""#, k1.public.text());
    let (l2, lv2) = listing_for("com.example.hello", "2.0.0", &k1);
    let r2 = inst
        .review_listed(
            package_files("com.example.hello", "2.0.0", &extra),
            &l2,
            &lv2,
            false,
        )
        .unwrap();
    inst.install(&r2, false).unwrap();

    let (l1, lv1) = listing_for("com.example.hello", "1.0.0", &k1);
    let r1 = inst
        .review_listed(
            package_files("com.example.hello", "1.0.0", &extra),
            &l1,
            &lv1,
            true,
        )
        .expect("explicit downgrade allowed");
    assert_eq!(r1.change, Change::Downgrade);
    inst.install(&r1, false).unwrap();
    assert_eq!(
        inst.registry().unwrap()["com.example.hello"].version,
        "1.0.0"
    );
}

// parity: PluginInstaller.TheUpdateStateRoundTrips
#[test]
fn the_update_state_round_trips() {
    let dir = TempDir::new("inst25");
    let inst = make_installer(&dir);
    let r = inst
        .review(b"1", package_files("com.example.hello", "1.0.0", ""), None)
        .unwrap();
    inst.install(&r, false).unwrap();
    inst.edit("com.example.hello", |p| {
        p.auto_update = false;
        p.skip = "1.1.0".to_owned();
        p.held = "1.2.0".to_owned();
        p.revoked = Some(Revoked {
            reason: "Bug".to_owned(),
            last_good: "0.9.0".to_owned(),
        });
    })
    .unwrap();
    let entry = &inst.registry().unwrap()["com.example.hello"];
    assert!(!entry.auto_update);
    assert_eq!(entry.skip, "1.1.0");
    assert_eq!(entry.held, "1.2.0");
    assert_eq!(entry.revoked.as_ref().unwrap().reason, "Bug");
    assert_eq!(entry.revoked.as_ref().unwrap().last_good, "0.9.0");
}

// parity: PluginInstaller.AnUpdateKeepsTheVersionItReplacesForRollBack
#[test]
fn an_update_keeps_the_version_it_replaces_for_roll_back() {
    let dir = TempDir::new("inst26");
    let inst = make_installer(&dir);
    let r1 = inst
        .review(b"1", package_files("com.example.hello", "1.0.0", ""), None)
        .unwrap();
    inst.install(&r1, false).unwrap();
    let r2 = inst
        .review(b"2", package_files("com.example.hello", "2.0.0", ""), None)
        .unwrap();
    inst.install(&r2, false).unwrap();

    assert_eq!(
        inst.registry().unwrap()["com.example.hello"].previous,
        "1.0.0"
    );
    assert_eq!(
        inst.previous_manifest("com.example.hello").unwrap().version,
        "1.0.0"
    );
}

// parity: PluginInstaller.RollBackSwapsOneStepAndSkipsTheVersionLeft
#[test]
fn roll_back_swaps_one_step_and_skips_the_version_left() {
    let dir = TempDir::new("inst27");
    let inst = make_installer(&dir);
    let r1 = inst
        .review(b"1", package_files("com.example.hello", "1.0.0", ""), None)
        .unwrap();
    inst.install(&r1, false).unwrap();
    let r2 = inst
        .review(b"2", package_files("com.example.hello", "2.0.0", ""), None)
        .unwrap();
    inst.install(&r2, false).unwrap();

    let left = inst.roll_back("com.example.hello", true).unwrap();
    assert_eq!(left, "2.0.0");
    let reg = inst.registry().unwrap();
    assert_eq!(reg["com.example.hello"].version, "1.0.0");
    assert_eq!(reg["com.example.hello"].previous, "2.0.0");
    assert_eq!(reg["com.example.hello"].skip, "2.0.0");
    assert_eq!(
        inst.installed_manifest("com.example.hello")
            .unwrap()
            .version,
        "1.0.0"
    );
}

// parity: PluginInstaller.InstallingTheSkippedOrHeldVersionClearsItAndUninstallDropsTheKeptCopy
#[test]
fn installing_the_skipped_or_held_version_clears_it_and_uninstall_drops_the_kept_copy() {
    let dir = TempDir::new("inst28");
    let inst = make_installer(&dir);
    let r1 = inst
        .review(b"1", package_files("com.example.hello", "1.0.0", ""), None)
        .unwrap();
    inst.install(&r1, false).unwrap();
    let r2 = inst
        .review(b"2", package_files("com.example.hello", "2.0.0", ""), None)
        .unwrap();
    inst.install(&r2, false).unwrap();
    inst.roll_back("com.example.hello", true).unwrap();
    inst.edit("com.example.hello", |p| p.held = "2.0.0".to_owned())
        .unwrap();

    let r2_again = inst
        .review(b"2", package_files("com.example.hello", "2.0.0", ""), None)
        .unwrap();
    inst.install(&r2_again, false).unwrap();
    let entry = &inst.registry().unwrap()["com.example.hello"];
    assert!(entry.skip.is_empty());
    assert!(entry.held.is_empty());
    assert!(inst.previous_folder("com.example.hello").is_dir());

    inst.uninstall("com.example.hello", false).unwrap();
    assert!(!inst.previous_folder("com.example.hello").exists());
}

// parity: PluginInstaller.InstallingOverARevokedCopyTurnsItBackOn
#[test]
fn installing_over_a_revoked_copy_turns_it_back_on() {
    let dir = TempDir::new("inst29");
    let inst = make_installer(&dir);
    let r1 = inst
        .review(b"1", package_files("com.example.hello", "1.0.0", ""), None)
        .unwrap();
    inst.install(&r1, false).unwrap();
    inst.edit("com.example.hello", |p| {
        p.enabled = false;
        p.revoked = Some(Revoked {
            reason: "Revoked".to_owned(),
            last_good: "1.1.0".to_owned(),
        });
    })
    .unwrap();

    let r2 = inst
        .review(b"2", package_files("com.example.hello", "1.1.0", ""), None)
        .unwrap();
    inst.install(&r2, false).unwrap();
    let entry = &inst.registry().unwrap()["com.example.hello"];
    assert!(entry.enabled);
    assert!(entry.revoked.is_none());
}

// parity: PluginInstaller.ADevPluginRunsInPlaceWithItsOwnFolders
#[test]
fn a_dev_plugin_runs_in_place_with_its_own_folders() {
    let dir = TempDir::new("inst30");
    let inst = make_installer(&dir);
    let dev_dir = dir.path.join("my-dev-plugin");
    fs::create_dir_all(dev_dir.join("lua")).unwrap();
    fs::write(
        dev_dir.join("hikari-plugin.json"),
        manifest_json("com.example.dev", "0.1.0", ""),
    )
    .unwrap();
    fs::write(dev_dir.join("lua/main.lua"), b"return {}").unwrap();

    let review = inst.review_dev(&dev_dir).expect("reviews dev");
    assert_eq!(review.source, Source::Dev);
    assert_eq!(review.change, Change::Install);
    inst.install_dev(&review, &dev_dir).expect("installs dev");

    assert_eq!(
        fs::canonicalize(inst.code_folder("com.example.dev")).unwrap(),
        fs::canonicalize(&dev_dir).unwrap()
    );
    assert!(
        inst.data_folder("com.example.dev")
            .to_string_lossy()
            .contains(".dev")
    );
    assert!(
        inst.cache_folder("com.example.dev")
            .to_string_lossy()
            .contains(".dev")
    );
    assert_eq!(
        inst.secret_prefix("com.example.dev"),
        "plugin-dev/com.example.dev/"
    );
    assert_eq!(
        inst.accepted_manifest("com.example.dev").unwrap().version,
        "0.1.0"
    );
}

// parity: PluginInstaller.ADevPluginStandsInForTheInstalledOneUntilItIsUnloaded
#[test]
fn a_dev_plugin_stands_in_for_the_installed_one_until_it_is_unloaded() {
    let dir = TempDir::new("inst31");
    let inst = make_installer(&dir);
    let r = inst
        .review(b"1", package_files("com.example.hello", "1.0.0", ""), None)
        .unwrap();
    inst.install(&r, false).unwrap();

    let dev_dir = dir.path.join("dev-hello");
    fs::create_dir_all(dev_dir.join("lua")).unwrap();
    fs::write(
        dev_dir.join("hikari-plugin.json"),
        manifest_json("com.example.hello", "2.0.0-dev", ""),
    )
    .unwrap();
    fs::write(dev_dir.join("lua/main.lua"), b"return {}").unwrap();
    let dr = inst.review_dev(&dev_dir).unwrap();
    inst.install_dev(&dr, &dev_dir).unwrap();

    assert_eq!(
        inst.registry().unwrap()["com.example.hello"].version,
        "2.0.0-dev"
    );
    assert_eq!(
        inst.overridden().unwrap()["com.example.hello"].version,
        "1.0.0"
    );

    inst.uninstall("com.example.hello", true).unwrap();
    assert_eq!(
        inst.registry().unwrap()["com.example.hello"].version,
        "1.0.0"
    );
    assert!(inst.overridden().unwrap().is_empty());
}

// parity: PluginInstaller.AReloadKeepsChoicesAndDataAndTakesTheNewManifest
#[test]
fn a_reload_keeps_choices_and_data_and_takes_the_new_manifest() {
    let dir = TempDir::new("inst32");
    let inst = make_installer(&dir);
    let extra = r#", "contributes": {"settings": [{"id": "n", "title": "N", "type": "integer", "default": 1}]}"#;
    let dev_dir = dir.path.join("dev-reload");
    fs::create_dir_all(dev_dir.join("lua")).unwrap();
    fs::write(
        dev_dir.join("hikari-plugin.json"),
        manifest_json("com.example.dev", "0.1.0", extra),
    )
    .unwrap();
    fs::write(dev_dir.join("lua/main.lua"), b"return {}").unwrap();

    let r1 = inst.review_dev(&dev_dir).unwrap();
    inst.install_dev(&r1, &dev_dir).unwrap();
    inst.set_setting("com.example.dev", "n", json!(9)).unwrap();
    inst.set_enabled("com.example.dev", false).unwrap();
    fs::write(inst.data_folder("com.example.dev").join("keep"), b"yes").unwrap();

    fs::write(
        dev_dir.join("hikari-plugin.json"),
        manifest_json("com.example.dev", "0.2.0", extra),
    )
    .unwrap();
    let r2 = inst.review_dev(&dev_dir).unwrap();
    assert_eq!(r2.change, Change::Reinstall);
    inst.install_dev(&r2, &dev_dir).unwrap();

    let entry = &inst.registry().unwrap()["com.example.dev"];
    assert_eq!(entry.version, "0.2.0");
    assert!(!entry.enabled);
    assert_eq!(entry.settings.get("n"), Some(&Value::from(9)));
    assert!(inst.data_folder("com.example.dev").join("keep").is_file());
    assert_eq!(
        inst.accepted_manifest("com.example.dev").unwrap().version,
        "0.2.0"
    );
}

// parity: PluginInstaller.ADevFolderFollowsThePackageRules
#[test]
fn a_dev_folder_follows_the_package_rules() {
    let dir = TempDir::new("inst33");
    let inst = make_installer(&dir);
    let dev_dir = dir.path.join("dev-bad");
    fs::create_dir_all(&dev_dir).unwrap();
    fs::write(
        dev_dir.join("hikari-plugin.json"),
        manifest_json("com.example.dev", "0.1.0", ""),
    )
    .unwrap();
    let err = inst.review_dev(&dev_dir).unwrap_err();
    assert_eq!(err.kind, InstallRefusalKind::Package);
    assert_eq!(
        err.package.as_ref().unwrap().kind,
        PackageProblemKind::MissingMain
    );
}

// parity: PluginInstaller.TheInstallOrderComesAfterEveryOtherPluginAndSurvivesAnUpdate
#[test]
fn the_install_order_comes_after_every_other_plugin_and_survives_an_update() {
    let dir = TempDir::new("inst34");
    let inst = make_installer(&dir);
    let r_a = inst
        .review(b"a", package_files("com.example.a", "1.0.0", ""), None)
        .unwrap();
    let r_b = inst
        .review(b"b", package_files("com.example.b", "1.0.0", ""), None)
        .unwrap();
    inst.install(&r_a, false).unwrap();
    inst.install(&r_b, false).unwrap();
    let order_a = inst.registry().unwrap()["com.example.a"].installed;
    let order_b = inst.registry().unwrap()["com.example.b"].installed;
    assert!(order_b > order_a);

    let r_a2 = inst
        .review(b"a2", package_files("com.example.a", "2.0.0", ""), None)
        .unwrap();
    inst.install(&r_a2, false).unwrap();
    assert_eq!(inst.registry().unwrap()["com.example.a"].installed, order_a);

    let r_c = inst
        .review(b"c", package_files("com.example.c", "1.0.0", ""), None)
        .unwrap();
    inst.install(&r_c, false).unwrap();
    assert!(inst.registry().unwrap()["com.example.c"].installed > order_b);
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

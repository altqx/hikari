#![forbid(unsafe_code)]

use hikari_minisign::{MAX_SIGNATURE_BYTES, PublicKey, parse_public_key};
use hikari_updates::{
    AurChannel, Codebase, InstallCheck, MANIFEST_ASSET, MAX_PACKAGE_BYTES, MAX_SUMS_BYTES,
    MAX_WHATS_NEW, ManifestFields, ManifestPackageFields, ManifestStatus, OfferKind, PackageKind,
    RELEASE_KEYS, ReleaseAsset, ReleaseEntry, ReleasePackages, SUMS_NAME, SignatureProblem,
    UpdatePackage, WindowRequest, appimage_staging_path, asset_name_for, aur_carries,
    aur_update_command, automatic_check_due, check_install_version, check_listed_sha256,
    choose_offer, dotted_version_at_least, download_deadline_ms, fallback_packages,
    find_newer_release, has_stable_only_option, is_allowed_download_host, is_prerelease,
    is_release_version, is_sha256_hex, is_valid_asset_name, is_valid_url_tag, listed_sha256,
    manual_install_command, nsis_update_arguments, offered_to, parse_apply_arguments,
    parse_aur_channel, parse_startup_arguments, read_manifest, release_keys,
    release_signature_problem, release_trusted_comment, stable_only_for, sums_url,
    update_candidates, update_copy_key, whats_new_copy_key, whats_new_releases, whats_new_shown,
    whats_new_since,
};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

fn hash_a() -> String {
    "a".repeat(64)
}

fn hash_b() -> String {
    "b".repeat(64)
}

fn make_release(tag: &str, assets: Vec<ReleaseAsset>, prerelease: bool) -> ReleaseEntry {
    ReleaseEntry {
        tag: tag.to_owned(),
        name: tag.to_owned(),
        url: String::new(),
        notes: String::new(),
        draft: false,
        prerelease,
        assets,
        published: String::new(),
    }
}

fn make_manifest(version: &str, codebase: &str) -> ManifestFields {
    ManifestFields {
        schema: Some(1),
        version: Some(version.to_owned()),
        codebase: Some(codebase.to_owned()),
        offer_to: Some(vec![codebase.to_owned()]),
        packages: BTreeMap::new(),
        packages_is_object: true,
    }
}

fn make_pkg(name: &str, size: i64, sha: String) -> ManifestPackageFields {
    ManifestPackageFields {
        name: Some(name.to_owned()),
        sha256: Some(sha),
        min_os: None,
        min_glibc: None,
        size: Some(size),
    }
}

// parity: UpdateCheck.CandidatesBySemVerSkippingDraftsPrereleasesAndOtherTags
#[test]
fn update_check_candidates_by_semver_skipping_drafts_prereleases_and_other_tags() {
    let feed = vec![
        ReleaseEntry {
            tag: "v0.3.0".into(),
            name: "Draft".into(),
            url: "u0".into(),
            draft: true,
            ..ReleaseEntry::default()
        },
        ReleaseEntry {
            tag: "v0.1.1".into(),
            name: "Older".into(),
            url: "u4".into(),
            ..ReleaseEntry::default()
        },
        ReleaseEntry {
            tag: "v0.2.0-rc.1".into(),
            name: "Tagged rc".into(),
            url: "u1".into(),
            ..ReleaseEntry::default()
        },
        ReleaseEntry {
            tag: "v0.1.5".into(),
            name: "Flagged".into(),
            url: "u2".into(),
            prerelease: true,
            ..ReleaseEntry::default()
        },
        ReleaseEntry {
            tag: "qt-metadata-20261001".into(),
            name: "Metadata".into(),
            url: "m".into(),
            prerelease: true,
            ..ReleaseEntry::default()
        },
        ReleaseEntry {
            tag: "0.1.9".into(),
            name: "No v".into(),
            url: "nv".into(),
            ..ReleaseEntry::default()
        },
        ReleaseEntry {
            tag: "v0.1.8+build".into(),
            name: "Build metadata".into(),
            url: "bm".into(),
            ..ReleaseEntry::default()
        },
        ReleaseEntry {
            tag: "v0.1.2".into(),
            name: "Stable".into(),
            url: "u3".into(),
            notes: "notes".into(),
            ..ReleaseEntry::default()
        },
        ReleaseEntry {
            tag: "v0.1.2".into(),
            name: "Twice".into(),
            url: "u3b".into(),
            ..ReleaseEntry::default()
        },
        ReleaseEntry {
            tag: "vcpkg-assets".into(),
            name: "Source mirror".into(),
            url: "va".into(),
            ..ReleaseEntry::default()
        },
    ];
    let stable = update_candidates(&feed, "0.1.0", true);
    assert_eq!(stable.len(), 2);
    assert_eq!(stable[0].url, "u3");
    assert_eq!(stable[1].url, "u4");

    let all = update_candidates(&feed, "0.1.0", false);
    assert_eq!(all.len(), 4);
    assert_eq!(all[0].tag, "v0.2.0-rc.1");
    assert_eq!(all[1].tag, "v0.1.5");
    assert_eq!(find_newer_release(&feed, "0.1.0", true).unwrap().url, "u3");
    assert!(find_newer_release(&feed, "0.1.2", true).is_none());
    assert!(find_newer_release(&[], "0.1.0", false).is_none());

    let stable_from_beta = update_candidates(&feed, "0.1.0-beta.1", true);
    assert_eq!(stable_from_beta.len(), 2);
    assert_eq!(stable_from_beta[0].tag, "v0.1.2");
    assert_eq!(stable_from_beta[1].tag, "v0.1.1");

    let from_beta = update_candidates(&feed, "0.1.0-beta.1", false);
    assert_eq!(from_beta.len(), 4);
    assert_eq!(from_beta[0].tag, "v0.2.0-rc.1");
    assert_eq!(from_beta[3].tag, "v0.1.1");

    assert!(is_prerelease(&feed[2]));
    assert!(is_prerelease(&feed[3]));
    assert!(!is_prerelease(&feed[7]));
    assert!(automatic_check_due(true, 100, 100));
    assert!(!automatic_check_due(true, 99, 100));
    assert!(!automatic_check_due(false, 200, 100));
}

// parity: UpdateCheck.AurChannel
#[test]
fn update_check_aur_channel() {
    assert_eq!(parse_aur_channel("beta\n"), Some(AurChannel::Beta));
    assert_eq!(parse_aur_channel("stable"), Some(AurChannel::Stable));
    assert_eq!(parse_aur_channel("stable\r\n"), Some(AurChannel::Stable));
    for bad in ["", "\n", "Beta", "beta\n\n", " beta", "arch"] {
        assert_eq!(parse_aur_channel(bad), None, "{bad}");
    }

    let feed = vec![
        make_release("v0.1.0", vec![], false),
        make_release("v0.1.1-beta.1", vec![], true),
    ];
    let offered = |option, kind, channel| {
        update_candidates(&feed, "0.1.0", stable_only_for(option, kind, channel)).len()
    };
    assert_eq!(offered(true, PackageKind::Arch, Some(AurChannel::Beta)), 1);
    assert_eq!(
        offered(false, PackageKind::Arch, Some(AurChannel::Stable)),
        0
    );
    assert_eq!(offered(true, PackageKind::Arch, None), 0);
    assert_eq!(offered(false, PackageKind::Arch, None), 1);
    assert_eq!(offered(true, PackageKind::Deb, Some(AurChannel::Beta)), 0);

    let offered_to_beta = |option, kind, channel| {
        update_candidates(
            &feed,
            "0.1.0-beta.4",
            stable_only_for(option, kind, channel),
        )
        .len()
    };
    assert_eq!(
        offered_to_beta(true, PackageKind::Arch, Some(AurChannel::Beta)),
        2
    );
    assert_eq!(
        offered_to_beta(false, PackageKind::Arch, Some(AurChannel::Stable)),
        1
    );
    assert_eq!(offered_to_beta(true, PackageKind::AppImage, None), 1);
    assert_eq!(offered_to_beta(false, PackageKind::AppImage, None), 2);

    assert!(!has_stable_only_option(
        PackageKind::Arch,
        Some(AurChannel::Beta)
    ));
    assert!(!has_stable_only_option(
        PackageKind::Arch,
        Some(AurChannel::Stable)
    ));
    assert!(has_stable_only_option(PackageKind::Arch, None));
    assert!(has_stable_only_option(PackageKind::AppImage, None));

    assert!(aur_carries(false, Some(AurChannel::Stable)));
    assert!(aur_carries(true, Some(AurChannel::Beta)));
    assert!(!aur_carries(true, Some(AurChannel::Stable)));
    assert!(!aur_carries(true, None));
    assert!(aur_carries(false, None));

    assert_eq!(
        aur_update_command("yay", Some(AurChannel::Beta)),
        "yay -Syu hikarisub-beta-bin"
    );
    assert_eq!(
        aur_update_command("paru", Some(AurChannel::Stable)),
        "paru -Syu hikarisub-stable-bin"
    );
    assert_eq!(
        aur_update_command("", Some(AurChannel::Stable)),
        "yay -Syu hikarisub-stable-bin"
    );
    assert_eq!(aur_update_command("paru", None), "paru -Syu");
}

// parity: UpdateCheck.AssetNamesTagsAndHosts
#[test]
fn update_check_asset_names_tags_and_hosts() {
    assert_eq!(
        asset_name_for("nsis", "0.1.0-beta.2"),
        "HikariSub-0.1.0-beta.2-windows-x64-setup.exe"
    );
    assert_eq!(
        asset_name_for("portable-windows", "0.1.0"),
        "HikariSub-0.1.0-windows-x64.zip"
    );
    assert_eq!(
        asset_name_for("appimage", "0.1.0"),
        "HikariSub-0.1.0-linux-x86_64.AppImage"
    );
    assert_eq!(
        asset_name_for("deb", "0.1.0-beta.2"),
        "hikarisub-0.1.0-beta.2-linux-amd64.deb"
    );
    assert_eq!(
        asset_name_for("rpm", "0.1.0"),
        "hikarisub-0.1.0-linux-x86_64.rpm"
    );
    assert_eq!(
        asset_name_for("portable-linux", "0.1.0"),
        "hikarisub-0.1.0-linux-x86_64.tar.gz"
    );
    assert_eq!(asset_name_for("arch", "0.1.0"), "");
    assert!(is_valid_asset_name("hikarisub-0.1.0-linux-amd64.deb"));
    for bad in [
        "", ".hidden", "-x", "a/b", "a~b", "a b", "a%2f", "..", "a\\b",
    ] {
        assert!(!is_valid_asset_name(bad), "{bad}");
    }
    assert!(is_valid_url_tag("v0.1.0-rc.1"));
    for bad in ["", ".", "..", "v1/../x", "v1?x", "v1#x"] {
        assert!(!is_valid_url_tag(bad), "{bad}");
    }
    assert!(is_allowed_download_host("github.com"));
    assert!(is_allowed_download_host("Objects.GitHubUserContent.com"));
    assert!(is_allowed_download_host(
        "release-assets.githubusercontent.com"
    ));
    for bad in ["api.github.com", "github.com.evil", "evilgithub.com", ""] {
        assert!(!is_allowed_download_host(bad), "{bad}");
    }
}

// parity: UpdateManifest.ValidManifestCrossChecksTheDigests
#[test]
fn update_manifest_valid_manifest_cross_checks_the_digests() {
    let appimage = asset_name_for("appimage", "0.2.0");
    let deb = asset_name_for("deb", "0.2.0");
    let rpm = asset_name_for("rpm", "0.2.0");
    let r = make_release(
        "v0.2.0",
        vec![
            ReleaseAsset {
                name: appimage.clone(),
                size: 100,
                digest: format!("sha256:{}", hash_a()),
            },
            ReleaseAsset {
                name: deb.clone(),
                size: 100,
                digest: format!("sha256:{}", hash_b()),
            },
            ReleaseAsset {
                name: rpm.clone(),
                size: 100,
                digest: String::new(),
            },
            ReleaseAsset {
                name: MANIFEST_ASSET.to_owned(),
                size: 900,
                digest: String::new(),
            },
        ],
        false,
    );
    let mut f = make_manifest("0.2.0", "qt");
    f.offer_to = Some(vec!["qt".into(), "legacy".into()]);
    let mut app_pkg = make_pkg(&appimage, 100, hash_a());
    app_pkg.min_glibc = Some("2.34".into());
    f.packages.insert("appimage".into(), app_pkg);
    f.packages
        .insert("deb".into(), make_pkg(&deb, 100, hash_a()));
    f.packages
        .insert("rpm".into(), make_pkg(&rpm, 100, "C".repeat(64)));
    f.packages.insert(
        "nsis".into(),
        make_pkg(&asset_name_for("nsis", "0.2.0"), 100, hash_a()),
    );
    f.packages
        .insert("future-kind".into(), make_pkg("x", 100, hash_a()));

    let result = read_manifest(&f, &r);
    assert_eq!(result.status, ManifestStatus::Valid);
    let p = result.packages;
    assert!(p.from_manifest);
    assert_eq!(p.codebase, Codebase::Current);
    assert!(offered_to(&p, Codebase::Current));
    assert!(offered_to(&p, Codebase::Legacy));
    assert_eq!(p.packages.len(), 2);
    assert_eq!(p.packages["appimage"].min_glibc, "2.34");
    assert_eq!(p.packages["rpm"].sha256, "c".repeat(64));
}

// parity: UpdateManifest.BrokenManifestsAreInvalidAndNewSchemasUnknown
#[test]
fn update_manifest_broken_manifests_are_invalid_and_new_schemas_unknown() {
    let r = make_release("v0.2.0", vec![], false);
    let f = make_manifest("0.2.0", "qt");
    assert_eq!(read_manifest(&f, &r).status, ManifestStatus::Valid);

    let mut unknown = f.clone();
    unknown.schema = Some(2);
    assert_eq!(
        read_manifest(&unknown, &r).status,
        ManifestStatus::UnknownSchema
    );

    let mut broken = vec![f; 9];
    broken[0].schema = None;
    broken[1].version = Some("0.2.1".into());
    broken[2].version = None;
    broken[3].codebase = Some("legacy".into());
    broken[4].codebase = Some("other".into());
    broken[5].offer_to = Some(vec![]);
    broken[6].offer_to = Some(vec!["qt".into(), "other".into()]);
    broken[7].offer_to = None;
    broken[8].packages_is_object = false;
    for (i, item) in broken.iter().enumerate() {
        assert_eq!(
            read_manifest(item, &r).status,
            ManifestStatus::Invalid,
            "{i}"
        );
    }

    let legacy = read_manifest(
        &make_manifest("0.0.9", "legacy"),
        &make_release("v0.0.9", vec![], false),
    );
    assert_eq!(legacy.status, ManifestStatus::Valid);
    assert!(!offered_to(&legacy.packages, Codebase::Current));
}

// parity: UpdateManifest.PackagesThatBreakTheRulesAreDropped
#[test]
fn update_manifest_packages_that_break_the_rules_are_dropped() {
    let deb = asset_name_for("deb", "0.2.0");
    let r = make_release(
        "v0.2.0",
        vec![
            ReleaseAsset {
                name: deb.clone(),
                size: 100,
                digest: String::new(),
            },
            ReleaseAsset {
                name: "other.deb".into(),
                size: 100,
                digest: String::new(),
            },
        ],
        false,
    );
    for bad in [
        make_pkg("other.deb", 100, hash_a()),
        make_pkg(&deb, 0, hash_a()),
        make_pkg(&deb, -5, hash_a()),
        make_pkg(&deb, 100, "abc".into()),
        make_pkg(&deb, 100, "g".repeat(64)),
    ] {
        let mut f = make_manifest("0.2.0", "qt");
        f.packages.insert("deb".into(), bad);
        let result = read_manifest(&f, &r);
        assert_eq!(result.status, ManifestStatus::Valid);
        assert!(result.packages.packages.is_empty());
    }
}

// parity: UpdateManifest.FallbackTakesTheAssetsDigests
#[test]
fn update_manifest_fallback_takes_the_assets_digests() {
    let r = make_release(
        "v0.0.1",
        vec![
            ReleaseAsset {
                name: asset_name_for("portable-linux", "0.0.1"),
                size: 50,
                digest: format!("sha256:{}", hash_a()),
            },
            ReleaseAsset {
                name: asset_name_for("portable-windows", "0.0.1"),
                size: 60,
                digest: format!("SHA256:{}", "D".repeat(64)),
            },
            ReleaseAsset {
                name: asset_name_for("appimage", "0.0.1"),
                size: 70,
                digest: String::new(),
            },
            ReleaseAsset {
                name: asset_name_for("deb", "0.0.2"),
                size: 70,
                digest: format!("sha256:{}", hash_a()),
            },
            ReleaseAsset {
                name: asset_name_for("rpm", "0.0.1"),
                size: 70,
                digest: "md5:abc".into(),
            },
        ],
        false,
    );
    let p = fallback_packages(&r);
    assert!(!p.from_manifest);
    assert_eq!(p.codebase, Codebase::Legacy);
    assert!(offered_to(&p, Codebase::Legacy));
    assert!(!offered_to(&p, Codebase::Current));
    assert_eq!(p.packages.len(), 2);
    assert_eq!(p.packages["portable-linux"].size, 50);
    assert_eq!(p.packages["portable-windows"].sha256, "d".repeat(64));
}

// parity: UpdateOffer.ByPackageKind
#[test]
fn update_offer_by_package_kind() {
    let mut p = ReleasePackages {
        codebase: Codebase::Current,
        offer_to: vec![Codebase::Current],
        packages: BTreeMap::new(),
        from_manifest: true,
    };
    p.packages.insert(
        "nsis".into(),
        UpdatePackage {
            name: asset_name_for("nsis", "0.2.0"),
            size: 10,
            sha256: hash_a(),
            min_os: "10.0.17763".into(),
            min_glibc: String::new(),
        },
    );
    p.packages.insert(
        "appimage".into(),
        UpdatePackage {
            name: asset_name_for("appimage", "0.2.0"),
            size: 10,
            sha256: hash_a(),
            min_os: String::new(),
            min_glibc: "2.34".into(),
        },
    );
    p.packages.insert(
        "deb".into(),
        UpdatePackage {
            name: asset_name_for("deb", "0.2.0"),
            size: 10,
            sha256: hash_a(),
            min_os: String::new(),
            min_glibc: "2.34".into(),
        },
    );
    p.packages.insert(
        "rpm".into(),
        UpdatePackage {
            name: asset_name_for("rpm", "0.2.0"),
            size: MAX_PACKAGE_BYTES + 1,
            sha256: hash_a(),
            min_os: String::new(),
            min_glibc: String::new(),
        },
    );

    assert_eq!(
        choose_offer(PackageKind::NsisUser, true, &p, "10.0.19045", "").kind,
        OfferKind::Install
    );
    let old_windows = choose_offer(PackageKind::NsisMachine, true, &p, "10.0.17134", "");
    assert_eq!(old_windows.kind, OfferKind::Requirement);
    assert_eq!(old_windows.requirement, "10.0.17763");
    assert!(old_windows.requirement_is_os);

    let appimage = choose_offer(PackageKind::AppImage, false, &p, "", "2.39");
    assert_eq!(appimage.kind, OfferKind::Install);
    assert_eq!(
        appimage.package.name,
        "HikariSub-0.2.0-linux-x86_64.AppImage"
    );

    let old_glibc = choose_offer(PackageKind::Deb, false, &p, "", "2.31");
    assert_eq!(old_glibc.kind, OfferKind::Requirement);
    assert!(!old_glibc.requirement_is_os);

    assert_eq!(
        choose_offer(PackageKind::Rpm, false, &p, "", "2.39").kind,
        OfferKind::Notify
    );
    assert_eq!(
        choose_offer(PackageKind::Arch, false, &p, "", "2.39").kind,
        OfferKind::Aur
    );
    assert_eq!(
        choose_offer(PackageKind::Portable, false, &p, "", "2.39").kind,
        OfferKind::Notify
    );
    assert_eq!(
        choose_offer(PackageKind::Portable, true, &p, "10.0.19045", "").kind,
        OfferKind::Notify
    );

    let none = ReleasePackages::default();
    assert_eq!(
        choose_offer(PackageKind::Deb, false, &none, "", "2.39").kind,
        OfferKind::Notify
    );
    assert_eq!(
        choose_offer(PackageKind::Arch, false, &none, "", "").kind,
        OfferKind::Aur
    );
}

// parity: UpdateOffer.AReleaseWithoutASignedManifestIsOnlyNamed
#[test]
fn update_offer_a_release_without_a_signed_manifest_is_only_named() {
    let p = fallback_packages(&make_release(
        "v0.2.0",
        vec![
            ReleaseAsset {
                name: asset_name_for("deb", "0.2.0"),
                size: 10,
                digest: format!("sha256:{}", hash_a()),
            },
            ReleaseAsset {
                name: asset_name_for("appimage", "0.2.0"),
                size: 10,
                digest: format!("sha256:{}", hash_a()),
            },
            ReleaseAsset {
                name: asset_name_for("nsis", "0.2.0"),
                size: 10,
                digest: format!("sha256:{}", hash_a()),
            },
            ReleaseAsset {
                name: asset_name_for("rpm", "0.2.0"),
                size: 10,
                digest: format!("sha256:{}", hash_a()),
            },
        ],
        false,
    ));
    assert_eq!(p.packages.len(), 4);
    assert!(offered_to(&p, Codebase::Current));
    for kind in [PackageKind::Deb, PackageKind::Rpm, PackageKind::AppImage] {
        let offer = choose_offer(kind, false, &p, "", "2.39");
        assert_eq!(offer.kind, OfferKind::Notify);
        assert!(offer.package.name.is_empty());
    }
    assert_eq!(
        choose_offer(PackageKind::NsisUser, true, &p, "10.0.19045", "").kind,
        OfferKind::Notify
    );
    assert_eq!(
        choose_offer(PackageKind::NsisMachine, true, &p, "10.0.19045", "").kind,
        OfferKind::Notify
    );
    assert_eq!(
        choose_offer(PackageKind::Arch, false, &p, "", "2.39").kind,
        OfferKind::Aur
    );
}

// parity: UpdateOffer.DottedVersions
#[test]
fn update_offer_dotted_versions() {
    assert!(dotted_version_at_least("2.39", "2.34"));
    assert!(dotted_version_at_least("2.34", "2.34"));
    assert!(!dotted_version_at_least("2.31", "2.34"));
    assert!(dotted_version_at_least("10.0.22631", "10.0.17763"));
    assert!(dotted_version_at_least("10.1", "10.0.17763"));
    assert!(dotted_version_at_least("2.34.0", "2.34"));
    assert!(dotted_version_at_least("", ""));
    assert!(!dotted_version_at_least("", "2.34"));
    assert!(!dotted_version_at_least("2.x", "2.34"));
    assert!(!dotted_version_at_least("2.39", "2..34"));
}

// parity: UpdateInstall.DeadlineHashesAndCommands
#[test]
fn update_install_deadline_hashes_and_commands() {
    assert_eq!(download_deadline_ms(0), 10 * 60 * 1000);
    assert_eq!(download_deadline_ms(50 * 1024 * 1024), 10 * 60 * 1000);
    assert!(download_deadline_ms(1_i64 << 30) >= (1_i64 << 30) / (100 * 1024) * 1000);
    assert!(is_sha256_hex(&"F".repeat(64)));
    assert!(!is_sha256_hex(&"f".repeat(63)));
    assert_eq!(
        nsis_update_arguments(
            false,
            true,
            42,
            r"C:\Users\A B\AppData\Local\Programs\HikariSub"
        ),
        r"/S /UPDATE /WAITPID=42 /RELAUNCH /CURRENTUSER /D=C:\Users\A B\AppData\Local\Programs\HikariSub"
    );
    assert_eq!(
        nsis_update_arguments(true, false, 7, r"C:\Program Files\HikariSub"),
        r"/S /UPDATE /WAITPID=7 /ALLUSERS /D=C:\Program Files\HikariSub"
    );
    let helper = "/opt/hikarisub/libexec/hikarisub-update-helper";
    assert_eq!(
        manual_install_command(
            helper,
            "/home/a/.cache/HikariSub/Updates/0.2.0/x.deb",
            "0.2.0"
        ),
        "sudo /opt/hikarisub/libexec/hikarisub-update-helper install /home/a/.cache/HikariSub/Updates/0.2.0/x.deb 0.2.0"
    );
    assert_eq!(
        manual_install_command(helper, "/home/a b/x.rpm", "0.3.0-beta.1"),
        "sudo /opt/hikarisub/libexec/hikarisub-update-helper install '/home/a b/x.rpm' 0.3.0-beta.1"
    );
    assert_eq!(
        manual_install_command(helper, "/h/it's.rpm", "1.0.0"),
        "sudo /opt/hikarisub/libexec/hikarisub-update-helper install '/h/it'\\''s.rpm' 1.0.0"
    );
}

// parity: UpdateInstall.EachCopyKeepsItsOwnFiles
#[test]
fn update_install_each_copy_keeps_its_own_files() {
    assert_eq!(
        appimage_staging_path("/home/u/Apps/HikariSub.AppImage", "0.2.0"),
        "/home/u/Apps/.HikariSub.AppImage.0.2.0.update"
    );
    assert_ne!(
        appimage_staging_path("/home/u/Apps/HikariSub-test.AppImage", "0.2.0"),
        appimage_staging_path("/home/u/Apps/HikariSub.AppImage", "0.2.0")
    );
    assert_eq!(appimage_staging_path("HikariSub.AppImage", "0.2.0"), "");
    assert_eq!(appimage_staging_path("/home/u/Apps/", "0.2.0"), "");
    assert_eq!(appimage_staging_path("", "0.2.0"), "");
    assert_eq!(update_copy_key("deb", ""), "deb");
    assert_eq!(update_copy_key("nsis-machine", "/ignored"), "nsis-machine");
    let a = update_copy_key("appimage", "/home/u/Apps/HikariSub.AppImage");
    assert_eq!(a.len(), 25);
    assert!(a.starts_with("appimage-"));
    assert_ne!(
        a,
        update_copy_key("appimage", "/home/u/Apps/HikariSub-test.AppImage")
    );
    assert_eq!(
        a,
        update_copy_key("appimage", "/home/u/Apps/HikariSub.AppImage")
    );
    let portable = whats_new_copy_key("portable-linux", "/home/u/A/hikarisub");
    assert!(portable.starts_with("portable-linux-"));
    assert_ne!(
        portable,
        whats_new_copy_key("portable-linux", "/home/u/B/hikarisub")
    );
    assert_eq!(
        portable,
        whats_new_copy_key("portable-linux", "/home/u/A/hikarisub")
    );
    assert_eq!(
        whats_new_copy_key("appimage", "/home/u/Apps/HikariSub.AppImage"),
        a
    );
    assert_eq!(whats_new_copy_key("deb", ""), "deb");
}

// parity: UpdateInstall.StartupArguments
#[test]
fn update_install_startup_arguments() {
    let a = parse_startup_arguments(&[
        "--hikari-updated-from=0.1.0",
        "episode.ass",
        "--hikari-health=/c/health-0.2.0",
    ]);
    assert!(!a.print_version);
    assert_eq!(a.updated_from, "0.1.0");
    assert_eq!(a.health_file, "/c/health-0.2.0");
    assert_eq!(a.rest, vec!["episode.ass"]);
    assert!(parse_startup_arguments(&["--version"]).print_version);
    assert!(parse_startup_arguments(&[]).rest.is_empty());
    assert!(
        parse_startup_arguments(&["episode.ass"])
            .export_docs
            .is_none()
    );
    assert_eq!(
        parse_startup_arguments(&["--export-docs", "out/docs"])
            .export_docs
            .as_deref(),
        Some("out/docs")
    );
    assert_eq!(
        parse_startup_arguments(&["--export-docs=out/docs"])
            .export_docs
            .as_deref(),
        Some("out/docs")
    );
    assert_eq!(
        parse_startup_arguments(&["--export-docs"])
            .export_docs
            .as_deref(),
        Some("")
    );
    assert!(
        parse_startup_arguments(&["--export-docs", "out/docs"])
            .rest
            .is_empty()
    );
    assert!(!a.mcp);
    assert!(parse_startup_arguments(&["--mcp"]).mcp);
    assert!(parse_startup_arguments(&["--mcp"]).rest.is_empty());
    let channel = parse_startup_arguments(&["--mcp", "--channel", "hikarisub-ch-1"]);
    assert!(channel.mcp);
    assert_eq!(channel.mcp_channel, "hikarisub-ch-1");
    assert!(channel.rest.is_empty());
    let http = parse_startup_arguments(&["--mcp", "--channel-url", "http://127.0.0.1:9/mcp"]);
    assert_eq!(http.mcp_channel_url, "http://127.0.0.1:9/mcp");
    assert!(http.mcp_channel.is_empty());
    assert!(http.rest.is_empty());
}

// parity: StartupArguments.WindowFlagsLeaveTheFiles
#[test]
fn startup_arguments_window_flags_leave_the_files() {
    assert_eq!(
        parse_startup_arguments(&["show"]).window,
        WindowRequest::Default
    );
    for flag in ["-n", "--new-window"] {
        let a = parse_startup_arguments(&[flag, "show", "show/ep01.ass"]);
        assert_eq!(a.window, WindowRequest::New);
        assert_eq!(a.rest, vec!["show", "show/ep01.ass"]);
    }
    for flag in ["-r", "--reuse-window"] {
        assert_eq!(
            parse_startup_arguments(&["show", flag]).window,
            WindowRequest::Reuse
        );
    }
    assert_eq!(
        parse_startup_arguments(&["-n", "-r"]).window,
        WindowRequest::Reuse
    );
}

// parity: StartupArguments.TestPluginTakesAFolderAScriptAndItsOptions
#[test]
fn startup_arguments_test_plugin_takes_a_folder_a_script_and_its_options() {
    let a = parse_startup_arguments(&[
        "--test-plugin",
        "my-plugin",
        "tests.jsonl",
        "--document",
        "fixture.ass",
        "--timeout",
        "2500",
        "--json",
    ]);
    let tp = a.test_plugin.expect("test_plugin");
    assert_eq!(tp.folder, "my-plugin");
    assert_eq!(tp.script, "tests.jsonl");
    assert_eq!(tp.document, "fixture.ass");
    assert_eq!(tp.step_timeout_ms, 2500);
    assert!(tp.json);
    assert!(tp.problem.is_empty());
    assert!(a.rest.is_empty());

    let plain = parse_startup_arguments(&["--test-plugin", "my-plugin", "tests.jsonl"])
        .test_plugin
        .expect("plain");
    assert_eq!(plain.step_timeout_ms, 10_000);
    assert!(!plain.json);
    assert!(
        parse_startup_arguments(&["episode.ass"])
            .test_plugin
            .is_none()
    );
}

// parity: StartupArguments.ABadTestPluginCommandLineSaysWhy
#[test]
fn startup_arguments_a_bad_test_plugin_command_line_says_why() {
    assert_eq!(
        parse_startup_arguments(&["--test-plugin", "my-plugin"])
            .test_plugin
            .unwrap()
            .problem,
        "--test-plugin needs a plugin folder and a tests.jsonl file"
    );
    assert_eq!(
        parse_startup_arguments(&["--test-plugin", "p", "t.jsonl", "--timeout", "soon"])
            .test_plugin
            .unwrap()
            .problem,
        "--timeout needs a number of milliseconds above 0"
    );
    assert_eq!(
        parse_startup_arguments(&["--test-plugin", "p", "t.jsonl", "--document"])
            .test_plugin
            .unwrap()
            .problem,
        "--document needs a value"
    );
    assert_eq!(
        parse_startup_arguments(&["--test-plugin", "p", "t.jsonl", "--verbose"])
            .test_plugin
            .unwrap()
            .problem,
        "unknown option --verbose"
    );
}

// parity: StartupArguments.OpenFolderAsksForAFolder
#[test]
fn startup_arguments_open_folder_asks_for_a_folder() {
    assert!(!parse_startup_arguments(&["show"]).open_folder);
    let a = parse_startup_arguments(&["--open-folder", "-n"]);
    assert!(a.open_folder);
    assert_eq!(a.window, WindowRequest::New);
    assert!(a.rest.is_empty());
}

// parity: UpdateVerify.releaseVersionsOnly
#[test]
fn update_verify_release_versions_only() {
    assert!(is_release_version("0.2.0"));
    assert!(is_release_version("0.2.0-beta.1"));
    for bad in [
        "",
        "v0.2.0",
        "0.2.0+build.1",
        "01.2.0",
        "0.2",
        "0.2.0.1",
        "0.2.0;id",
        "0.2.0 ",
        "0.2.0/../x",
        "../0.2.0",
        "0.2.0-01",
    ] {
        assert!(!is_release_version(bad), "{bad}");
    }
    assert!(!is_release_version(&"1".repeat(70)));

    assert_eq!(check_install_version("0.2.0", "0.1.0"), InstallCheck::Ok);
    assert_eq!(check_install_version("0.1.0", "0.0.9"), InstallCheck::Ok);
    assert_eq!(
        check_install_version("0.2.0", "0.2.0"),
        InstallCheck::BadVersion
    );
    assert_eq!(
        check_install_version("0.1.0", "0.2.0"),
        InstallCheck::BadVersion
    );
    assert_eq!(
        check_install_version("0.2.0-rc.1", "0.2.0"),
        InstallCheck::BadVersion
    );
    assert_eq!(
        check_install_version("v0.3.0", "0.2.0"),
        InstallCheck::BadVersion
    );
}

// parity: UpdateVerify.sumsUrlIsBuiltFromTheVersionOnly
#[test]
fn update_verify_sums_url_is_built_from_the_version_only() {
    assert_eq!(
        sums_url("0.2.0"),
        "https://github.com/altqx/hikari/releases/download/v0.2.0/SHA256SUMS"
    );
    assert_eq!(
        sums_url("0.2.0-rc.1"),
        "https://github.com/altqx/hikari/releases/download/v0.2.0-rc.1/SHA256SUMS"
    );
    assert!(sums_url("0.2.0/../../evil").is_empty());
    assert!(sums_url("0.2.0?x=1").is_empty());
}

// parity: UpdateVerify.findsTheDigestListedOnceForTheName
#[test]
fn update_verify_finds_the_digest_listed_once_for_the_name() {
    let setup = "HikariSub-0.2.0-windows-x64-setup.exe";
    let sums = format!(
        "{}  {setup}\n{}  hikarisub-0.2.0-linux-amd64.deb\n",
        hash_a(),
        hash_b()
    );
    assert_eq!(listed_sha256(&sums, setup), Some(hash_a()));
    assert_eq!(
        listed_sha256(&sums, "hikarisub-0.2.0-linux-amd64.deb"),
        Some(hash_b())
    );
    assert_eq!(
        listed_sha256(&format!("{} *{setup}\r\n", hash_a()), setup),
        Some(hash_a())
    );
    assert_eq!(
        listed_sha256(&sums, "HikariSub-0.2.0-windows-x64-setup"),
        None
    );
    assert_eq!(
        listed_sha256(&format!("{}  x{setup}\n", hash_a()), setup),
        None
    );
    assert_eq!(
        listed_sha256(&format!("{sums}{}  {setup}\n", hash_a()), setup),
        None
    );
    assert_eq!(
        listed_sha256(&format!("{}  {setup}\n", "A".repeat(64)), setup),
        None
    );
    assert_eq!(
        listed_sha256(&format!("{} {setup}\n", hash_a()), setup),
        None
    );
    assert_eq!(listed_sha256("", setup), None);
    assert_eq!(
        listed_sha256(&format!("{sums}{}", "\n".repeat(MAX_SUMS_BYTES)), setup),
        None
    );
}

// parity: UpdateVerify.theCallersDigestHasNoSay
#[test]
fn update_verify_the_callers_digest_has_no_say() {
    let setup = "HikariSub-0.2.0-windows-x64-setup.exe";
    let line = format!("{}  {setup}\n", hash_a());
    assert_eq!(
        check_listed_sha256(&line, setup, &hash_b()),
        InstallCheck::Mismatch
    );
    assert_eq!(
        check_listed_sha256(&line, setup, &hash_a()),
        InstallCheck::Ok
    );
    let both = format!("{}  HikariSub-0.2.0-windows-x64.zip\n{line}", hash_b());
    assert_eq!(
        check_listed_sha256(&both, setup, &hash_b()),
        InstallCheck::Mismatch
    );
    let other = format!("{}  hikarisub-0.2.0-linux-amd64.deb\n", hash_b());
    assert_eq!(
        check_listed_sha256(&other, setup, &hash_b()),
        InstallCheck::NotListed
    );
}

// parity: UpdateVerify.applyArgumentsAreAVersionAFileAPidAndAFlag
#[test]
fn update_verify_apply_arguments_are_a_version_a_file_a_pid_and_a_flag() {
    let req = parse_apply_arguments(&["0.2.0", r"C:\Users\a b\x.exe", "4242", "1"]).unwrap();
    assert_eq!(req.version, "0.2.0");
    assert_eq!(req.file, r"C:\Users\a b\x.exe");
    assert_eq!(req.pid, 4242);
    assert!(req.relaunch);

    let extra = hash_a();
    assert!(parse_apply_arguments(&["0.2.0", r"C:\x.exe", "4242", "1", &extra]).is_none());
    assert!(parse_apply_arguments(&["0.2.0", r"C:\x.exe", "4242"]).is_none());
    assert!(parse_apply_arguments(&["v0.2.0", r"C:\x.exe", "4242", "0"]).is_none());
    assert!(parse_apply_arguments(&["0.2.0", "x.exe", "4242", "0"]).is_none());
    assert!(parse_apply_arguments(&["0.2.0", r"\\server\share\x.exe", "4242", "0"]).is_none());
    assert!(parse_apply_arguments(&["0.2.0", r"C:\a\..\x.exe", "4242", "0"]).is_none());
    assert!(parse_apply_arguments(&["0.2.0", r"C:\a\.. \x.exe", "4242", "0"]).is_none());
    assert!(parse_apply_arguments(&["0.2.0", r"C:\a.\x.exe", "4242", "0"]).is_none());
    assert!(parse_apply_arguments(&["0.2.0", r"C:\x.exe ", "4242", "0"]).is_none());
    assert!(parse_apply_arguments(&["0.2.0", r"C:\a.b\x.exe", "4242", "0"]).is_some());
    assert!(parse_apply_arguments(&["0.2.0", r"C:\x.exe:stream", "4242", "0"]).is_none());
    assert!(parse_apply_arguments(&["0.2.0", "C:/x.exe", "4242", "0"]).is_none());
    assert!(parse_apply_arguments(&["0.2.0", r"C:\x.exe", "0", "0"]).is_none());
    assert!(parse_apply_arguments(&["0.2.0", r"C:\x.exe", "-1", "0"]).is_none());
    assert!(parse_apply_arguments(&["0.2.0", r"C:\x.exe", "99999999999", "0"]).is_none());
    assert!(parse_apply_arguments(&["0.2.0", r"C:\x.exe", "4242", "yes"]).is_none());
}

fn minisign_fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../minisign/tests/fixtures")
        .join(name);
    fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

fn minisign_fixture_text(name: &str) -> String {
    String::from_utf8(minisign_fixture(name)).unwrap()
}

fn minisign_key(name: &str) -> PublicKey {
    parse_public_key(&minisign_fixture_text(&format!("{name}.pub"))).unwrap()
}

// parity: ReleaseSignature.PrehashedAndLegacySignaturesOfThisReleasePass
#[test]
fn release_signature_prehashed_and_legacy_signatures_of_this_release_pass() {
    let msg = minisign_fixture("message.txt");
    let pre = minisign_fixture_text("prehashed.minisig");
    let leg = minisign_fixture_text("legacy.minisig");
    let a = minisign_key("a");
    let b = minisign_key("b");
    assert_eq!(
        release_signature_problem(&msg, Some(&pre), "v1.0.0", MANIFEST_ASSET, &[a]),
        None
    );
    assert_eq!(
        release_signature_problem(&msg, Some(&leg), "v1.0.0", MANIFEST_ASSET, &[a]),
        None
    );
    assert_eq!(
        release_signature_problem(&msg, Some(&pre), "v1.0.0", MANIFEST_ASSET, &[b, a]),
        None
    );
}

// parity: ReleaseSignature.EachTamperingIsRefused
#[test]
fn release_signature_each_tampering_is_refused() {
    let msg = minisign_fixture("message.txt");
    let mut tampered = msg.clone();
    tampered.push(b' ');
    let a = minisign_key("a");
    let b = minisign_key("b");
    for sig_name in ["prehashed.minisig", "legacy.minisig"] {
        let sig = minisign_fixture_text(sig_name);
        assert_eq!(
            release_signature_problem(&tampered, Some(&sig), "v1.0.0", MANIFEST_ASSET, &[a]),
            Some(SignatureProblem::BadSignature)
        );
        assert_eq!(
            release_signature_problem(&msg, Some(&sig), "v1.0.1", MANIFEST_ASSET, &[a]),
            Some(SignatureProblem::OtherRelease)
        );
        assert_eq!(
            release_signature_problem(&msg, Some(&sig), "v1.0.0", SUMS_NAME, &[a]),
            Some(SignatureProblem::OtherRelease)
        );
        assert_eq!(
            release_signature_problem(&msg, Some(&sig), "v1.0.0", MANIFEST_ASSET, &[b]),
            Some(SignatureProblem::UntrustedKey)
        );
        assert_eq!(
            release_signature_problem(&msg, Some(&sig), "v1.0.0", MANIFEST_ASSET, &[]),
            Some(SignatureProblem::UntrustedKey)
        );
    }
    assert_eq!(
        release_signature_problem(
            &msg,
            Some(&minisign_fixture_text("changed-comment.minisig")),
            "v1.0.0",
            MANIFEST_ASSET,
            &[a],
        ),
        Some(SignatureProblem::BadSignature)
    );
    assert_eq!(
        release_signature_problem(
            &msg,
            Some(&minisign_fixture_text("by-b.minisig")),
            "v1.0.0",
            MANIFEST_ASSET,
            &[a],
        ),
        Some(SignatureProblem::UntrustedKey)
    );
    assert_eq!(
        release_signature_problem(
            &msg,
            Some(&minisign_fixture_text("b-claims-a.minisig")),
            "v1.0.0",
            MANIFEST_ASSET,
            &[a],
        ),
        Some(SignatureProblem::BadSignature)
    );
    let mut other_id = a;
    other_id.id[0] ^= 1;
    assert_eq!(
        release_signature_problem(
            &msg,
            Some(&minisign_fixture_text("prehashed.minisig")),
            "v1.0.0",
            MANIFEST_ASSET,
            &[other_id],
        ),
        Some(SignatureProblem::UntrustedKey)
    );
}

// parity: ReleaseSignature.AMissingOrOversizeSignatureIsRefused
#[test]
fn release_signature_a_missing_or_oversize_signature_is_refused() {
    let msg = minisign_fixture("message.txt");
    let a = minisign_key("a");
    assert_eq!(
        release_signature_problem(&msg, None, "v1.0.0", MANIFEST_ASSET, &[a]),
        Some(SignatureProblem::Missing)
    );
    let mut oversize = minisign_fixture_text("prehashed.minisig");
    while oversize.len() <= MAX_SIGNATURE_BYTES {
        oversize.push('\n');
    }
    assert_eq!(
        release_signature_problem(&msg, Some(&oversize), "v1.0.0", MANIFEST_ASSET, &[a]),
        Some(SignatureProblem::TooLarge)
    );
    assert_eq!(
        release_signature_problem(&msg, Some(""), "v1.0.0", MANIFEST_ASSET, &[a]),
        Some(SignatureProblem::Malformed)
    );
}

// parity: ReleaseSignature.TheTrustedCommentNamesTheTagAndTheFile
#[test]
fn release_signature_the_trusted_comment_names_the_tag_and_the_file() {
    assert_eq!(
        release_trusted_comment("v0.1.0-beta.4", MANIFEST_ASSET),
        "hikarisub v0.1.0-beta.4 hikarisub-update.json"
    );
    assert_eq!(
        release_trusted_comment("v0.1.0", SUMS_NAME),
        "hikarisub v0.1.0 SHA256SUMS"
    );
}

// parity: ReleaseSignature.EveryShippedKeyParses
#[test]
fn release_signature_every_shipped_key_parses() {
    let keys = release_keys();
    assert_eq!(keys.len(), RELEASE_KEYS.len());
    assert_eq!(keys[0].id_text(), "A97C7A20EFD98999");
}

fn wn_release(tag: &str, prerelease: bool, draft: bool) -> ReleaseEntry {
    ReleaseEntry {
        tag: tag.to_owned(),
        name: format!("HikariSub {}", &tag[1..]),
        url: String::new(),
        notes: format!("Notes {tag}"),
        draft,
        prerelease,
        assets: Vec::new(),
        published: String::new(),
    }
}

fn wn_tags(releases: &[ReleaseEntry]) -> Vec<String> {
    releases.iter().map(|r| r.tag.clone()).collect()
}

fn wn_feed() -> Vec<ReleaseEntry> {
    vec![
        wn_release("v0.1.4", false, true),
        wn_release("v0.1.3", false, false),
        wn_release("v0.1.3-beta.2", true, false),
        wn_release("v0.1.2", false, false),
        wn_release("v0.1.2-rc.1", true, false),
        wn_release("v0.1.1", false, false),
        wn_release("v0.0.3", false, false),
        wn_release("v0.1.0", false, false),
        wn_release("qt-metadata-linux-6.11.2-20261002", true, false),
        wn_release("v0.0.2-rc.4", true, false),
    ]
}

// parity: WhatsNew.TheReleasesAfterTheVersionRunBeforeUpToTheInstalledOne
#[test]
fn whats_new_the_releases_after_the_version_run_before_up_to_the_installed_one() {
    assert_eq!(
        wn_tags(&whats_new_releases(&wn_feed(), "0.1.1", "0.1.3")),
        vec!["v0.1.3", "v0.1.3-beta.2", "v0.1.2", "v0.1.2-rc.1"]
    );
    assert_eq!(
        wn_tags(&whats_new_releases(&wn_feed(), "0.1.0", "0.1.2")),
        vec!["v0.1.2", "v0.1.2-rc.1", "v0.1.1"]
    );
    let releases = whats_new_releases(&wn_feed(), "0.1.2", "0.1.3");
    assert_eq!(releases.len(), 2);
    assert_eq!(releases[0].notes, "Notes v0.1.3");
    assert_eq!(releases[0].name, "HikariSub 0.1.3");
}

// parity: WhatsNew.AFirstStartOrADowngradeShowsTheInstalledVersionAlone
#[test]
fn whats_new_a_first_start_or_a_downgrade_shows_the_installed_version_alone() {
    let feed = wn_feed();
    assert_eq!(
        wn_tags(&whats_new_releases(&feed, "", "0.1.3")),
        vec!["v0.1.3"]
    );
    assert_eq!(
        wn_tags(&whats_new_releases(&feed, "0.1.3", "0.1.3")),
        vec!["v0.1.3"]
    );
    assert_eq!(
        wn_tags(&whats_new_releases(&feed, "0.2.0", "0.1.3")),
        vec!["v0.1.3"]
    );
    assert_eq!(
        wn_tags(&whats_new_releases(&feed, "not a version", "0.1.3")),
        vec!["v0.1.3"]
    );
    assert_eq!(
        wn_tags(&whats_new_releases(&feed, "0.0.2", "0.1.3")),
        vec!["v0.1.3"]
    );
    assert_eq!(whats_new_releases(&feed, "0.1.1", "0.1.5").len(), 4);
    assert!(whats_new_releases(&feed, "", "0.1.5").is_empty());
    assert!(whats_new_releases(&feed, "0.1.1", "dev").is_empty());
}

// parity: WhatsNew.OneEntryPerVersionTheFirstListedWins
#[test]
fn whats_new_one_entry_per_version_the_first_listed_wins() {
    let mut releases = wn_feed();
    let mut again = wn_release("v0.1.2", false, false);
    again.notes = "A second release of the same tag".into();
    releases.push(again);
    let found = whats_new_releases(&releases, "0.1.1", "0.1.2");
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].notes, "Notes v0.1.2");
}

// parity: WhatsNew.TheChannelPicksWhatShows
#[test]
fn whats_new_the_channel_picks_what_shows() {
    let releases = whats_new_releases(&wn_feed(), "0.1.1", "0.1.3");
    let shown = whats_new_shown(&releases, "0.1.3", true);
    assert_eq!(wn_tags(&shown.releases), vec!["v0.1.3", "v0.1.2"]);
    assert_eq!(shown.more, 0);
    let shown = whats_new_shown(&releases, "0.1.3", false);
    assert_eq!(
        wn_tags(&shown.releases),
        vec!["v0.1.3", "v0.1.3-beta.2", "v0.1.2", "v0.1.2-rc.1"]
    );
    let tagged = vec![
        wn_release("v0.1.3", false, false),
        wn_release("v0.1.3-rc.1", false, false),
    ];
    assert_eq!(
        wn_tags(&whats_new_shown(&tagged, "0.1.3", true).releases),
        vec!["v0.1.3"]
    );
}

// parity: WhatsNew.ABetaShowsItsBetaNotesEvenWithStableVersionsOnly
#[test]
fn whats_new_a_beta_shows_its_beta_notes_even_with_stable_versions_only() {
    let to_beta = whats_new_releases(&wn_feed(), "0.1.1", "0.1.3-beta.2");
    assert_eq!(
        wn_tags(&whats_new_shown(&to_beta, "0.1.3-beta.2", true).releases),
        vec!["v0.1.3-beta.2", "v0.1.2", "v0.1.2-rc.1"]
    );
}

// parity: WhatsNew.AtMostTenVersionsThenHowManyMore
#[test]
fn whats_new_at_most_ten_versions_then_how_many_more() {
    let releases: Vec<ReleaseEntry> = (0..=14)
        .rev()
        .map(|patch| wn_release(&format!("v0.1.{patch}"), false, false))
        .collect();
    let between = whats_new_releases(&releases, "0.1.0", "0.1.14");
    assert_eq!(between.len(), 14);
    let shown = whats_new_shown(&between, "0.1.14", true);
    assert_eq!(shown.releases.len(), MAX_WHATS_NEW);
    assert_eq!(shown.releases.first().unwrap().tag, "v0.1.14");
    assert_eq!(shown.releases.last().unwrap().tag, "v0.1.5");
    assert_eq!(shown.more, 4);
}

// parity: WhatsNew.TheVersionRunBeforeIsKeptUntilTheNextUpdate
#[test]
fn whats_new_the_version_run_before_is_kept_until_the_next_update() {
    assert_eq!(whats_new_since("", "", "0.1.1"), "");
    assert_eq!(whats_new_since("0.1.1", "", "0.1.3"), "0.1.1");
    assert_eq!(whats_new_since("0.1.1", "0.1.0", "0.1.3"), "0.1.1");
    assert_eq!(whats_new_since("0.1.3", "0.1.1", "0.1.3"), "0.1.1");
    assert_eq!(whats_new_since("0.2.0", "0.1.1", "0.1.3"), "");
    assert_eq!(whats_new_since("0.1.3", "0.2.0", "0.1.3"), "");
    assert_eq!(whats_new_since("0.0.2", "", "0.1.3"), "");
    assert_eq!(whats_new_since("not a version", "", "0.1.3"), "");
}

// parity: Settings.ABeta3SettingsFileStillGetsTheNextBeta
#[test]
fn settings_a_beta3_settings_file_still_gets_the_next_beta() {
    use hikari_settings::{Defaults, MemoryStorage, Settings};

    let feed = vec![ReleaseEntry {
        tag: "v0.1.0-beta.5".into(),
        url: "u".into(),
        prerelease: true,
        ..ReleaseEntry::default()
    }];
    let offered = |settings: &Settings<MemoryStorage>| {
        update_candidates(
            &feed,
            "0.1.0-beta.4",
            settings.boolean("updater.checkForStable"),
        )
        .len()
    };
    let fresh = Settings::with_defaults(MemoryStorage::default(), Defaults::for_build(true));
    assert_eq!(offered(&fresh), 1);

    let mut off = Settings::with_defaults(MemoryStorage::default(), Defaults::for_build(true));
    off.set("updater.checkForStable", false).unwrap();
    assert_eq!(offered(&off), 1);
}

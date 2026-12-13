use hikari_plugin_protocol::manifest::ManifestProblemKind;
use hikari_plugin_runtime::package::{
    ContentFileChecks, MAX_PACKAGE_BYTES, MAX_PACKAGE_FILES, MAX_PLATFORM_PACKAGE_BYTES,
    PackageFile, PackageProblem, PackageProblemKind as Kind, open_package, this_platform,
};

const MANIFEST: &str = r#"{"id": "com.example.hello", "name": "Hello", "version": "1.0.0", "api": 1, "main": "lua/main.lua", "authors": ["Ana"]}"#;

fn pf(path: &str, data: &[u8]) -> PackageFile {
    PackageFile {
        path: path.to_owned(),
        data: data.to_vec(),
    }
}

fn plugin(extra: Vec<PackageFile>) -> Vec<PackageFile> {
    let mut files = vec![
        pf("hikari-plugin.json", MANIFEST.as_bytes()),
        pf("lua/main.lua", b"return {}"),
    ];
    files.extend(extra);
    files
}

fn problem(files: Vec<PackageFile>) -> PackageProblem {
    open_package(files, 1, &ContentFileChecks::default()).expect_err("expected package problem")
}

fn be(value: u32, count: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(count);
    for shift in (0..count).rev() {
        out.push(((value >> (shift * 8)) & 0xFF) as u8);
    }
    out
}

fn png(width: u32, height: u32, min_size: usize) -> Vec<u8> {
    let mut s = b"\x89PNG\r\n\x1A\n".to_vec();
    s.extend(be(13, 4));
    s.extend(b"IHDR");
    s.extend(be(width, 4));
    s.extend(be(height, 4));
    s.extend(b"\x08\x06\x00\x00\x00");
    if s.len() < min_size {
        s.resize(min_size, 0);
    }
    s
}

fn jpeg(width: u32, height: u32, frame: bool) -> Vec<u8> {
    let mut s = b"\xFF\xD8\xFF\xE0\x00\x10JFIF\x00\x01\x01\x00\x00\x01\x00\x01\x00\x00".to_vec();
    if frame {
        s.extend(b"\xFF\xC2\x00\x11\x08");
        s.extend(be(height, 2));
        s.extend(be(width, 2));
        s.push(3);
        s.extend([0u8; 9]);
    }
    s.extend(b"\xFF\xDA\x00\x02\xFF\xD9");
    s
}

fn svg(body: &str, root: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\" {root}>{body}</svg>\n"
    )
}

fn with_media(fields: &str, extra: Vec<PackageFile>) -> Vec<PackageFile> {
    let mut m = MANIFEST.to_owned();
    let idx = m.rfind('}').unwrap();
    m.insert_str(idx, &format!(", {fields}"));
    let mut files = vec![
        pf("hikari-plugin.json", m.as_bytes()),
        pf("lua/main.lua", b"return {}"),
    ];
    files.extend(extra);
    files
}

fn other_platform() -> &'static str {
    if this_platform() == "linux-x64" {
        "windows-x64"
    } else {
        "linux-x64"
    }
}

fn with_programs(extra: Vec<PackageFile>) -> Vec<PackageFile> {
    let here = this_platform();
    let other = other_platform();
    let manifest = format!(
        r#"{{"id": "com.example.hello", "name": "Hello", "version": "1.0.0", "api": 1, "main": "lua/main.lua", "authors": ["Ana"], "permissions": {{"programs": "Runs helper"}}, "contributes": {{"programs": [{{"id": "tool", "title": "Tool", "platforms": {{"{here}": {{"path": "bin/here/tool"}}, "{other}": {{"path": "bin/other/tool"}}}}}}]}}}}"#
    );
    let mut files = vec![
        pf("hikari-plugin.json", manifest.as_bytes()),
        pf("lua/main.lua", b"return {}"),
    ];
    files.extend(extra);
    files
}

// parity: PluginPackage.AWellFormedPackageOpens
#[test]
fn a_well_formed_package_opens() {
    let pkg = open_package(
        plugin(vec![pf("README.md", b"hi"), pf("lua/lib/util.lua", b"")]),
        1,
        &ContentFileChecks::default(),
    )
    .expect("opens");
    assert_eq!(pkg.manifest.main, "lua/main.lua");
    assert_eq!(pkg.files.len(), 4);
}

// parity: PluginPackage.PathsThatEscapeOrCannotExistAreRefused
#[test]
fn paths_that_escape_or_cannot_exist_are_refused() {
    for path in [
        "../evil.lua",
        "/etc/passwd",
        "lua/../../x",
        "a\\b.lua",
        "C:x",
        "lua//x",
        "lua/./x",
        "CON",
        "nul.txt",
        "lpt1.lua",
        "trailing.",
        "trailing ",
        "lua/",
        "",
        "a\nb",
    ] {
        let p = problem(plugin(vec![pf(path, b"x")]));
        assert_eq!(p.kind, Kind::BadPath, "path={path:?}");
        assert_eq!(p.path, path);
    }
}

// parity: PluginPackage.AMissingManifestOrMainIsRefused
#[test]
fn a_missing_manifest_or_main_is_refused() {
    let no_manifest = problem(vec![pf("lua/main.lua", b"return {}")]);
    assert_eq!(no_manifest.kind, Kind::NoManifest);
    assert_eq!(no_manifest.path, "hikari-plugin.json");

    let no_main = problem(vec![pf("hikari-plugin.json", MANIFEST.as_bytes())]);
    assert_eq!(no_main.kind, Kind::MissingMain);
    assert_eq!(no_main.path, "lua/main.lua");
}

// parity: PluginPackage.AManifestProblemCarriesThrough
#[test]
fn a_manifest_problem_carries_through() {
    let p = problem(vec![pf(
        "hikari-plugin.json",
        br#"{"id": "com.example.hello", "name": "Hello", "version": "1.0.0", "api": 99, "authors": ["Ana"]}"#,
    )]);
    assert_eq!(p.kind, Kind::Manifest);
    assert_eq!(
        p.manifest.as_ref().unwrap().kind,
        ManifestProblemKind::NeedsNewerApi
    );
    assert_eq!(p.manifest.as_ref().unwrap().needed_api, 99);
}

// parity: PluginPackage.OversizePackagesAreRefused
#[test]
fn oversize_packages_are_refused() {
    let too_big = problem(plugin(vec![pf(
        "big.bin",
        &vec![0u8; MAX_PACKAGE_BYTES + 1],
    )]));
    assert_eq!(too_big.kind, Kind::TooLarge);

    let mut many = plugin(vec![]);
    for i in 0..MAX_PACKAGE_FILES {
        many.push(pf(&format!("f/{i}.txt"), b"x"));
    }
    assert_eq!(problem(many).kind, Kind::TooLarge);
}

// parity: PluginPackage.APackageBuiltForOnePlatformMayHold256Megabytes
#[test]
fn a_package_built_for_one_platform_may_hold_256_megabytes() {
    let over_64 = vec![0u8; MAX_PACKAGE_BYTES + 1];
    assert!(
        open_package(
            with_programs(vec![pf("bin/here/tool", b"x"), pf("big.bin", &over_64)]),
            1,
            &ContentFileChecks::default(),
        )
        .is_ok()
    );
    assert_eq!(
        problem(with_programs(vec![
            pf("bin/here/tool", b"x"),
            pf("bin/other/tool", b"y"),
            pf("big.bin", &over_64),
        ]))
        .kind,
        Kind::TooLarge
    );
    assert_eq!(
        problem(with_programs(vec![
            pf("bin/here/tool", b"x"),
            pf("big.bin", &vec![0u8; MAX_PLATFORM_PACKAGE_BYTES]),
        ]))
        .kind,
        Kind::TooLarge
    );
}

// parity: PluginPackage.AProgramPluginNeedsItsProgramForThisComputer
#[test]
fn a_program_plugin_needs_its_program_for_this_computer() {
    let manifest_for = |plat: &str| {
        format!(
            r#"{{"id": "com.example.hello", "name": "Hello", "version": "1.0.0", "api": 1, "authors": ["Ana"], "main": {{"program": "core"}}, "permissions": {{"programs": "Is the plugin"}}, "contributes": {{"programs": [{{"id": "core", "title": "Core", "api": true, "platforms": {{"{plat}": {{"path": "bin/core"}}}}}}]}}}}"#
        )
    };
    assert!(
        open_package(
            vec![
                pf(
                    "hikari-plugin.json",
                    manifest_for(this_platform()).as_bytes()
                ),
                pf("bin/core", b"x"),
            ],
            1,
            &ContentFileChecks::default(),
        )
        .is_ok()
    );
    let elsewhere = problem(vec![
        pf(
            "hikari-plugin.json",
            manifest_for(other_platform()).as_bytes(),
        ),
        pf("bin/core", b"x"),
    ]);
    assert_eq!(elsewhere.kind, Kind::MainProgramUnavailable);
    assert_eq!(elsewhere.path, "Core");
}

// parity: PluginPackage.MediaThatFollowsTheRulesOpens
#[test]
fn media_that_follows_the_rules_opens() {
    let mut readme = vec![b'a'; 128 * 1024 - 4];
    readme.extend_from_slice("\u{00E9}\u{00E9}".as_bytes());
    assert!(
        open_package(
            with_media(
                r#""icon": "media/icon.png", "screenshots": [{"path": "media/a.png", "caption": "A"}, {"path": "b.jpg", "caption": "B"}, {"path": "c.png", "caption": "C"}, {"path": "d.jpg", "caption": "D"}]"#,
                vec![
                    pf("media/icon.png", &png(256, 256, 256 * 1024)),
                    pf("media/a.png", &png(1920, 1080, 2 * 1024 * 1024)),
                    pf("b.jpg", &jpeg(1280, 720, true)),
                    pf("c.png", &png(1366, 768, 0)),
                    pf("d.jpg", &jpeg(1600, 900, true)),
                    pf("README.md", &readme),
                ],
            ),
            1,
            &ContentFileChecks::default(),
        )
        .is_ok()
    );
    let valid_svg = svg(
        concat!(
            r#"<!-- <script> --><defs><linearGradient id="g"/></defs>"#,
            r##"<use href="#g" xlink:href="#g" style="fill: url( '#g')"/>"##,
            r#"<style><![CDATA[ rect { fill: url(#g) } ]]></style><svg:rect width="1"/>"#,
        ),
        r#"xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0,0,48,48""#,
    );
    assert!(
        open_package(
            with_media(
                r#""icon": "icon.svg""#,
                vec![pf("icon.svg", valid_svg.as_bytes())]
            ),
            1,
            &ContentFileChecks::default(),
        )
        .is_ok()
    );
    assert!(
        open_package(
            with_media(
                r#""summary": "Hi""#,
                vec![pf("readme.md", b"\xFF"), pf("docs/README.md", b"\xFF")],
            ),
            1,
            &ContentFileChecks::default(),
        )
        .is_ok()
    );
}

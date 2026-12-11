use hikari_plugin_protocol::manifest::ManifestProblemKind;
use hikari_plugin_runtime::package::{
    ContentFileChecks, MAX_PACKAGE_BYTES, MAX_PACKAGE_FILES, MAX_PLATFORM_PACKAGE_BYTES,
    PackageFile, PackageProblem, PackageProblemKind as Kind, open_package, this_platform,
};
use hikari_plugin_runtime::qml_imports::qml_import_problem;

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

fn media_problem(fields: &str, extra: Vec<PackageFile>) -> PackageProblem {
    let p = problem(with_media(fields, extra));
    assert_eq!(p.kind, Kind::Media, "fields={fields}");
    p
}

fn icon_refusal(path: &str, data: Vec<u8>) -> String {
    let p = media_problem(&format!(r#""icon": "{path}""#), vec![pf(path, &data)]);
    assert_eq!(p.path, path);
    p.detail
}

fn svg_refusal(text: &str) -> String {
    icon_refusal("icon.svg", text.as_bytes().to_vec())
}

fn shot_refusal(path: &str, data: Vec<u8>) -> String {
    let p = media_problem(
        &format!(r#""screenshots": [{{"path": "{path}", "caption": "c"}}]"#),
        vec![pf(path, &data)],
    );
    assert_eq!(p.path, path);
    p.detail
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

fn data_package(contributes: &str, extra: Vec<PackageFile>) -> Vec<PackageFile> {
    let manifest = format!(
        r#"{{"id": "com.example.hello", "name": "Hello", "version": "1.0.0", "api": 1, "authors": ["Ana"], "contributes": {contributes}}}"#
    );
    let mut files = vec![pf("hikari-plugin.json", manifest.as_bytes())];
    files.extend(extra);
    files
}

fn sample_theme(theme_type: &str, accent_title: &str) -> String {
    format!(
        r##"{{"id": "dusk", "title": "Dusk", "type": "{theme_type}", "roles": {{"canvas": "#111111"}}, "accents": [{{"id": "ember", "title": "{accent_title}", "colour": "#e07040"}}]}}"##
    )
}

fn good_interface_svg() -> Vec<u8> {
    svg(
        r#"<path d="M1 1 L15 15" fill="none" stroke="currentColor"/>"#,
        r#"viewBox="0 0 16 16""#,
    )
    .into_bytes()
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

// parity: PluginPackage.PathsThatCollideAreRefused
#[test]
fn paths_that_collide_are_refused() {
    assert_eq!(
        problem(plugin(vec![pf("LUA/MAIN.lua", b"")])).kind,
        Kind::BadPath
    );
    assert_eq!(problem(plugin(vec![pf("lua", b"")])).path, "lua");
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

// parity: PluginPackage.APackageWithoutMainOpens
#[test]
fn a_package_without_main_opens() {
    let m = r#"{"id": "com.example.hello", "name": "Hello", "version": "1.0.0", "api": 1, "authors": ["Ana"]}"#;
    let opened = open_package(
        vec![pf("hikari-plugin.json", m.as_bytes())],
        1,
        &ContentFileChecks::default(),
    )
    .expect("opens");
    assert!(opened.manifest.main.is_empty());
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

// parity: PluginPackage.ABundledProgramForThisComputerMustBeInThePackage
#[test]
fn a_bundled_program_for_this_computer_must_be_in_the_package() {
    let missing = problem(with_programs(vec![pf("bin/other/tool", b"y")]));
    assert_eq!(missing.kind, Kind::MissingProgram);
    assert_eq!(missing.path, "bin/here/tool");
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

// parity: PluginPackage.MediaPathsMustNameAPackageFileExactly
#[test]
fn media_paths_must_name_a_package_file_exactly() {
    let missing = "names no file in the package (the case must match)";
    assert_eq!(
        media_problem(r#""icon": "icon.png""#, vec![]).detail,
        missing
    );
    let cased = media_problem(
        r#""icon": "Icon.png""#,
        vec![pf("icon.png", &png(256, 256, 0))],
    );
    assert_eq!(cased.path, "Icon.png");
    assert_eq!(cased.detail, missing);
    assert_eq!(
        media_problem(
            r#""screenshots": [{"path": "s.png", "caption": "c"}]"#,
            vec![]
        )
        .detail,
        missing
    );
    let repeated = media_problem(
        r#""screenshots": [{"path": "s.png", "caption": "a"}, {"path": "s.png", "caption": "b"}]"#,
        vec![pf("s.png", &png(1280, 720, 0))],
    );
    assert_eq!(repeated.path, "s.png");
    assert_eq!(repeated.detail, "repeats another screenshot");
}

// parity: PluginPackage.APngIconIsARealPngOf256By256AndAt256KiB
#[test]
fn a_png_icon_is_a_real_png_of_256_by_256_and_at_256_kib() {
    let mut not_png = png(256, 256, 0);
    not_png[1] = b'Q';
    assert_eq!(icon_refusal("icon.png", not_png), "isn't a PNG");

    let mut no_header = png(256, 256, 0);
    no_header[12] = b'X';
    assert_eq!(icon_refusal("icon.png", no_header), "isn't a PNG");

    let mut short_header = png(256, 256, 0);
    short_header[11] = 12;
    assert_eq!(icon_refusal("icon.png", short_header), "isn't a PNG");

    assert_eq!(
        icon_refusal("icon.png", b"\x89PNG\r\n\x1A\n".to_vec()),
        "isn't a PNG"
    );
    assert_eq!(
        icon_refusal("icon.png", jpeg(256, 256, true)),
        "isn't a PNG"
    );
    assert_eq!(
        icon_refusal("icon.png", png(128, 128, 0)),
        "is 128x128 px, not 256x256 px"
    );
    assert_eq!(
        icon_refusal("icon.png", png(256, 255, 0)),
        "is 256x255 px, not 256x256 px"
    );
    assert_eq!(
        icon_refusal("icon.png", png(256, 256, 256 * 1024 + 1)),
        "is larger than 256 KiB"
    );
}

// parity: PluginPackage.AnSvgIconIsSmallSquareUtf8AndInert
#[test]
fn an_svg_icon_is_small_square_utf8_and_inert() {
    assert_eq!(
        svg_refusal(&svg(&" ".repeat(64 * 1024), r#"viewBox="0 0 24 24""#)),
        "is larger than 64 KiB"
    );
    let mut bad_utf8 = b"<svg viewBox=\"0 0 24 24\"><text>".to_vec();
    bad_utf8.push(0xC3);
    bad_utf8.extend_from_slice(b"</text></svg>");
    assert_eq!(icon_refusal("icon.svg", bad_utf8), "isn't UTF-8");

    assert_eq!(
        svg_refusal(r#"<html viewBox="0 0 1 1"><svg/></html>"#),
        "has a root element other than <svg>"
    );
    assert_eq!(svg_refusal("just text"), "has no <svg> root element");
    for bad_vb in [
        "",
        r#"viewBox="0 0 24 12""#,
        r#"viewBox="0 0 0 0""#,
        r#"viewBox="0 0 24""#,
        r#"viewBox="0 0 24 24 24""#,
        r#"viewBox="0 0 a a""#,
        r#"viewbox="0 0 24 24""#,
    ] {
        assert_eq!(
            svg_refusal(&svg("", bad_vb)),
            "has no square viewBox on its <svg>"
        );
    }
    assert_eq!(
        svg_refusal(&svg(
            "<g><script>alert(1)</script></g>",
            r#"viewBox="0 0 24 24""#
        )),
        "holds a <script> element"
    );
    assert_eq!(
        svg_refusal(&svg("<svg:SCRIPT/>", r#"viewBox="0 0 24 24""#)),
        "holds a <script> element"
    );
    assert_eq!(
        svg_refusal(&svg(
            "<foreignObject><div/></foreignObject>",
            r#"viewBox="0 0 24 24""#
        )),
        "holds a <foreignObject> element"
    );
    assert_eq!(
        svg_refusal(&svg("", r#"viewBox="0 0 24 24" onload="x()""#)),
        "has an onload attribute"
    );
    assert_eq!(
        svg_refusal(&svg("<rect ONCLICK='x()'/>", r#"viewBox="0 0 24 24""#)),
        "has an ONCLICK attribute"
    );
    assert_eq!(
        svg_refusal(&svg(
            r#"<a href="https://example.com"/>"#,
            r#"viewBox="0 0 24 24""#
        )),
        "has an href that points outside the file"
    );
    assert_eq!(
        svg_refusal(&svg(
            r#"<image xlink:href="data:image/png;base64,AA"/>"#,
            r#"viewBox="0 0 24 24""#
        )),
        "has an xlink:href that points outside the file"
    );
    assert_eq!(
        svg_refusal(&svg(
            r#"<a href="&#106;avascript:x()"/>"#,
            r#"viewBox="0 0 24 24""#
        )),
        "has an href that points outside the file"
    );
    assert_eq!(
        svg_refusal(&svg(
            r#"<rect style="fill: url(https://example.com/a)"/>"#,
            r#"viewBox="0 0 24 24""#
        )),
        "has a url( that points outside the file"
    );
    assert_eq!(
        svg_refusal(&svg(
            r#"<style>@font-face { src: URL("f.woff") }</style>"#,
            r#"viewBox="0 0 24 24""#
        )),
        "has a url( that points outside the file"
    );
    assert_eq!(
        svg_refusal(&svg(
            r#"<rect style="fill: u&#x72;l(x.svg)"/>"#,
            r#"viewBox="0 0 24 24""#
        )),
        "has a url( that points outside the file"
    );
    assert_eq!(
        svg_refusal(&svg(r#"<rect fill="url()"/>"#, r#"viewBox="0 0 24 24""#)),
        "has a url( that points outside the file"
    );
    assert_eq!(
        svg_refusal(
            r#"<!DOCTYPE svg [<!ATTLIST svg onload CDATA "x()">]><svg viewBox="0 0 1 1"/>"#
        ),
        "declares entities or attributes in its DOCTYPE"
    );
    for broken in [
        r#"<svg viewBox="0 0 1 1""#,
        "<svg viewBox=0>",
        r#"<svg viewBox="0 0 1 1"><!-- open"#,
        r#"<svg viewBox="0 0 1 1" x>"#,
        "<>",
        r#"<svg viewBox="0 0 1 1"><![CDATA[ x"#,
    ] {
        assert_eq!(svg_refusal(broken), "isn't well-formed XML");
    }
}

// parity: PluginPackage.AScreenshotIsA16By9PngOrJpgFrom720pTo1080p
#[test]
fn a_screenshot_is_a_16_by_9_png_or_jpg_from_720p_to_1080p() {
    assert_eq!(shot_refusal("s.png", jpeg(1280, 720, true)), "isn't a PNG");
    assert_eq!(shot_refusal("s.jpg", png(1280, 720, 0)), "isn't a JPEG");
    assert_eq!(
        shot_refusal("s.jpg", jpeg(1280, 720, false)),
        "has no JPEG frame header"
    );
    assert_eq!(
        shot_refusal("s.jpg", b"\xFF\xD8\xFF".to_vec()),
        "has no JPEG frame header"
    );
    let rule = "; a screenshot is 16:9, from 1280x720 to 1920x1080 px";
    assert_eq!(
        shot_refusal("s.png", png(1279, 719, 0)),
        format!("is 1279x719 px{rule}")
    );
    assert_eq!(
        shot_refusal("s.png", png(1921, 1081, 0)),
        format!("is 1921x1081 px{rule}")
    );
    assert_eq!(
        shot_refusal("s.jpg", jpeg(2560, 1440, true)),
        format!("is 2560x1440 px{rule}")
    );
    assert_eq!(
        shot_refusal("s.png", png(1280, 800, 0)),
        format!("is 1280x800 px{rule}")
    );
    assert_eq!(
        shot_refusal("s.jpg", jpeg(1440, 1080, true)),
        format!("is 1440x1080 px{rule}")
    );
    assert_eq!(
        shot_refusal("s.png", png(1368, 768, 0)),
        format!("is 1368x768 px{rule}")
    );
    assert_eq!(
        shot_refusal("s.png", png(1280, 720, 2 * 1024 * 1024 + 1)),
        "is larger than 2 MiB"
    );
}

// parity: PluginPackage.TheIconAndScreenshotsComeToAt8MiB
#[test]
fn the_icon_and_screenshots_come_to_at_8_mib() {
    let mut entries = Vec::new();
    let mut extra = vec![pf("icon.png", &png(256, 256, 256 * 1024))];
    for i in 0..4 {
        let path = format!("s{i}.png");
        entries.push(format!(r#"{{"path": "{path}", "caption": "c"}}"#));
        let size = if i < 3 {
            2 * 1024 * 1024
        } else {
            2 * 1024 * 1024 - 256 * 1024
        };
        extra.push(pf(&path, &png(1920, 1080, size)));
    }
    let fields = format!(
        r#""icon": "icon.png", "screenshots": [{}]"#,
        entries.join(", ")
    );
    assert!(
        open_package(
            with_media(&fields, extra.clone()),
            1,
            &ContentFileChecks::default()
        )
        .is_ok()
    );
    entries.push(r#"{"path": "last.jpg", "caption": "c"}"#.to_owned());
    extra.push(pf("last.jpg", &jpeg(1280, 720, true)));
    let fields_over = format!(
        r#""icon": "icon.png", "screenshots": [{}]"#,
        entries.join(", ")
    );
    let p = media_problem(&fields_over, extra);
    assert_eq!(p.path, "last.jpg");
    assert_eq!(
        p.detail,
        "takes the icon and screenshots past 8 MiB together"
    );
}

// parity: PluginPackage.AReadmeIsUtf8AndAt128KiB
#[test]
fn a_readme_is_utf8_and_at_128_kib() {
    let p_big = media_problem(
        r#""summary": "Hi""#,
        vec![pf("README.md", &vec![b'a'; 128 * 1024 + 1])],
    );
    assert_eq!(p_big.path, "README.md");
    assert_eq!(p_big.detail, "is larger than 128 KiB");

    let p_utf8 = media_problem(r#""summary": "Hi""#, vec![pf("README.md", b"\xFF")]);
    assert_eq!(p_utf8.path, "README.md");
    assert_eq!(p_utf8.detail, "isn't UTF-8");
}

// parity: PluginPackage.AQmlPanelNeedsItsFileAndOnlyTheSupportedImports
#[test]
fn a_qml_panel_needs_its_file_and_only_the_supported_imports() {
    let manifest = r#"{"id": "com.example.hello", "name": "Hello", "version": "1.0.0", "api": 1, "tier": "unrestricted", "main": "lua/main.lua", "authors": ["Ana"], "contributes": {"panels": [{"id": "p", "title": "P", "qml": "ui/Panel.qml"}]}}"#;
    let missing = problem(vec![
        pf("hikari-plugin.json", manifest.as_bytes()),
        pf("lua/main.lua", b"return {}"),
    ]);
    assert_eq!(missing.kind, Kind::MissingPanel);
    assert_eq!(missing.path, "ui/Panel.qml");

    assert!(
        open_package(
            vec![
                pf("hikari-plugin.json", manifest.as_bytes()),
                pf("lua/main.lua", b"return {}"),
                pf(
                    "ui/Panel.qml",
                    b"import QtQuick\nimport Hikari.Plugin\nItem {}\n"
                ),
            ],
            1,
            &ContentFileChecks::default(),
        )
        .is_ok()
    );

    let refused = problem(vec![
        pf("hikari-plugin.json", manifest.as_bytes()),
        pf("lua/main.lua", b"return {}"),
        pf("ui/Panel.qml", b"import Qt.labs.platform\nItem {}\n"),
    ]);
    assert_eq!(refused.kind, Kind::QmlImport);
    assert_eq!(refused.path, "ui/Panel.qml");
    assert_eq!(refused.detail, "Qt.labs.platform");
}

// parity: PluginPackage.ContentFilesMustBeThereAndPassTheirChecks
#[test]
fn content_files_must_be_there_and_pass_their_checks() {
    let contributes = r#"{"styles": [{"id": "s", "title": "S", "path": "styles/s.sty"}]}"#;
    let missing = problem(data_package(contributes, vec![]));
    assert_eq!(missing.kind, Kind::MissingContent);
    assert_eq!(missing.path, "styles/s.sty");

    let checks = ContentFileChecks {
        style_catalogue: Some(Box::new(|b| {
            if b == b"good" {
                None
            } else {
                Some("bad style".to_owned())
            }
        })),
        ..Default::default()
    };
    let bad = open_package(
        data_package(contributes, vec![pf("styles/s.sty", b"bad")]),
        1,
        &checks,
    )
    .expect_err("refused");
    assert_eq!(bad.kind, Kind::BadContent);
    assert_eq!(bad.detail, "bad style");

    assert!(
        open_package(
            data_package(contributes, vec![pf("styles/s.sty", b"good")]),
            1,
            &checks,
        )
        .is_ok()
    );
}

// parity: PluginPackage.ADictionaryNeedsBothFilesAndEachPassesItsCheck
#[test]
fn a_dictionary_needs_both_files_and_each_passes_its_check() {
    let contributes = r#"{"dictionaries": [{"language": "fr_FR", "title": "French", "aff": "dict/fr.aff", "dic": "dict/fr.dic"}]}"#;
    let missing_dic = problem(data_package(
        contributes,
        vec![pf("dict/fr.aff", b"SET UTF-8")],
    ));
    assert_eq!(missing_dic.kind, Kind::MissingContent);
    assert_eq!(missing_dic.path, "dict/fr.dic");

    let checks = ContentFileChecks {
        dictionary_aff: Some(Box::new(|b| (b != b"ok-aff").then(|| "bad aff".to_owned()))),
        dictionary_dic: Some(Box::new(|b| (b != b"ok-dic").then(|| "bad dic".to_owned()))),
        ..Default::default()
    };
    let bad_aff = open_package(
        data_package(
            contributes,
            vec![pf("dict/fr.aff", b"no"), pf("dict/fr.dic", b"ok-dic")],
        ),
        1,
        &checks,
    )
    .expect_err("bad aff");
    assert_eq!(bad_aff.kind, Kind::BadContent);
    assert_eq!(bad_aff.path, "dict/fr.aff");

    let bad_dic = open_package(
        data_package(
            contributes,
            vec![pf("dict/fr.aff", b"ok-aff"), pf("dict/fr.dic", b"no")],
        ),
        1,
        &checks,
    )
    .expect_err("bad dic");
    assert_eq!(bad_dic.kind, Kind::BadContent);
    assert_eq!(bad_dic.path, "dict/fr.dic");
}

// parity: PluginPackage.TheImportRuleReadsQmlAndScriptsAsWritten
#[test]
fn the_import_rule_reads_qml_and_scripts_as_written() {
    assert_eq!(
        qml_import_problem(
            "ui/Panel.qml",
            "pragma ComponentBehavior: Bound\nimport QtQuick\nimport \"./sub\"\nItem {}"
        ),
        None
    );
    assert_eq!(
        qml_import_problem("ui/Panel.qml", "import \"../../escape\"\nItem {}"),
        Some("\"../../escape\"".to_owned())
    );
    assert_eq!(
        qml_import_problem("ui/helper.js", ".import QtQml 2.15 as Q\n"),
        None
    );
    assert_eq!(
        qml_import_problem("ui/helper.js", ".import Qt.labs.settings 1.0 as S\n"),
        Some("Qt.labs.settings".to_owned())
    );
    assert_eq!(
        qml_import_problem("ui/mod.mjs", "import { x } from \"../../out.mjs\";"),
        Some("\"../../out.mjs\"".to_owned())
    );
    assert_eq!(
        qml_import_problem("ui/mod.mjs", "export * from \"./local.mjs\";"),
        None
    );
}

// parity: PluginPackage.ADataOnlyPackageNeedsNoMain
#[test]
fn a_data_only_package_needs_no_main() {
    let contributes = r#"{"layouts": [{"id": "l", "title": "L", "path": "layouts/l.json"}]}"#;
    let pkg = open_package(
        data_package(contributes, vec![pf("layouts/l.json", b"{}")]),
        1,
        &ContentFileChecks::default(),
    )
    .expect("opens");
    assert!(pkg.manifest.data_only());
}

// parity: PluginPackage.AThemeMustLoadAndMatchItsType
#[test]
fn a_theme_must_load_and_match_its_type() {
    let contributes =
        r#"{"themes": [{"id": "dusk", "title": "Dusk", "type": "dark", "path": "dusk.json"}]}"#;
    let wrong_type = problem(data_package(
        contributes,
        vec![pf("dusk.json", sample_theme("light", "Ember").as_bytes())],
    ));
    assert_eq!(wrong_type.kind, Kind::BadContent);
    assert_eq!(wrong_type.path, "dusk.json");
    assert!(wrong_type.detail.contains("light theme"));

    let bad_json = problem(data_package(
        contributes,
        vec![pf("dusk.json", b"not json")],
    ));
    assert_eq!(bad_json.kind, Kind::BadContent);

    assert!(
        open_package(
            data_package(
                contributes,
                vec![pf("dusk.json", sample_theme("dark", "Ember").as_bytes())],
            ),
            1,
            &ContentFileChecks::default(),
        )
        .is_ok()
    );
}

// parity: PluginPackage.AnIconThemeCoversEveryRole
#[test]
fn an_icon_theme_covers_every_role() {
    let contributes = r#"{"iconThemes": [{"id": "crisp", "title": "Crisp", "path": "icons"}]}"#;
    let checks = ContentFileChecks {
        icon_roles: vec!["play".to_owned(), "pause".to_owned()],
        ..Default::default()
    };
    let missing = open_package(
        data_package(
            contributes,
            vec![pf("icons/play.svg", &good_interface_svg())],
        ),
        1,
        &checks,
    )
    .expect_err("missing pause");
    assert_eq!(missing.kind, Kind::MissingContent);
    assert_eq!(missing.path, "icons/pause.svg");

    assert!(
        open_package(
            data_package(
                contributes,
                vec![
                    pf("icons/play.svg", &good_interface_svg()),
                    pf("icons/pause.svg", &good_interface_svg()),
                ],
            ),
            1,
            &checks,
        )
        .is_ok()
    );
}

// parity: PluginPackage.OwnIconsMustBeThereAndFollowTheIconRules
#[test]
fn own_icons_must_be_there_and_follow_the_icon_rules() {
    let contributes = r#"{"icons": [{"id": "spark", "path": "icons/spark.svg"}]}"#;
    let missing = problem(data_package(contributes, vec![]));
    assert_eq!(missing.kind, Kind::MissingContent);
    assert_eq!(missing.path, "icons/spark.svg");

    let bad_vb = problem(data_package(
        contributes,
        vec![pf(
            "icons/spark.svg",
            svg("<path/>", r#"viewBox="0 0 24 24""#).as_bytes(),
        )],
    ));
    assert_eq!(bad_vb.kind, Kind::BadContent);
    assert_eq!(bad_vb.detail, "has no viewBox of 0 0 16 16 on its <svg>");

    assert!(
        open_package(
            data_package(
                contributes,
                vec![pf("icons/spark.svg", &good_interface_svg())]
            ),
            1,
            &ContentFileChecks::default(),
        )
        .is_ok()
    );
}

// parity: PluginPackage.InterfaceIconsDrawInCurrentColorOnly
#[test]
fn interface_icons_draw_in_current_color_only() {
    let contributes = r#"{"icons": [{"id": "spark", "path": "icons/spark.svg"}]}"#;
    let bad_fill = problem(data_package(
        contributes,
        vec![pf(
            "icons/spark.svg",
            svg(r##"<path fill="#ff0000"/>"##, r#"viewBox="0 0 16 16""#).as_bytes(),
        )],
    ));
    assert_eq!(bad_fill.kind, Kind::BadContent);
    assert!(bad_fill.detail.contains("currentColor only"));

    let bad_style = problem(data_package(
        contributes,
        vec![pf(
            "icons/spark.svg",
            svg(r#"<path style="stroke: red"/>"#, r#"viewBox="0 0 16 16""#).as_bytes(),
        )],
    ));
    assert_eq!(bad_style.kind, Kind::BadContent);
    assert!(bad_style.detail.contains("currentColor only"));

    let style_el = problem(data_package(
        contributes,
        vec![pf(
            "icons/spark.svg",
            svg("<style></style>", r#"viewBox="0 0 16 16""#).as_bytes(),
        )],
    ));
    assert_eq!(style_el.kind, Kind::BadContent);
    assert_eq!(style_el.detail, "holds a <style> element");
}

// parity: PluginPackage.AManifestTextKeyNeedsItsEnglishText
#[test]
fn a_manifest_text_key_needs_its_english_text() {
    let manifest = r#"{"id": "com.example.hello", "name": "%name%", "version": "1.0.0", "api": 1, "main": "lua/main.lua", "authors": ["Ana"], "contributes": {"commands": [{"id": "count", "title": "%count.title%"}]}}"#;
    let with_text = |english: &str| {
        let mut files = vec![
            pf("hikari-plugin.json", manifest.as_bytes()),
            pf("lua/main.lua", b"return {}"),
        ];
        if !english.is_empty() {
            files.push(pf("i18n/en.json", english.as_bytes()));
        }
        files
    };

    let none = problem(with_text(""));
    assert_eq!(none.kind, Kind::MissingText);
    assert_eq!(none.path, "hikari-plugin.json");
    assert_eq!(none.at, "/name");
    assert_eq!(none.detail, "name");

    let title = problem(with_text(r#"{"name": "Hello"}"#));
    assert_eq!(title.kind, Kind::MissingText);
    assert_eq!(title.at, "/contributes/commands/0/title");
    assert_eq!(title.detail, "count.title");

    let pkg = open_package(
        with_text(r#"{"name": "Hello", "count.title": "Count lines"}"#),
        1,
        &ContentFileChecks::default(),
    )
    .expect("opens");
    assert_eq!(pkg.manifest.name, "%name%");
}

// parity: PluginPackage.EveryI18nFileIsAJsonObjectOfStrings
#[test]
fn every_i18n_file_is_a_json_object_of_strings() {
    let manifest = r#"{"id": "com.example.hello", "name": "%name%", "version": "1.0.0", "api": 1, "main": "lua/main.lua", "authors": ["Ana"]}"#;
    let broken = problem(vec![
        pf("hikari-plugin.json", manifest.as_bytes()),
        pf("lua/main.lua", b"return {}"),
        pf("i18n/en.json", br#"{"name": "Hello"}"#),
        pf("i18n/ko_KR.json", br#"{"name": 1}"#),
    ]);
    assert_eq!(broken.kind, Kind::BadContent);
    assert_eq!(broken.path, "i18n/ko_KR.json");

    let arr = problem(vec![
        pf("hikari-plugin.json", manifest.as_bytes()),
        pf("lua/main.lua", b"return {}"),
        pf("i18n/en.json", b"[]"),
    ]);
    assert_eq!(arr.path, "i18n/en.json");
}

// parity: PluginPackage.AThemeAccentTitleKeyNeedsItsEnglishText
#[test]
fn a_theme_accent_title_key_needs_its_english_text() {
    let dusk = sample_theme("dark", "%dusk.accent%");
    let contributes =
        r#"{"themes": [{"id": "dusk", "title": "Dusk", "type": "dark", "path": "dusk.json"}]}"#;
    let missing = problem(data_package(
        contributes,
        vec![pf("dusk.json", dusk.as_bytes())],
    ));
    assert_eq!(missing.kind, Kind::MissingText);
    assert_eq!(missing.path, "dusk.json");
    assert_eq!(missing.at, "/accents/0/title");

    assert!(
        open_package(
            data_package(
                contributes,
                vec![
                    pf("dusk.json", dusk.as_bytes()),
                    pf("i18n/en.json", br#"{"dusk.accent": "Ember"}"#),
                ],
            ),
            1,
            &ContentFileChecks::default(),
        )
        .is_ok()
    );
}

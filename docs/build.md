# Stateless CMake workflow

**Accepted build contract, 2026-09-27:** pinned vcpkg manifests/overlays, CMake-managed pinned official Qt provisioning, declared development-tool prerequisites and `cmake --workflow --preset …`. [ADR 0008](adr/0008-stateless-cmake-workflow.md) records the choice from [Choose the dependency and build strategy for the stateless CMake build](https://github.com/altqx/hikari/issues/24). This selects the mechanism; installer behavior, exact locks and clean Windows/Linux reconstruction remain unproved.

## One-command entry and prerequisites

After a fresh clone on a machine with the declared toolchain, `cmake --workflow --preset windows-x64-release` configures and builds. Use corresponding `ubuntu-x64-release` and `fedora-x64-release` workflows. Separate `*-verify` workflows add tests and packaging. Bare `cmake --preset NAME` only configures; `cmake --build --preset NAME` builds an already configured tree. The workflow spelling corrects the map's original shorthand.

The machine prerequisites are Git, a pinned compatible CMake/Ninja kit, network/disk capacity and the named compiler/SDK. In the follow-up review on 2026-09-27, altqx selected **latest MSVC**, superseding the initial MSVC2022-only prerequisite, with Windows SDK in its initialized development environment. Linux uses the selected distro's GCC and system development packages. Pin exact compiler/SDK/CMake/Ninja/Git versions for each qualified build rather than using a floating latest toolset inside a reproducibility claim. A clean-machine test starts without HikariSub/Qt/dependency caches, not without an installed development toolchain. Compiler installation and required Qt account/license authorization are explicit prerequisites, not implicit consent supplied by CMake.

The current workstation has VS2026/MSVC19.51 and official Qt6.11.2 kits at `C:/Qt/6.11.2/mingw_64` and `C:/Qt/6.11.2/msvc2022_64`. The latter was added successfully through the existing official MaintenanceTool on 2026-09-27; the tool reused its existing authorized installation and requested no new license acceptance. The [sanitized SDK observation](https://github.com/altqx/hikari/blob/4959243fefdf0737e655985e300ff9f20e12d9ac/HikariSub/prototypes/build-workflow/windows-sdk-observed.json) records package revisions and selected file hashes. The MinGW kit must not be linked by MSVC. The [C++ Grid experiment](https://github.com/altqx/hikari/blob/be0c5821c9c6baed2fe2381a3f9ad25fde89f359/HikariSub/prototypes/grid-accessibility-cpp/README.md) built, linked and ran the Qt Quick slice with MSVC19.51.36260, toolset14.51.36231 and SDK10.0.26100.0; loaded Qt DLL paths matched the MSVC kit. This is limited installed-kit compatibility evidence, not complete dependency, deployment or clean-provisioning qualification. The vendor kit directory's older MSVC name does not select Hikari's compiler version.

Use Ninja and CMake orchestration. Do not add project shell/PowerShell/Python bootstrap scripts, `.sln`/`.vcxproj` build paths or checked-in output. Dependency recipes may invoke their upstream build tools.

## Check a configured tree before pushing

From the repository root, incrementally build and test an existing configured preset in its native compiler environment.

```sh
cmake -DPRESET=ubuntu-x64-release -P tools/local-check.cmake
cmake -DPRESET=ubuntu-x64-release '-DTEST_REGEX=^(modules[.]|hikari_app_startup[.])' -P tools/local-check.cmake
```

Use the matching Fedora or Windows build/test preset on those hosts. Omit `TEST_REGEX` to run the full preset selection, including its existing filters. An explicit regex gives narrower local feedback and never replaces CI qualification. An explicitly empty regex fails.

The command builds through `cmake --build --preset`, validates CTest discovery, then runs the same preset and regex through `ctest --preset`. Build, discovery, empty or unresolved selection, and test failures stop the check. It does not configure a missing tree or acquire a toolchain. Prepare the tree with the documented workflow first. A native build can still trigger CMake regeneration when configuration inputs change.

### Opt in to the pre-push hook

The tracked [pre-push hook](../.githooks/pre-push) refuses pushes without an explicit preset. Choose the preset in local Git config or set `HIKARI_LOCAL_CHECK_PRESET` in the push environment. The environment variable takes precedence. Set `HIKARI_LOCAL_CHECK_TEST_REGEX` only for focused feedback.

```sh
git config --local hikari.localCheckPreset ubuntu-x64-release
git config --show-origin --get core.hooksPath
git rev-parse --git-path hooks/pre-push
```

Inspect your active hook directory before installing. If you already use a hook manager or a pre-push hook, add this call to it and preserve its existing checks and stdin handling.

```sh
sh "$(git rev-parse --show-toplevel)/.githooks/pre-push" "$@" || exit $?
```

If you have no existing hooks or hook manager, opt in with `git config --local core.hooksPath .githooks`. Do not replace an existing `core.hooksPath` value blindly. On Unix, the tracked hook is executable. Git for Windows runs it through `sh`; CMake, CTest, Ninja, and the native compiler must be available in the push environment.

For an intentional one-push bypass, set `HIKARI_SKIP_LOCAL_CHECK=1` in that push's environment. The hook prints a warning. This bypass does not affect CI requirements. No hook is enabled by cloning or running the local check.

Run the runner and hook regression fixtures without the Hikari SDK or dependencies.

```sh
cmake -DWORK=out/local-check-tests -P tests/tools/local_check_tests.cmake
```

## Dependency ownership and provisioning

Use vcpkg manifest mode with repository-owned overlay ports/triplets and a separate pinned official Qt SDK. Pin the vcpkg Git revision, compatible executable/digest, registry baseline, package versions/features, overlays and compiler/runtime inputs. Assign one owner per dependency; do not silently fall back to system libraries or a second Qt. A registry baseline alone does not pin all machine inputs or promise bit-identical binaries.

The root CMake configuration must run its idempotent provisioning include before the first `project()` call. It validates prerequisites, loads the committed artifact lock, fetches the exact vcpkg checkout and verifies the compatible official executable. Only then set the toolchain path and triplets/manifest settings and call `project()`. A preset must not reference a downloaded toolchain that does not yet exist. Supplying the executable avoids relying on automatic vcpkg bootstrap scripts; failed verification must stop explicitly. Reconfiguration/compiler probes reuse verified state.

CMake likewise downloads a digest-pinned official Qt installer and invokes its documented CLI into an ignored SDK directory. Lock exact Qt package IDs, patch version, architecture, module/host-tool set and repository/package archive identities; pinning only the installer or a mutable package alias is insufficient. Start with Qt 6.11.2 and follow the accepted [platform policy](platform-policy.md). Include Quick/QML and Linguist tooling; exclude Qt from vcpkg's graph and audit overlapping transitive libraries.

Before qualifying this path, verify public SDK availability, unattended account/license requirements and permitted immutable artifact retention. Credentials stay outside source and logs. Missing artifacts/entitlement or changed archive hashes fail explicitly instead of selecting another kit. No paid Qt entitlement is assumed.

## Forks, outputs and CI

Use the existing [patch ledger](../Thirdparty/PATCHES.md) as provenance input, not as a production recipe. FFMS2 starts from `45d5f72100d88c52acdd54bfedcc0315a44c735d`; its additional API implementation outside the fork also needs a pinned source identity. Build private headers and linked library from matching sources; avoid the old fork-header/distro-library ABI mismatch. Pin overlay patches and archive hashes. HikariSub does not build or ship xy-VSFilter (user decision 2026-10-14, [W2-no-xy-vsfilter](compatibility-decisions.md)); the only CSRI renderer it ships is VSFilterMod on Windows, a prebuilt release pinned by URL and SHA-256 in `cmake/HikariVsfilterMod.cmake`, staged into the Windows payload and never part of the default cross-platform graph.

Commit manifests/locks, overlays and shared presets. Ignore machine-specific `CMakeUserPresets.json` and separate generated `out/build/<preset>`, SDK, download and binary-package directories. Generated state must be reconstructible. Native debug/release presets cover Windows x64, Ubuntu and Fedora; arm64 needs separate qualification.

CI uses the same workflows in pinned build environments, with native runtime/deployment jobs for the claimed Windows 10/11 and Linux versions. **Linux validation runs in GitHub Actions for now**, as selected by altqx on 2026-09-27; a local WSL/container runner is not a prerequisite to that work. Record exact runner image, distro, toolchain and package identities. A mutable hosted-runner label alone is not an immutable environment or proof of Fedora/native-desktop coverage. Windows 10 gates remain until explicit retirement. Keep download caches separate from ABI-keyed package caches; untrusted fork jobs cannot publish trusted caches. Schedule empty-cache reconstruction and missing/corrupt-artifact cases.

## Remaining proof

Prove a complete Windows/Linux FFMS2 + libass + Qt slice using the declared prerequisites, actual installer path and exact artifact locks. Observe cold/warm reconstruction, ABI/linkage, deployment and failure diagnostics. If an assumed provisioning mechanism fails, reopen it explicitly rather than weakening the contract. No configure/build, license acceptance, installation or clean-machine pass is claimed by this decision.

Sources and alternatives: [reviewed proposal](proposals/stateless-build.md), [CMake workflow presets](https://cmake.org/cmake/help/latest/manual/cmake-presets.7.html), [vcpkg CMake integration](https://learn.microsoft.com/en-us/vcpkg/users/buildsystems/cmake-integration), [Qt installer CLI](https://doc.qt.io/qtinstallerframework/ifw-use-cases-cli.html).

## First Linux CI preflight

The [first GitHub Actions run](https://github.com/altqx/hikari/actions/runs/36299849291) completed on Ubuntu26.04.1/image20260920.143.1. The [retained report](https://github.com/altqx/hikari/blob/3df736df3f44afeb64dc731f75972a739027504b/HikariSub/prototypes/build-workflow/linux-ci/ci-run-notes.md) records GCC15.2, glibc2.43, CMake4.4.3 and Ninja1.13.2, and verifies the pinned public Qt metadata and nine publisher checksum declarations. The workflow used `project(... LANGUAGES NONE)` and a report target; no dependency was installed or built. It establishes a working CI execution route and host observations, not immutable environment or Windows/Linux build qualification.

NASM and Meson were absent from PATH. The report distinguishes absent commands from package-query/version-flag limitations. Official Qt CI authentication/terms scope, complete installer-consumed artifact enforcement, the owned FFMS2 graph and cold/warm/deployment/failure-case evidence remain required. No workstation credentials were exported.

## Linux source-build observation

[Run 36302050812](https://github.com/altqx/hikari/actions/runs/36302050812) subsequently compiled the owned FFMS2 plus pinned FFmpeg/zlib graph and passed its three-frame/private-metadata CTest on Ubuntu 26.04.1/GCC 15.2. The [retained report](https://github.com/altqx/hikari/blob/8e93cc24d3a72befb55e439664ba7da68a69c94a/HikariSub/prototypes/build-workflow/ffms2-overlay/linux-ci/ci-run-notes.md) pins the run source, resolved features/host tools, archive/recipe hashes and actual observations. All 18 captured recipe digests matched the run's Git blobs; 22 retained text files have byte-level publication checks.

The top-level manifest explicitly disables FFmpeg default features, correcting an actual resolver finding that a transitive request alone did not suppress avdevice/avfilter. This source slice establishes matching fork/private headers and library, metadata lookup and exact pixels for a small synthetic random-order frame test. It does not establish the full Qt/libass provisioner, standalone FFMS-only static closure, audio behavior, full media corpus, deployment, other platforms or cold/warm/offline failure qualification. The FFmpeg version remains a compatibility candidate rather than a shipping-maintenance pin.

## Windows source-build observation and Qt acquisition follow-up

The [Windows report](https://github.com/altqx/hikari/blob/1ee21bbd5e3aed25ebb44aa9ba1fb46f7ccf277e/HikariSub/prototypes/build-workflow/ffms2-overlay/evidence/windows-20260927/README.md) records successful MSVC source builds and both the three-frame/private-metadata specimen and an independent consumer linking only `HikariFFMS2::ffms2`. That consumer decoded the authored first frame with the expected pixel, qualifying the exercised Windows static target closure. All 20 canonical input hashes match the unchanged lock, and a non-line-ending corruption specimen still fails without rewriting its bad input. Root checked all 33 retained evidence files against published Git bytes.

The original deep-root workflow failed in a compiler probe. Success used documented short-directory overrides with separate configure/build/CTest commands; it is not a bare `windows-overlay` or full one-command provisioning pass. Git's Windows archive line endings required an exact-digest-guarded LF restoration in the port; source content/API behavior and lock digests did not change. Both earlier failure evidence and sampled resource bounds are retained. Actual audio, wider private APIs/media corpus, deployment and reconstruction remain unproved.

The [official Qt metadata/script audit](https://github.com/altqx/hikari/blob/6e2dcb7e82fd8bc37acd836e5b508703cb3f6325/docs/research/qt-provisioning-followup.md) inspected 27 hash-verified metadata archives without running scripts/installers or acquiring SDK payloads. Base documentation/example dependencies persist in the inspected scripts; the current `qt.tools.qtcreator` ID supplies SDKTool, with full Creator GUI separate. A frozen official repository snapshot consumed by the official installer is the candidate for complete content locking. Exact runtime-resolved closure, support scripts/conditional components, controller behavior, authorization and bounded acquisition still need a concrete execution plan and proof; the minimal-module preflight cannot stand in for them.

## Official Qt provisioning proved on Linux (2026-09-29)

With the owner's secret and license authorization, [run 36577045109](https://github.com/altqx/hikari/actions/runs/36577045109) ran the [frozen repository experiment](https://github.com/altqx/hikari/blob/f9e0cb999831b7b174631d4d29f5c282c86ef8c5/HikariSub/prototypes/build-workflow/qt-frozen/README.md) on Ubuntu 26.04. Its [evidence](https://github.com/altqx/hikari/blob/f9e0cb999831b7b174631d4d29f5c282c86ef8c5/HikariSub/prototypes/build-workflow/qt-frozen/evidence/run-36577045109/README.md) shows:

- A CMake stage before `project()` acquired a script-resolved lock of 125 objects, verified them and rejected a corrupted one. A warm re-run refetched only that object.
- Official installer 4.11.0 installed Qt 6.11.2 from the loopback mirror, reading exactly the locked objects and nothing outside them.
- A credential-free Quick/Multimedia/ShaderTools/Linguist consumer built and passed offscreen and Xvfb/OpenGL render tests.

The token reached only the install step. The earlier run showed that the installer skips virtual package IDs yet exits 0, so a closure check against the lock is mandatory.

altqx closed [Prove pinned CMake workflow provisioning on Windows and Linux](https://github.com/altqx/hikari/issues/48) on this basis. The mechanism is viable. These obligations transfer by name to the B1/B2 build cards as required evidence, not passes:

- **B48-win-qt:** the same frozen run for `win64_msvc2022_64` with latest MSVC.
- **B48-libass:** an owned libass/fontconfig/harfbuzz recipe on both platforms.
- **B48-combined:** one Qt + FFMS2 + libass slice per platform.
- **B48-workflow:** a one-command user entry, with the installer still isolated from later build processes.
- **B48-winpath:** the Windows deep-path compiler probe without manual short-directory overrides.
- **B48-fedora:** a Fedora host.
- **B48-offline:** offline prefetch and cold reconstruction on a clean non-CI machine.
- **B48-deploy:** deployment.

A failure in any of them reopens the build decision rather than substituting another Qt source.

## Production build inputs (B1, 2026-09-29)

[B1](https://github.com/altqx/hikari/issues/67) promoted the proven slices into the `qt` root. Linux is first; Windows follows on a Windows host (B2-W).

- **Entry:** `cmake --workflow --preset ubuntu-x64-release` (or `-verify` to add tests, `fedora-x64-*` on Fedora). The root `CMakeLists.txt` includes `cmake/provision/Provision.cmake` before `project()`. That include checks the declared host tools, then verifies or acquires the Qt mirror, installs Qt from it, provisions the pinned vcpkg checkout and tool, and sets the toolchain.
- **Locks:** [`cmake/locks/qt-linux.lock.json`](../cmake/locks/qt-linux.lock.json) (the lock proven in CI) and [`cmake/locks/vcpkg.lock.json`](../cmake/locks/vcpkg.lock.json). `tools/qt-lock/make-lock.py` regenerates Qt locks. [`cmake/locks/qt-windows.lock.json`](../cmake/locks/qt-windows.lock.json) (B2-W) locks `win64_msvc2022_64` with the same add-ons. The current numbers and releases are in [Qt 6.12.1](#qt-6121-2026-12-05).
- **Dependencies:** the root [`vcpkg.json`](../vcpkg.json) pins FFmpeg 7.1.2#5 (avcodec, avformat, swresample, swscale, dav1d for AV1 and zlib for compressed Matroska tracks), the owned `ports/libass` (the altqx/libass fork, see [libass fork](#libass-fork)) and the owned `ports/hikari-ffms2`, with release-only static `triplets/`. Qt never enters the vcpkg graph. `cmake/HikariDependencies.cmake` fails if `Qt6_DIR` is outside the provisioned prefix, and links libass through static pkg-config, only from the vcpkg installation and only when `ass.h` has the fork's feature macros.
- **SDK state:** `out/sdk` holds the Qt mirror, the Qt installation (stamped with the lock digest), the metadata cache and the vcpkg checkout. It is shared by presets, ignored, and reconstructible. A Qt installation from a different lock stops the configure instead of being reused.
- **Authentication:** with `QT_INSTALLER_JWT_TOKEN` set, the installer runs under a private HOME (on Windows also a private `APPDATA` and `LOCALAPPDATA`, where it keeps its account file) that is deleted afterwards. Without it, the installer uses the developer's existing Qt Account login. The owner authorized local and CI installs under the locked license set on 2026-09-29.
- **Isolation in CI:** `cmake --workflow --preset provision` is the only step given the secret. The credential-free `*-verify` workflow then reuses the stamped installation.
- **Linux host tools** (checked up front): git, ninja, a C/C++ compiler, LLD (`ld.lld`, the linker for our own targets; `-DCMAKE_LINKER_TYPE=BFD` switches back to GNU ld), make, pkg-config, autoconf, autoconf-archive, automake, libtool, nasm, python3, curl, tar, zip and unzip, plus the ALSA development files (PortAudio's host API links the system ALSA library) and the PulseAudio client library `libpulse.so.0` and, since Qt 6.12.1, VA-API's `libva.so.2` and `libva-drm.so.2`, which the official Qt Multimedia build links. At run time its FFmpeg plugin also loads X11, Xrandr, Xext, libdrm, bzip2 and zlib; both Linux workflows install them.

Failure behavior exercised locally: a corrupted or stray Qt mirror object and a vcpkg checkout at another commit each stop the configure with the path named; a tampered vcpkg tool is replaced by the verified download. The wx Linux root build moved to `cmake/linux-compat/LegacyWxLinux.CMakeLists.txt` as reference.

## Retained Qt repository metadata (2026-10-02)

Qt republishes and deletes its online-repository metadata. On 2026-09-28 `all_os/default_install` was republished and its previous metadata archive removed, so clean builds could no longer reproduce the Sept 29 lock (B2-U/F runs failed at acquisition with a SHA-256 mismatch, as designed). altqx chose to keep our own copy of the pinned metadata:

- The 9 `Updates.xml` indexes and 9 metadata archives (about 300 KB, including Qt's license texts and installer scripts) are assets of the release [`qt-metadata-linux-6.11.2-20261002`](https://github.com/altqx/hikari/releases/tag/qt-metadata-linux-6.11.2-20261002), redistributed unchanged.
- The lock gives each such entry a `retained_url`, and acquisition prefers it. Versioned payload archives still come from download.qt.io. The SHA-256 check is the same either way.
- `tools/qt-lock/make-lock.py --previous <lock> --retention-base <url>` reuses verified digests by URL and length, and hashes only new or changed objects. The refresh reused 124 of 125; the selected closure and license texts are unchanged.
- Acquisition removes mirror files the lock no longer lists; verify-only mode still reports them as failures. The installed-Qt stamp now identifies installed content (requested packages and payload digests), so a metadata-only refresh keeps an existing installation.

Payload retention was left open here; the move to 6.12.0 settled it (next section).

## Qt 6.12.0 and the 6.11 rollback kit (2026-10-30)

[M0](https://github.com/altqx/hikari/issues/527) moved the build to Qt 6.12.0 LTS (owner decisions in [#531](https://github.com/altqx/hikari/issues/531)).

- **One version.** `tools/qt-lock/make-lock.py` holds the Qt version and the requested add-ons, and writes `qt_version` into each lock. `Provision.cmake` reads it into `HIKARI_QT_VERSION`, which every `find_package(Qt6 … EXACT)`, the SDK folder, the test font paths and `dependency-load` use. `CMakePresets.json`, `winix.yaml`, the native-gate and Winix scripts and `packaging/qt-deployment.json` still name it literally.
- **Locks:** both request the base package plus `qtmultimedia`, `qtshadertools`, `qtcanvaspainter`, `qthttpserver`, `qtwebsockets` and `qtnetworkauth`. Packages deploy the four new add-ons only once code uses them. Linux: 149 objects, 440 MB; Windows: 149 objects, 526 MB. 10 digests carried over from the 6.11.2 locks, and the license texts are unchanged. The installer stays 4.11.0.
- **Retained metadata:** [`qt-metadata-linux-6.12.0-20261030`](https://github.com/altqx/hikari/releases/tag/qt-metadata-linux-6.12.0-20261030) and [`qt-metadata-windows-6.12.0-20261030`](https://github.com/altqx/hikari/releases/tag/qt-metadata-windows-6.12.0-20261030), 18 files each.
- **Retained payloads ([#1361](https://github.com/altqx/hikari/issues/1361)):** Qt removed the locked sdktool 20.0.2 objects (`qt.tools.qtcreator`) from download.qt.io on 2026-11-23. They are on [`qt-payloads-linux-6.12.0-20261123`](https://github.com/altqx/hikari/releases/tag/qt-payloads-linux-6.12.0-20261123) and [`qt-payloads-windows-6.12.0-20261123`](https://github.com/altqx/hikari/releases/tag/qt-payloads-windows-6.12.0-20261123), 2 files each, and their lock entries carry a `retained_url`. Retain any other object Qt removes the same way.
- **Rollback kit (owner decision 2):** the 6.11.2 payloads are retained as well. [`qt-payloads-linux-6.11.2-20261030`](https://github.com/altqx/hikari/releases/tag/qt-payloads-linux-6.11.2-20261030) and [`qt-payloads-windows-6.11.2-20261030`](https://github.com/altqx/hikari/releases/tag/qt-payloads-windows-6.11.2-20261030) hold every payload archive and SHA-1 sidecar of the 6.11.2 locks (116 files each). `cmake/locks/rollback/qt-<platform>-6.11.2.lock.json` is the 6.11.2 lock with a `retained_url` on every object, so the kit no longer depends on download.qt.io. The 6.11.2 metadata releases stay.
- **To roll back:** revert M0, then copy `cmake/locks/rollback/qt-<platform>-6.11.2.lock.json` from M0's merge over `cmake/locks/qt-<platform>.lock.json`. An existing 6.11.2 installation keeps its stamp, because the requested packages and payload digests are the same.
- **Shared SDKs:** acquisition prunes mirror files its lock does not list. A 6.11 tree and a 6.12 tree that share one `out/sdk` therefore refetch each other's mirror on every configure; give them separate SDK folders (`-DHIKARI_SDK_DIR`).

## Qt 6.12.1 (2026-12-05)

[#1674](https://github.com/altqx/hikari/issues/1674) moved the build to the Qt 6.12.1 patch release (owner Q1098). It fixes QTBUG-151670, the 6.12.0 render-thread crash on updated rich text ([#1260](https://github.com/altqx/hikari/issues/1260)), so the scene-graph thresholds #1265 set are gone.

- **Locks:** regenerated with `make-lock.py --previous`. The requested packages, the selected closure, the license texts and the installer are unchanged. Linux: 149 objects, 442 MB. Windows: 147 objects, 528 MB; Qt 6.12.1 no longer ships `d3dcompiler_47-x64.7z` in `win64_msvc2022_64`. `windeployqt` still deploys `d3dcompiler_47.dll`, taken from the Windows SDK, so the Windows payload keeps the same 1766 files.
- **sdktool** is 21.0.0 in both locks and still on download.qt.io, so no payload is retained yet.
- **Retained metadata:** [`qt-metadata-linux-6.12.1-20261205`](https://github.com/altqx/hikari/releases/tag/qt-metadata-linux-6.12.1-20261205) and [`qt-metadata-windows-6.12.1-20261205`](https://github.com/altqx/hikari/releases/tag/qt-metadata-windows-6.12.1-20261205), 18 files each.
- **Crash symbols:** `tools/crash/qt-symbols.lock.json` names the 6.12.1 debug archives, each checked against Qt's SHA-1 sidecar.
- **Shared SDKs:** a 6.12.1 tree uses its own SDK folder (`hikari-sdk-6121` on the development hosts), as the 6.11/6.12 split did.

## QML hot reload (M1, 2026-10-30)

A development-only Linux preset reloads QML from the source tree while the app runs ([#528](https://github.com/altqx/hikari/issues/528)).

- **Configure and build:** `cmake --preset linux-x64-hot-reload`, then `cmake --build --preset linux-x64-hot-reload`. The preset turns on `HIKARI_QML_HOT_RELOAD`, which defines `QT_QML_DEBUG` in the composition root and adds the `hikarisub_qmlpreview` target. It builds no tests.
- **Never shipped:** the QML debugger accepts connections from anything that can reach its socket. `modules.qml-debug` fails when a test or workflow preset, a file under `.github/`, `packaging/` or `cmake/`, or a preset inheriting the hot-reload one turns QML debugging on.
- **Run:** `cmake --build --preset linux-x64-hot-reload --target hikarisub_qmlpreview` starts `qmlpreview --interactive` with the `Hikari.Ui` and style resources, and qmlpreview starts `hikarisub`. Saving a `.qml` file under `src/ui` patches the running app (the log says `Inplace updates configuration: enabled`). Type `quit` to stop.
- **Without a desktop:** run it inside a private X server, such as `xvfb-run -a cmake --build …` (or the `vx11` wrapper on the development host), and use a throwaway `HOME` and `XDG_*_HOME` so the session's settings stay out of your own.
- **Limits:** binding and function edits patch in place; a structural edit rebuilds its component and loses objects made inside it with `createObject` (dialogs) or by KDDockWidgets (the dock layout). When a diff cannot apply, qmlpreview restarts the app and replays input. C++ changes still need a rebuild.

## Windows builds (B2-W, 2026-10-02)

- **CI:** `.github/workflows/windows.yml` has three standard GitHub-hosted `windows-2025` jobs, each with a fresh checkout, the newest Visual Studio's x64 developer environment and host prerequisites. The first runs used Visual Studio 18 and MSVC 14.51. A push to main starts `windows.yml`, `linux.yml` and `fedora.yml` only when a changed file matches their `paths`. `modules.workflow-paths` fails when one of those lists misses a folder that registers tests, a file that a test's CMakeLists.txt names, or a module the root CMakeLists.txt includes. It can't see files that Python or C++ tests open on their own, so `tools/**` and `tests/**` are listed whole.
- **SDK producer:** `windows-sdk` provisions an empty `out/sdk`, with the Qt secret scoped only to the provision step. It rejects credential leftovers and publishes the original SDK, including the hidden Qt stamp and vcpkg Git metadata, as `windows-sdk-<run_id>` before either consumer can corrupt a copy. It does not build or test the application.
- **Verification consumers:** `windows` keeps the empty-cache check name and owns corruption rejection, credential-free repair and the complete `cmake --workflow --preset windows-x64-verify` pass with `HIKARI_TEST_NETWORK=1`. `windows-warm` runs the same complete workflow with no secret and without that network-test setting. Each job downloads and extracts its own SDK copy into its own `out/` tree, including its own `out/evidence/`. Both depend only on `windows-sdk`, so they can run concurrently after production. A consumer failure does not cancel its sibling. Qualification requires the producer and both consumers to succeed; any failed, cancelled or skipped job leaves it incomplete.
- **Reruns:** the SDK artifact expires after one day. While it exists, rerun `windows` or `windows-warm` independently to reuse the original SDK across attempts. A missing artifact fails the consumer without a provisioning fallback. After expiry or deletion, rerun `windows-sdk` to reconstruct and replace the artifact, then run both verification consumers against that replacement. Rerunning all jobs also reconstructs and verifies both copies. Producer success alone does not qualify the run.
- **Evidence:** sanitized artifacts are separate for each attempt. `windows-sdk-provision-<run_id>-<run_attempt>` holds production evidence, `windows-<run_id>-<run_attempt>` holds corruption, repair and cold verification evidence, and `windows-warm-<run_id>-<run_attempt>` holds warm verification evidence. Each is retained for 14 days, separately from the one-day SDK artifact.
- **Windows specifics found by the first runs:** the vcpkg partial clone's on-demand fetch of an override's port tree is now prefetched with retries during provisioning; FFmpeg is found before Qt, because Qt's `FindFFmpeg.cmake` shadows vcpkg's `FindFFMPEG` on a case-insensitive filesystem; MSVC compiles sources as UTF-8 (`/utf-8`); and the Qt installer's private home also redirects `APPDATA`/`LOCALAPPDATA`, where it keeps its account file on Windows.
- **SDK archive:** the declared Python host tool writes a compressed PAX archive directly, without an uncompressed temporary copy or native `tar`. Creation rejects entries that resolve outside `out/sdk`. Extraction uses Python's `data` filter, which permits relative internal links and rejects external links and special files. It reads through the gzip trailer so checksum failures reject the handoff. The archive step logs the Python version and compressed byte count.
- **Host tools:** git, ninja, cl and Python 3.12 or later, checked up front. vcpkg downloads its own CMake, 7-Zip and MSYS2 tools.
- **Local Windows VM:** [`winix.yaml`](../winix.yaml) runs the same presets through Winix (`provision`, `build`, `test`, `backends`). `tools/winix/msvc.ps1` loads the developer environment and falls back to Visual Studio's bundled Git. `out/` stays in the VM. Qt provisioning there uses a Qt Account login made once inside the VM; the CI secret is never copied into it. Winix sync never copies a folder named `bin` or `obj`, so no tracked file sits in one (`modules.winix-sync-names`).
- **vcpkg binary cache:** `out/sdk/vcpkg-archives`, on every platform, so one directory makes a run warm.
- **vcpkg source downloads** go through [`cmake/provision/AssetSources.cmake`](../cmake/provision/AssetSources.cmake), on every platform ([#1354](https://github.com/altqx/hikari/issues/1354)). It tries the port's own URL first; for gnu.org it then tries mirrors of the GNU tree. Last comes our copy on the [`vcpkg-assets`](https://github.com/altqx/hikari/releases/tag/vcpkg-assets) pre-release, an asset named by the file's SHA512. Every candidate is checked against the SHA512 vcpkg expects, so a mirror can't change what is built. The release holds only sources whose host has failed CI: so far `soundtouch-soundtouch-2.4.1.tar.gz` (Codeberg). The update checker and the AUR job skip it, since `vcpkg-assets` is not a version tag.
  - **Adding a source** when its host fails: take the file from a vcpkg `downloads` folder that has it, and check it against the port's `SHA512`. Then run `cmake/provision/fill-asset-mirror.sh <file>...` with a `gh` login that can upload to the release. The script skips files the release already holds.

## Phase 3 native inputs (B4, 2026-10-03)

- **PortAudio** comes from the owned overlay `ports/portaudio`: upstream vcpkg's revision `147dd722…` and patches, without the jack2 dependency, with the host APIs pinned. Linux gets ALSA only (PipeWire and PulseAudio desktops reach it through their ALSA plugins); Windows gets WASAPI and DirectSound (the legacy app used DirectSound). JACK, ASIO, WDM-KS, MME and PulseAudio are off. `dependency-load` fails if the runtime host API set differs. Target: `Hikari::portaudio`.
- **SoundTouch** (KA2-slowed-playback, #277) comes from vcpkg's `soundtouch` port at the baseline: 2.4.1, LGPL-2.1-or-later (`COPYING.TXT` installed as the port's copyright), static, float samples, without the `soundstretch` tool or the DLL wrapper. HikariSub is GPL-3.0-or-later and ships its whole source, which LGPL-2.1 §3 allows for a statically linked copy. It is used on the audio box's fill thread only, never in the output callback. Target: `Hikari::soundtouch` (the backends only).
- **MeCab and UniDic** (KA4, #279, owner decision on the card) give the furigana reading suggestions. Both are GPL / LGPL / BSD at the user's choice, and HikariSub takes the **BSD** licence of each.
  - MeCab comes from the owned overlay `ports/mecab`: vcpkg's port at the baseline (the 2019-09-25 snapshot `3a07c4ee`, which vcpkg's own CI skips on every triplet), static, libmecab only, built with Ninja. On Linux it memory-maps the dictionary; the upstream port left `HAVE_MMAP` out and read `sys.dic` into the heap. On Windows every file opens through a wide path (UTF-8 to UTF-16), so a dictionary under a non-ASCII user folder loads, and a static build has neither `dllimport` nor `<windows.h>` inside `extern "C"`. Target: `Hikari::mecab` (the backends only).
  - The dictionary is UniDic 2.1.2, the files unidic-lite packages, from NINJAL's `unidic-mecab-2.1.2_bin.zip` (46 MB, SHA-512 pinned) through the overlay `ports/hikari-unidic-lite`. Only what MeCab reads at run time is installed (`sys.dic`, `matrix.bin`, `char.bin`, `unk.dic`, `dicrc`, 248 MB), with an empty `mecabrc` and the licence texts. The compiled files are the same on every platform. `HIKARI_UNIDIC_DIR` is that folder; the packages ship it as `Dictionary/unidic-lite`, and MeCab gets `-d` and `-r` for it, so a system `mecabrc` is never read.
  - The readings are UniDic's kana form (feature 17, エイエン), not its pronunciation (エーエン). IPADIC read 一人 and 二人 as counters, and full UniDic 3.1.0 is 775 MB for about the same readings on lyrics, so neither was taken (comparison on #279).
  - The runner without network needs both source archives in its `vcpkg/downloads`: `taku910-mecab-3a07c4eefaffb4e7a0690a7f4e5e0263d3ddb8a3.tar.gz` and `unidic-mecab-2.1.2_bin.zip`.
- **toml++** (CF1, #488) comes from vcpkg's `tomlplusplus` port at the baseline: 3.4.0, MIT, built as a static library by the port (`TOML_HEADER_ONLY=0` comes with the target), with no runtime dependencies. `hikari_ui` links it (`Hikari::tomlplusplus`) for the user folder's TOML files (`src/ui/toml_file.h`, `settings_files.h`); the application layer keeps to core, and its `owned_file.h` (convert once, `.old`, `.broken`) is standard C++ only. The runner without network needs `marzer-tomlplusplus-v3.4.0.tar.gz` in its `vcpkg/downloads`.
- **libsodium** (PL1, #413) comes from vcpkg's `libsodium` port at the baseline: 1.0.22, ISC, static. The port's config sets no `SODIUM_STATIC`, so `Hikari::sodium` defines it. Only `hikari_minisign` links it, for Ed25519 and BLAKE2b; Windows builds have no OpenSSL (curl uses Schannel), which is why the verifier doesn't use it. The runner without network needs `jedisct1-libsodium-1.0.22-RELEASE.tar.gz` in its `vcpkg/downloads`.
- **PCRE2** comes from vcpkg's `pcre2` port at the baseline: 10.47, BSD-3-Clause, static. `hikari_core` links the 16-bit library for legacy's regex engine on UTF-16 text. `hikari_regex` (`src/regex`, RX1 [#669](https://github.com/altqx/hikari/issues/669)) wraps the 8-bit library for UTF-8 text in Qt-free code, with an ECMAScript mode for JSON Schema `pattern`. `std::regex` is banned under `src/` and `tests/` (`modules.std-regex`); the Lua helper's `re` keeps Boost.Regex, and Qt code keeps `QRegularExpression`.
- **Abseil** (AB1, [#670](https://github.com/altqx/hikari/issues/670)) comes from the owned overlay `ports/abseil`: vcpkg's port at the baseline (20260107.1, Apache-2.0, static) built with C++23, so it and our code agree on the language standard. The overlay sets the standard rather than the triplets, because a triplet change rebuilds every port. `hikari_core` links `absl::flat_hash_map` and `absl::flat_hash_set` publicly; they replace `std::unordered_map` and `std::unordered_set` under `src/`, which `modules.std-unordered` bans. Their iteration order changes from run to run, so no output may follow it: sort first. Keys with only a `std::hash` (`QString`, `std::u8string`) hash through Abseil's `std::hash` fallback. The licence ships as `licenses/abseil/LICENSE`. The runner without network needs `abseil-abseil-cpp-20260107.1.tar.gz` in its `vcpkg/downloads`.
- **Fontconfig** (Linux only; libass's provider) comes from the owned overlay `ports/fontconfig`: vcpkg's port at the baseline, moved to 2.18.3 (MIT, static), because the baseline's 2.17.1 drops the generic-family rules a 2.18 host ships in `/etc/fonts/conf.d` (48-guessfamily, 49-sansserif) with 45 warnings on every load, and libass's fallback then differs from the host's. `meson-1.9.patch` accepts the baseline's meson 1.9 in place of 2.18's 1.11; it goes once the baseline's `vcpkg-tool-meson` reaches 1.11. The port drops vcpkg's two Windows-only patches. The runner without network needs `fontconfig-fontconfig-2.18.3.tar.gz` in its `vcpkg/downloads`.
- **Boost.Locale** (with the ICU backend) comes from the owned overlay `ports/boost-locale`: vcpkg's port at the baseline (1.92.0, BSL-1.0) plus `cmake-4.5-source-group.patch` ([#1327](https://github.com/altqx/hikari/issues/1327)). CMake 4.5 rejects a `source_group(TREE …)` file outside the tree root, and Boost.Locale passes `include/boost/locale.hpp` with the root `include/boost/locale`, so a fresh build failed to configure. The patch keeps that file out of the tree group (the next line groups it anyway) and changes nothing that is built. Drop the overlay once vcpkg's boost-locale has the fix.
- **Hardware decoding** on Linux uses FFmpeg's `nvcodec` and `vaapi` features; on Windows FFmpeg's recipe always has D3D11VA. NVIDIA's driver library is opened at run time by FFmpeg itself. For VA-API the owned overlay `ports/libva` (MIT) replaces vcpkg's static libva: it installs upstream's headers and a small loader that opens the system's `libva.so.2` on first use, so the app starts without it. The loader covers the 41 functions FFmpeg 7.1.2 calls; a newer FFmpeg that needs another one fails to link.
- **dav1d** (FFmpeg's AV1 decoder) comes from the owned overlay `ports/dav1d`: vcpkg's port at the baseline (1.5.4, BSD-2-Clause) plus `msvc-has-include-next.patch`, upstream commit `a34e0685b` ([#1341](https://github.com/altqx/hikari/issues/1341)). Newer MSVC (Visual Studio 18) rejects `__has_include_next` in an `#if` of dav1d's MSVC `stdatomic.h` compat header, so a fresh Windows build failed. The patch defines it as 0 when the compiler lacks it; other compilers never use that header. Drop the overlay once the baseline has dav1d 1.5.5 or later.
- **Boost.DynamicBitset** comes from vcpkg's `boost-dynamic-bitset` port at the baseline: 1.92.0, BSL-1.0, header-only. `hikari_core` links `Boost::dynamic_bitset` PUBLIC, because `tag_list.h`, `font_service.h` and `matroska.h` expose it. It replaces `std::vector<bool>`, which is banned under `src/` (`modules.std-vector-bool`; BL1 [#671](https://github.com/altqx/hikari/issues/671)). BSL-1.0 asks for no notice in binary copies, so the packages carry none, as for Boost.Regex and Boost.Locale.
- **LuaJIT** comes from vcpkg's port at the baseline (2026-09-08 snapshot, static, with FFI). Its link flags export the executable's symbols (`-Wl,-E`), which Lua native modules need, so `Hikari::luajit` is for the Lua helper only, never the application. `luajit-load` runs it in its own process and checks the JIT and FFI.

## Lua helper native modules (L6, 2026-10-03)

The Lua helper preloads the legacy native modules. lpeg 0.10 (`HikariSub/AutomationLPeg.c`) and luabins (`Thirdparty/luabins`) build from the unchanged legacy sources. `aegisub.__re_impl` uses Boost.Regex's `u32regex` over ICU, and `aegisub.__unicode_impl` uses Boost.Locale's ICU backend. Both come from vcpkg at the baseline: `boost-regex[icu]` and `boost-locale[icu]` 1.92 with `icu` 78.3, static, linked into the helper only (`U_STATIC_IMPLEMENTATION`). The legacy app shipped its own Boost and ICU builds, so regex and case-mapping results that depend on Unicode data versions are characterized, not assumed. `aegisub.__lfs_impl` is the legacy function set over `std::filesystem`. Its char paths use the ANSI code page on Windows, as boost::filesystem's did. Building ICU through a compiler-cache shim that renames objects fails: ICU writes `.ao` files. Configure with the real `CC`/`CXX` in that case.

**ILL's clipper2 wrapper** (AU5, [#840](https://github.com/altqx/hikari/issues/840)) builds from `Thirdparty/ILL-clipper2` (MIT, unchanged) as `libclipper2.so` / `clipper2.dll`, staged at `Include/clipper2/clipper2/`, where ILL's `requireffi "clipper2.clipper2.clipper2"` finds it. It links Clipper2 (BSL-1.0) from the owned overlay `ports/clipper2`, static, pinned at the commit ILL builds against (`866e40201476`, reported as 1.2.2), with upstream's `-Werror`/`/WX` dropped because GCC 16 warns on its headers. The notices ship as `licenses/clipper2/LICENSE` and `licenses/ill-clipper2/LICENSE`. The runner without network needs `AngusJohnson-Clipper2-866e40201476b9af9fec5ce80de16bf0b03eff7a.tar.gz` in its `vcpkg/downloads`.

## Spell checker (F3, R2-hunspell, 2026-10-04)

**Hunspell** 1.7.3 comes from vcpkg's port at the baseline (static, `HUNSPELL_STATIC`). The port ships pkg-config metadata only, so `cmake/HikariDependencies.cmake` finds it as `Hikari::hunspell`, linked privately into `hikari_backends`. The spell checker's word segmentation is legacy's Boost.Locale `boundary::word` over ICU, so `boost-locale[icu]` and `icu` (the Lua helper's packages) now also link statically into the application through `hikari_backends`; dictionary encodings are converted with ICU's converters. The application reads the user folder's `dictionaries`, then `<executable dir>/Dictionary`, and no system dictionaries. Since DK1 (#473) every package bundles the same dictionaries, pinned in `packaging/language-data.lock` by commit and SHA-256: en_US from Aegisub's dictionary repository, and pl, th_TH, ko_KR (built from spellcheck-ko's hunspell-dict-ko, GPL-3.0-or-later) and ta_IN (ThamiZha! Solthiruthi, MPL-1.1) from LibreOffice's. LibreOffice's `ta_IN.aff` declares one entry too few for its SFX D and SFX v tables, so Hunspell stopped parsing it at SFX D and lost every later suffix table; `packaging/dictionaries/ta_IN.aff` is that file with the two counts fixed and a comment saying so, pinned by its own hash (owner, 2026-10-29). `packaging/language_data.py <platform> <out-dir>` fetches them with each one's notice (`--cache` names the download folder; one that already holds them works offline). Both payload staging scripts put them in `Dictionary/` and the notices in `licenses/dictionaries/<name>/`, and stop when one is missing. With `HIKARI_BUNDLED_DICTIONARIES` naming that folder, `hikari-hunspell`'s `bundled_dictionaries` test checks a word in each and a misspelling each rejects.

## Grammar check (GR1, 2026-10-27)

**harper-ls** 3.1.0, Automattic's Harper as a language server, is upstream's release build pinned in `packaging/language-data.lock`: the archive and Harper's `LICENSE` at the tag, each by SHA-256. Linux takes the static musl build, so it needs no host library and passes the packages' glibc ceiling; Windows takes the MSVC build, whose VCRUNTIME140 the package already ships. `packaging/language_data.py` fetches them with the dictionaries, and the payload staging scripts put `harper-ls` (`harper-ls.exe`) beside the application, with `licenses/harper/LICENSE` and `licenses/harper/THIRD-PARTY.txt`, the cargo-about list of the licences of the crates built into it. The application starts it only while Settings › Spelling & grammar has an English chosen, and talks LSP to it over stdio (`hikari::backends::HarperClient`). Its rule groups (`src/core/grammar_rules.inc`) are generated from the pinned tag; `tools/harper/README.md` lists what moves with the pin. The client opens every text it checks at once; 3.1.0 is the first harper-ls that doesn't deadlock on that (Automattic/harper#4711), so the pin must not go below it.

## AI sidecar (SC1, 2026-11-02)

**Bun** 1.4.4 is pinned in `cmake/HikariBun.cmake`: upstream's baseline x86-64 archives for linux-x64 and windows-x64, and the binary in each, by SHA-256. The baseline builds run on CPUs without AVX2.

- Configure fetches the host's copy into `<build>/bun-downloads`. The cache path `HIKARI_BUN_DOWNLOADS` names another folder, and one that already holds the archives works offline.
- `cmake -DDOWNLOADS=<dir> -DPLATFORM=windows-x64 -P cmake/HikariBun.cmake` fetches the other platform's copy, which cross-builds use as the embedded runtime.

**The build.** With `HIKARI_AI_SIDECAR` on (the default), the `hikari_ai_sidecar` target builds `src/ai-sidecar` in three steps:

1. `bun ci --ignore-scripts` installs the locked packages. It is frozen, runs no lifecycle scripts and has no `trustedDependencies`. `bunfig.toml` sets `minimumReleaseAge` to 7 days for any lock change.
2. `bun tools/build.ts` builds the two parts into `<build>/src/ai-sidecar/hikari-ai/` ([ADR 0031](adr/0031-the-ai-sidecar-updates-on-its-own.md)):
   - the runtime, `hikari-ai-runtime[.exe]`: `src/runtime.ts` built with `bun build --compile --bytecode --no-compile-autoload-dotenv --no-compile-autoload-bunfig --target=bun-<platform>-baseline --compile-executable-path=<pinned bun>`;
   - the bundle, `hikari-ai.js` and `hikari-ai.js.jsc`, and each provider SDK as `hikari-ai-<sdk>.js` with its `.jsc`, which the bundle loads on first use: `bun build --target=bun --format=cjs --bytecode`, with the build id (`<version>+<commit>`), HA1's `kApiVersion`, the sidecar's version and its package versions defined in;
   - `build.json`, what the channel manifest says about the build. `--single` also builds today's single executable, for the startup check.
3. It then checks the bundle's metafile: no input from `@anthropic-ai/claude-agent-sdk`, and `NOTICES.txt` current.

Without the two `--no-compile-autoload-*` flags, a `.env` or `bunfig.toml` in the working directory would reach the binary; `test/compile.test.ts` proves both ways, and that the runtime reads neither when it runs a bundle.

**Tests and the local sidecar.**

- ctest runs `bun test` as `hikari_ai_sidecar_bun_tests` (label `ai-sidecar`).
- `-DHIKARI_AI_LOCAL_SIDECAR=ON` makes the app run that build's runtime and bundle instead of downloading one, with no update checks. Packages leave it off.
- `tools/release/build-ai-sidecar.sh <version> <out>` makes the release assets ([distribution](distribution.md#the-ai-sidecar)) and runs `tools/startup.ts`, the startup check.
- `bun tools/compat.ts --runtime <runtime> --bundle <bundle> --app <name>=<api.json>...` runs `initialize` against each app's API reference.

## Rust (#1690, 2026-12-05)

New and reworked code is Rust ([#1311](https://github.com/altqx/hikari/issues/1311), Q1070–Q1084). The workspace is `rust/`, and CMake builds it with cargo.

**The toolchain (Q1074).**
- `rust-toolchain.toml` pins stable **1.100.1**, edition 2024, with rustfmt, clippy and the x86-64 and arm64 targets for Linux and Windows. The pin moves at most once per beta.
- `rust/fuzz/rust-toolchain.toml` pins **nightly-2026-12-01**. Only `cargo fuzz` uses it.
- rustup is a host prerequisite, like the compiler. `tools/rust/install-rustup.sh` (`.ps1` on Windows) installs rustup 1.29.3 from its pinned `rustup-init` when none is there, then installs the channel, profile, components and targets that `rust-toolchain.toml` names. A rustup that is already there, such as a distro package, is used as it is. It prints rustup's folder, for PATH. The CI jobs, the floor build and Winix's `provision` task run it.
- Configure stops when rustup or the pinned toolchain is missing. It never installs one. CMake uses that toolchain's own `cargo` and `rustc`, not the rustup proxies.

**The workspace.**

| Folder | Holds | `unsafe` |
|---|---|---|
| `rust/crates/` | Logic crates, Qt-free | Forbidden: each root has `#![forbid(unsafe_code)]` |
| `rust/bridges/` | The cxx seams to C++ (`cxx-build` in `build.rs`) | Allowed, with a `// SAFETY:` comment on each block (Q780) |
| `rust/staticlibs/` | `app`, the one static library. It only re-exports bridge crates | Forbidden |

- **One Rust static library per final binary, and one in the repo** ([ADR 0038](adr/0038-new-and-reworked-code-is-rust.md)). Each static library carries its own copy of Rust's standard library, so a binary that linked two would get duplicate symbols or two copies of std. `hikari-app-rs` re-exports every bridge, and every binary with Rust links it, helpers included. The release profile has no LTO, so the archive keeps one member per codegen unit and the linker takes only what a binary references. A binary that calls no Rust gets none. `ctest -R rust.one-staticlib` fails when any other crate declares `crate-type = ["staticlib"]`, apart from the cxx-qt qualification below (`TEST_ONLY_QML_STATICLIB`), which `rust.test-only-staticlib-stays-in-tests` keeps out of every binary outside `tests/` and every binary that links `hikari-app-rs`, from a list of each binary's link closure written at configure.
- **Panics never cross into C++** (Q781). Every bridge function runs its body through `hikari_bridge_guard::guard` and returns `Result`, so a panic reaches C++ as a `rust::Error` exception. A panic outside every guard is a crash: `crash::install` sets a panic hook that writes the crash record and aborts ([crash reports](crash-reports.md)).
- **C++ includes the bridge headers** through the `hikari_rust_headers` target: `#include "<bridge crate>/src/lib.rs.h"`, plus `"rust/cxx.h"` for `rust::Error` and the other cxx types. The bridge's `build.rs` copies them to `<build>/rust/include` when `HIKARI_RUST_INCLUDE_DIR` is set. A library target whose code calls Rust links `PRIVATE hikari_rust_headers` and `PUBLIC hikari_app_rs`, so every executable built on it, the app, helpers and tests alike, gets the static library once. Executables don't name it, except a test that calls a bridge itself.
- **Corrosion** v0.6.1 is the git submodule `Thirdparty/corrosion`, pinned to its tag. Clone with `--recurse-submodules`, or run `git submodule update --init` in a checkout; configure stops and says so when it is missing. `rust/CMakeLists.txt` imports the static library crates with `--frozen`.
- **cxx-qt** (Q1071) is our fork [`altqx/cxx-qt`](https://github.com/altqx/cxx-qt), a cargo git dependency pinned by `rev` in `rust/Cargo.toml`. Its README names the upstream base: the commit that fixes cxx-qt #1508, until an upstream release has it. Its CMake functions come from the submodule `Thirdparty/cxx-qt-cmake` (tag 0.10.0). FetchContent adds both submodules from their folders, and Corrosion is declared with `OVERRIDE_FIND_PACKAGE`, so cxx-qt-cmake finds it and nothing is downloaded.
- **The cxx-qt qualification** (`rust/bridges/qt-qualification`, built only with tests): one QObject, one QML element and one list model in a QML module compiled by qmlcachegen. It is a static library of its own and only `hikari_rust_qt_qualification_tests` links it. Until Qt code moves to Rust, the app links no cxx-qt code.

**Crates come from crates.io, pinned by `rust/Cargo.lock`** (owner, 2026-12-05; this replaces Q779's vendoring). The lock names each crate's version and checksum. Configure runs `cargo fetch --locked` into `CARGO_HOME`, as provisioning downloads vcpkg's sources: offline when the crates are already there, otherwise from crates.io. Everything after configure runs `--frozen`, so a build never fetches. CI caches `~/.cargo/registry` and `~/.cargo/git`, keyed by the lock. To add or update a crate:

1. Get the coordinator's sign-off in the PR (Q792). Name the crate, its licence and why.
2. Edit the `Cargo.toml`, run `cargo update -p <crate>` (or `cargo generate-lockfile`) in `rust/`, and commit `Cargo.lock`.
3. Run the `rust` tests.

**`cargo-deny`** (`rust/deny.toml`) allows only GPL-3.0-compatible licences: MIT, Apache-2.0, BSD, ISC, Zlib and MPL-2.0, plus Unicode-3.0 for `unicode-ident` alone. It denies a second version of any crate, wildcard versions and any source but crates.io and `altqx/cxx-qt`. The second versions it skips are cxx-qt's build tooling, which is still on syn 2 while cxx is on syn 3; each skip names its version and reason.

**Tests.** ctest label `rust`:
- `rust.nextest`: `cargo nextest run` over the workspace (Q776);
- `rust.clippy`: clippy on all targets, warnings as errors;
- `rust.fmt`: `cargo fmt --check` with rustfmt's defaults;
- `rust.deny`: licences, bans and sources, offline after configure's fetch;
- `rust.unsafe-only-in-bridges`: every crate root outside `rust/bridges/` forbids unsafe code;
- `rust.qml-cache-reads-current-types`: cxx-qt #1508. It builds a copy of the qualification crate from a clean state, again with one more signal, then as before. qmlcachegen's output must follow each build's `plugin.qmltypes`;
- `RustBridge.*`: C++ calls through the cxx seam and catches a guarded panic;
- `hikari_rust_qt_qualification_tests.*`: Qt Quick Test drives the qualification's QML module: a compiled QML function calls a Rust invokable and gets its signal, and rows appended in Rust reach a ListView.

`rust.yml` builds no Qt, so it leaves out `hikari_qt_qualification`. The CTest checks above build every crate, with `QMAKE` set to the build's Qt.

**Fuzzing (Q782).** Every parser that moves to Rust gets a cargo-fuzz target in `rust/fuzz/fuzz_targets/`. `rust/fuzz` is a workspace of its own, with its own `Cargo.lock`, on the nightly that `rust/fuzz/rust-toolchain.toml` pins. The main workspace excludes it.
- ctest has one `rust.fuzz.<target>` test per target, labelled `fuzz` and not `rust`. Each runs for `HIKARI_FUZZ_SECONDS` (30 by default) through `rust/run_fuzz.cmake`. Run them with `ctest -L fuzz`.
- A test is reported as skipped on Windows, or when the nightly or cargo-fuzz is missing. To fuzz locally, run `rustup toolchain install <nightly> --profile minimal --component llvm-tools` and `cargo install cargo-fuzz --locked --version 0.13.2`.
- `rust.yml`'s fuzz job is the merge bar. It installs both, then runs every target for 60 s on pull requests and on main, and for 15 min each on the weekly run. A crashing input is kept under the scratch folder's `artifacts/<target>/`.

cargo-nextest 0.9.152 and cargo-deny 0.22.2 are upstream's release builds, pinned by SHA-256 in `cmake/HikariRust.cmake` (archive and binary). Configure fetches them into `<build>/rust-tool-downloads` (the cache path `HIKARI_RUST_TOOL_DOWNLOADS` names another, and a folder that holds them works offline). `cmake -DDOWNLOADS=<dir> -P cmake/HikariRust.cmake` fetches them on their own.

**CI.** The Ubuntu, Fedora, Windows and both package workflows install the pinned toolchain before they configure. The Rust workflow (`rust.yml`) checks `rust/` alone on Linux and with MSVC, on pull requests, on main and weekly. It also checks RustSec advisories, which needs the network.

**The Q778 gates** hold for every step that adds Rust to a shipped binary. If one fails, the work stops and goes back to the owner:
- the CI minutes of the Ubuntu, Fedora, Windows and floor jobs;
- the size of every package;
- the existing tests pass unchanged;
- no new runtime DLL: `HikariPackageWindows.cmake` already fails on an import that is neither in the payload nor a Windows library, and the Rust standard library imports only Windows libraries.

## Editor audio output tests (N6, 2026-10-03)

`audio_engine_tests` cover the callback half (`OutputEngine`) on every host: no allocation while rendering, silence when nothing is ready, underrun/suspend/stop/loss invalidation and untorn clock snapshots. `portaudio_tests` open a real PortAudio stream on the device named by `HIKARI_TEST_AUDIO_DEVICE` (a substring of the device name; a named device that is missing fails the tests), or else the host default. With no output device they skip and say so. They write silence only. The Linux CI jobs define a null ALSA PCM, `hikari_null`, in `~/.asoundrc` and select it. That covers the stream, rescan, reopen and loss paths, but its callbacks run unpaced, so its timings mean nothing. The Winix VM and GitHub's Windows runners have no audio endpoint, so WASAPI and DirectSound streams still need a host that has one.

## libass fork

Every build (Windows, Ubuntu, Fedora, the Linux floor packages and the Windows packages) links the [altqx/libass](https://github.com/altqx/libass) fork, built statically by `ports/libass` with `vcpkg_from_git` at master `a05202738829b4704f1934b247f14e71e8f4e936` (version string `0.17.5-altqx-a0520273`). The user chose to pin the master commit, not a tag (2026-10-15). The port carries no patches: the fork has what used to be this overlay's two patches (the arm64 Windows assembly with clang and the font diagnostics below). The port keeps its options explicit: no libunibreak, no Core Text, DirectWrite on Windows and Fontconfig elsewhere, and `-Dlarge-tiles=false` (the rasterizer's 16x16 tiles, upstream's default).

The fork is upstream libass (0.17.5 plus upstream's later commits) with a performance batch: the event-time index (`ass_track_events_modified`), the frame atlas (`ass_frame_pack_atlas`) and the font diagnostics. On Yoru at 1080p (34,692 frames) its render CPU was 10.8-11.3 s against 17.4-19.9 s for upstream `4a05d81`, with every frame hash identical. The [event-index contract and threading rule](backends.md) apply to any code that touches an `ASS_Track`.

The Rust build probes libass through pkg-config inside the vcpkg prefix. Both `tools/sdk/provision-vcpkg.py` and `src/libass/libass_shim.c` require `LIBASS_HAS_TRACK_EVENTS_MODIFIED`, `LIBASS_HAS_FRAME_ATLAS`, `LIBASS_HAS_FONT_DIAGNOSTICS` and `LIBASS_HAS_FRAME_DISPATCH`; the shim also requires `LIBASS_HAS_ATLAS_DIRTY_REGIONS` and `LIBASS_VERSION >= 0x01705050`. The feature checks matter because upstream can use the same version number.

`hikari-libass` registers a synchronous frame dispatcher with `ass_set_frame_dispatch`. Independent bitmap composites and vector clip masks share the overlay worker pool (up to six threads). Each job writes its own bitmap. All jobs finish before collision placement or blending. The renderer keeps font callbacks and cache updates on the calling thread and runs small batches serially. If the pool is unavailable or a dispatch fails, libass runs the batch serially.

The legacy wx reference build (`cmake/linux-compat/LegacyWxLinux.CMakeLists.txt`, `build.yml`) is the legacy app's and still links the distribution's libass; legacy's own move to the fork is separate.

### Font diagnostics (N4, 2026-10-03)

The fork's font diagnostics API (`ass_set_font_diagnostics`, `ASS_FontDiagnostics` version `ASS_FONT_DIAGNOSTICS_VERSION` 1, `LIBASS_HAS_FONT_DIAGNOSTICS`) is what the font collector uses to verify identity (F47-abi). Until 2026-10-15 it was this overlay's `hikari-font-diagnostics.patch` under `ass_hikari_*` names. The user chose plain libass-style names when it moved into the fork. Per library it reports:

- every selection, with its stage (`ASS_FONT_STAGE_REQUESTED`, `_DEFAULT_FAMILY`, `_FALLBACK` or `_DEFAULT_PATH`) and a reader for stream bytes;
- each opened face's actual index, face count and variation coordinates (with FreeType 2.9 or newer);
- glyphs libass emboldens or slants synthetically;
- characters no face covers.

Rendering is unchanged; the hooks only observe. A fork update must keep the API and pass `font_service_tests`. On Linux those tests set `FONTCONFIG_FILE` to a generated configuration that lists only the build's CC0 font fixtures and the locked Qt install's OFL fonts (Georama, Titillium Web). On Windows they use DirectWrite and the installed fonts.

## Exact maths and table order in LuaJIT (2026-12-24)

Generated Lines in a `.hss` must be the same bytes on every system ([hss.md](formats/hss.md#the-maths-library)), and the C library's `sin` or `pow` isn't.

- **`ports/hikari-cmath`** holds 17 functions of CORE-MATH (MIT) as `hk_sin`, `hk_pow` and so on. Each is built twice, with and without fused multiply-add, and the processor picks one when the program runs; both give the correctly rounded result. A processor without it uses musl's exact `fma` (MIT), which is slower. `portfile.cmake` lists our changes to the sources.
- **Compilers:** GCC or Clang on Linux. On Windows clang-cl, from Visual Studio's "C++ Clang tools" or `Program Files\LLVM`; without either, vcpkg downloads its pinned LLVM.
- **`hikari-cmath-sys`** is the Rust crate. With the `vcpkg` feature it links the port, otherwise it compiles the same files. Its test compares a million results per function with fixed fingerprints on every system.
- **`ports/luajit`** adds `hikari-exact-maths.patch`, which routes `math.*` and `^` there in the interpreter, the compiler and constant folding, and `hikari-table-order.patch`, which places string keys by their text instead of a random number for each process. A LuaJIT update must re-apply both and pass `luajit_runtime`.

## LuaJIT fusion patch (2026-10-03)

The owned LuaJIT overlay (`ports/luajit`, the vcpkg port at the 2026-09-08 snapshot) adds `hikari-xload-fusion-across-calls.patch`. On x86/x64 the stock backend fuses an FFI memory load (XLOAD) into a later instruction's operand without checking for a C call (CALLXS) in between, so the load can run after that call. `aegisub/re.moon` reads a search result and then calls `ffi.C.free` on it (`first, last = res[0], res[1]`). Once traced, the read of `res[1]` could land after the free and return glibc's tcache link word. `re.split` and `re.find` then lost matches in streaks. This was the intermittent `LuaHelper.NativePreloadsMatchTheLegacyModules` failure (about 4% of runs; 60% with the `RegexTraced` loop). The patch treats a CALLXS as a fusion conflict for XLOAD and changes nothing else; other fusion and the other backends are untouched. A LuaJIT update must re-apply it, or confirm that upstream fixed it, and pass the `RegexTraced` check.

## Docking engine (D1, 2026-10-03)

The owned overlay `ports/kddockwidgets` builds KDDockWidgets 2.5.1 (commit 674f2845, QtQuick frontend only, static) against the provisioned Qt. It carries one upstream fix that is in no release yet: KDDW main's 90e2a2c27 (2026-11-13), so a panel dragged by its tab on Wayland carries its affinities and docks ([#1661](https://github.com/altqx/hikari/issues/1661)). Its own package config finds Qt's GuiPrivate and QuickPrivate, which a static build links, and KDBindings and nlohmann_json stay private to the library (both since 2.5.1; 2.4.1's config was patched for all four). On Linux, Qt's GuiPrivate package needs the XKB development headers. So the Linux host prerequisites now include `libxkbcommon-dev` on Ubuntu and `libxkbcommon-devel` on Fedora. D3's floating panels ask a Wayland compositor for no frame through Qt's WaylandClient module and the xdg-decoration protocol (vendored in `src/ui/wayland`), which needs `wayland-scanner` and the Wayland client headers: `libwayland-dev` on Ubuntu, `wayland-devel` on Fedora.

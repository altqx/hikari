use hikari_updates::{UpdateEnvironment, UpdateInstaller};

/// The installer for this copy; on Windows it can also install NSIS updates at exit.
pub fn update_installer(running_version: String) -> UpdateInstaller {
    let installer = UpdateInstaller::new(UpdateEnvironment::current(), running_version);
    #[cfg(windows)]
    let installer = installer.with_nsis_host(Box::new(windows::ShellNsisHost));
    installer
}

#[cfg(windows)]
pub use windows::apply_from_command_line;

/// Asks a running `/UPDATE` setup to start HikariSub when it finishes; `true` means this launch should exit.
#[cfg(windows)]
pub fn yield_to_running_setup() -> bool {
    use hikari_package_info::{PackageKind, detect_current_package_kind};
    let nsis = matches!(
        detect_current_package_kind().kind,
        PackageKind::NsisUser | PackageKind::NsisMachine
    );
    if !nsis || !hikari_os_hooks::setup_running() {
        return false;
    }
    hikari_os_hooks::ask_start_after_setup();
    true
}

#[cfg(windows)]
mod windows {
    use std::cell::RefCell;
    use std::env;
    use std::path::Path;
    use std::process::ExitCode;

    use hikari_os_hooks::ShellRun;
    use hikari_os_hooks::single_instance_host::current_process_is_elevated;
    use hikari_package_info::{PackageKind, detect_current_package_kind};
    use hikari_updates::{
        APPLY_BAD_ARGUMENTS, APPLY_FAILED, APPLY_UPDATE_SWITCH, ApplyEnv, HelperRun,
        MAX_SUMS_BYTES, NsisHost, apply, is_release_version, listed_sha256, parse_apply_arguments,
        quote_windows_arg, sums_url,
    };

    pub struct ShellNsisHost;

    impl NsisHost for ShellNsisHost {
        fn may_elevate(&self, install_dir: &Path) -> bool {
            current_process_is_elevated() == Some(true)
                || hikari_os_hooks::is_protected_from_user(install_dir)
        }

        fn run_helper(&mut self, program: &Path, parameters: &str, elevate: bool) -> HelperRun {
            match hikari_os_hooks::shell_run_and_wait(program, parameters, elevate) {
                ShellRun::Exited(code) => HelperRun::Exited(
                    code.and_then(|c| i32::try_from(c).ok())
                        .unwrap_or(APPLY_FAILED),
                ),
                ShellRun::Declined => HelperRun::Declined,
                ShellRun::NotStarted => HelperRun::NotStarted,
            }
        }
    }

    /// Runs `HikariSub.exe --hikari-apply-update <version> <file> <pid> <0|1>`, or `None` for any other launch.
    pub fn apply_from_command_line(installed_version: &str) -> Option<ExitCode> {
        let arguments: Vec<String> = env::args().skip(1).collect();
        if arguments.first().map(String::as_str) != Some(APPLY_UPDATE_SWITCH) {
            return None;
        }
        let code = run_apply(&arguments[1..], installed_version);
        Some(ExitCode::from(u8::try_from(code).unwrap_or(1)))
    }

    fn run_apply(arguments: &[String], installed_version: &str) -> i32 {
        let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
        let Some(request) = parse_apply_arguments(&arguments) else {
            return APPLY_BAD_ARGUMENTS;
        };
        let Some(install_dir) = env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf))
        else {
            return APPLY_FAILED;
        };
        let all_users = detect_current_package_kind().kind == PackageKind::NsisMachine;
        let staging_parent = if all_users {
            if current_process_is_elevated() != Some(true) {
                return APPLY_BAD_ARGUMENTS;
            }
            hikari_os_hooks::system_temp_folder()
        } else {
            None
        };
        let sums = RefCell::new(String::new());
        let staged = RefCell::new(None);
        let mut env = ApplyEnv {
            installed: installed_version.to_owned(),
            install_dir: install_dir.to_string_lossy().into_owned(),
            all_users,
            staging_parent,
            source_override: None,
            fetch_sums: Box::new(|version| {
                let text = fetch_sums(version)?;
                sums.borrow_mut().clone_from(&text);
                Some(text)
            }),
            stage_private_copy: Some(Box::new(|source, parent, asset| {
                let expected = listed_sha256(&sums.borrow(), asset)?;
                let copy =
                    hikari_os_hooks::stage_private_verified_copy(source, parent, asset, &expected)
                        .ok()?;
                let paths = (copy.folder.clone(), copy.file.clone());
                *staged.borrow_mut() = Some(copy);
                Some(paths)
            })),
            run: Box::new(|installer, parameters| {
                hikari_os_hooks::launch_installer(
                    installer,
                    &installer_command_line(installer, parameters),
                )
            }),
        };
        apply(&request, &mut env)
    }

    fn installer_command_line(installer: &Path, parameters: &str) -> String {
        format!(
            "{} {parameters}",
            quote_windows_arg(&installer.to_string_lossy())
        )
    }

    fn fetch_sums(version: &str) -> Option<String> {
        if !is_release_version(version) {
            return None;
        }
        let body = hikari_os_hooks::fetch_https_with_policy(
            &sums_url(version),
            &hikari_os_hooks::is_release_host_url,
            MAX_SUMS_BYTES,
        )?;
        String::from_utf8(body).ok()
    }
}

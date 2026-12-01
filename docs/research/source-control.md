# Source control: Git, pull requests and hosts in a desktop editor

Researched 2026-12-01 for [#1562](https://github.com/altqx/hikari/issues/1562), first-class Git source control in HikariSub. It covers how VS Code, Zed and T3 Code do it, the Git backends a C++ app can use, the GitHub, GitLab and Forgejo APIs and sign-in flows, diffs and merges for ASS files, and OS secret storage. It ends with the open choices. It does not make them.

Sources. Source links pin these commits. Each prefix stands for the URL after it.

- `V/` VS Code `main` at `4027af6aa` (2026-12-01): `https://github.com/microsoft/vscode/blob/4027af6aa38aa098ef5a00449f5d2420563cc2ac/`
- `P/` GitHub Pull Requests extension `main` at `d3faad298` (2026-11-30, v0.182.0): `https://github.com/microsoft/vscode-pull-request-github/blob/d3faad298539585e1cbcddda4e53aa7b7ca30e25/`
- `Z/` Zed `main` at `48293a780` (2026-12-01): `https://github.com/zed-industries/zed/blob/48293a780e93c758b15fe947a6a8e235fa6bde91/`
- `T/` T3 Code `main` at `179e6c3e5` (2026-11-30): `https://github.com/pingdotgg/t3code/blob/179e6c3e518662488f01df22ce6d9fbaf7941a40/`
- `L/` libgit2 `main` at `5d85532b2` (2026-11-29; latest release tag v1.9.7, v2.0.0-rc.1 tagged): `https://github.com/libgit2/libgit2/blob/5d85532b28db7d0dc9e8746160c69c2d83ca62be/`
- `X/` gitoxide `main` at `2ec2b38e5` (2026-11-30): `https://github.com/GitoxideLabs/gitoxide/blob/2ec2b38e55a8d3b9a422616c80ad5b550139d9e5/`
- `F/` Forgejo `forgejo` branch at `914e917bb` (2026-12-01): `https://codeberg.org/forgejo/forgejo/src/commit/914e917bbb5f79089dae538fd8d0130748ed9d8d/`
- Vendor docs (git-scm.com, docs.github.com, docs.gitlab.com, forgejo.org, docs.gitea.com, docs.codeberg.org, code.visualstudio.com, electronjs.org, Microsoft Learn, Apple Developer, freedesktop.org, jetbrains.com, sublimemerge.com) were fetched on 2026-12-01.

No binaries from the clones were run.

---

## 0. Summary

- **Every editor surveyed runs the `git` CLI for real work.** VS Code, Zed, T3 Code, GitHub Desktop (through dugite) and JetBrains IDEs all shell out to `git`. Zed at this commit has no `git2` or `gix` dependency at all. Nobody surveyed ships libgit2 or gitoxide as the main engine for status, staging, commit and push.
- **The SCM model is the same everywhere.** There are groups of changed files (staged, unstaged, conflicts), a commit message box, per-hunk staging, gutter marks against HEAD or the index, inline blame, a branch picker, stash and history. VS Code exposes this as a public API (`scm.createSourceControl`). Zed builds it in and gives extensions no git hooks.
- **Pull requests split three ways.** VS Code puts them in a separate GitHub-only extension that uses the GitHub GraphQL and REST APIs. Zed has no PR features beyond a "Create Pull Request" link that opens the host's compare page in a browser. T3 Code has full PR support for many hosts behind one provider interface: list, create, review, comment, checks, logs and rerun.
- **Sign-in differs by host.** GitHub supports both the device flow (RFC 8628) and browser authorization-code with PKCE. GitLab supports both; its device grant has been GA since 17.9. **Forgejo and Gitea do not support the device grant.** Forgejo's token endpoint accepts only `authorization_code` and `refresh_token`. They support PKCE for public clients with any-port loopback redirects. Forgejo OAuth tokens have no scopes, so they act with the user's full rights.
- **Self-hosted base URLs:** GitHub Enterprise Server uses `https://HOST/api/v3`, GitLab `https://HOST/api/v4`, Forgejo `https://HOST/api/v1`. Zed detects self-hosted instances only when the hostname contains `gitlab`, `forgejo` or similar, and otherwise asks for a setting. T3 Code asks the user or the host's CLI.
- **Secrets go to the OS store.** VS Code encrypts secrets with Electron `safeStorage`, whose key lives in the macOS Keychain, Windows DPAPI or Linux libsecret/KWallet. A C++/Qt app can use QtKeychain (Modified BSD, active, 0.18.0 released 2026-11-10). It has no plaintext fallback unless asked.
- **ASS is line-record text, which suits git's hooks.** A `.gitattributes` `diff=` driver can set the hunk header (`xfuncname`) and word regex. A `merge=` driver can merge Dialogue lines with ASS rules. Both drivers are defined in git config, not in the repository, so they do not travel with a clone.

---

## 1. VS Code

### 1.1 The SCM API (what any extension can build on)

- `scm.createSourceControl(id, label, rootUri?)` returns a `SourceControl` (`V/src/vscode-dts/vscode.d.ts#L16924-L16942`).
- A `SourceControl` has these members (`vscode.d.ts#L16850-L16920`):
  - `inputBox`: the commit message box, with `value`, `placeholder`, `enabled` and `visible` (`#L16660-L16682`);
  - `count`: the badge number;
  - `quickDiffProvider`;
  - `commitTemplate`;
  - `acceptInputCommand`: runs on Ctrl/Cmd+Enter;
  - `statusBarCommands`: "These commands will be displayed in the editor's status bar" (`#L16908`);
  - `createResourceGroup(id, label)`.
- A `SourceControlResourceGroup` has `label`, `hideWhenEmpty`, `contextValue` and `resourceStates` (`#L16796-L16846`). Git uses groups such as Index and Working Tree, and one file can appear in both ([SCM guide](https://code.visualstudio.com/api/extension-guides/scm-provider)).
- `QuickDiffProvider.provideOriginalResource(uri)` only returns the URI of the original file. "These decorations are computed by VS Code itself. All you need to do is provide VS Code with the original contents of any given file" ([SCM guide](https://code.visualstudio.com/api/extension-guides/scm-provider); `vscode.d.ts#L16688-L16700`).
- Actions attach through menu contribution points: `scm/title`, `scm/resourceGroup/context`, `scm/resourceState/context`, `scm/resourceFolder/context`, `scm/repository`, `scm/sourceControl` and `scm/change/title` ([SCM guide](https://code.visualstudio.com/api/extension-guides/scm-provider)). The Git extension also uses `scm/history/title`, `scm/historyItem/context` and `timeline/item/context` (`V/extensions/git/package.json#L2669-L2906`).
- Several `SourceControl` instances can coexist. The guide mentions a Source Control Repositories view that lists each one ([SCM guide](https://code.visualstudio.com/api/extension-guides/scm-provider)).

### 1.2 The built-in Git extension

- **It runs the git CLI.** It spawns `git` with `cp.spawn(this.path, args, options)` (`V/extensions/git/src/git.ts#L684-L710`).
  - Status is `git status -z -uall` with `GIT_OPTIONAL_LOCKS=0` (`git.ts#L2912-L2925`). That is porcelain v1 with NUL separators: `-z` implies `--porcelain=v1` ([git-status](https://git-scm.com/docs/git-status)).
  - History is `git log --format=… -z` with `i18n.logOutputEncoding=UTF-8` (`git.ts#L1520`).
- **Minimum git version.** There is no hard minimum.
  - For git 1.x it warns "Code works best with git >= 2" (`V/extensions/git/src/main.ts#L267-L292`).
  - On Windows with 2.25/2.26 it warns "Please update to Git >= 2.27" (`main.ts#L296-L322`).
  - Features are gated on the version: `--initial-branch` needs 2.28, `--force-with-lease --force-if-includes` needs 2.30, `pull --autostash` needs 2.27 (`git.ts#L437`, `#L2613`, `#L2685`).
- **Auth prompts.** Every git child gets `GIT_ASKPASS` and `SSH_ASKPASS` (with `SSH_ASKPASS_REQUIRE=force`) pointing at small scripts. The scripts call back into VS Code over IPC (`V/extensions/git/src/askpass.ts#L37-L48`). `GIT_EDITOR` is set the same way for interactive commands (`gitEditor.ts#L30`). git asks `GIT_ASKPASS` first when no credential helper answers ([gitcredentials](https://git-scm.com/docs/gitcredentials)).
- **Staging hunks and lines.** `git.stageSelectedRanges` (`V/extensions/git/src/commands.ts#L1792`) builds the new index text in memory. It writes the text with `hash-object` and points the index at it with `git update-index --cacheinfo <mode> <hash> <path>` (`git.ts#L2078`, `#L2154`). It does not use `git apply` for this.
- **Other features.**
  - Inline blame: `git.blame.editorDecoration.enabled` and `git.blame.statusBarItem.enabled` (`package.json#L4087`, `#L4102`).
  - Stash: `createStash` in the API.
  - Timeline history: `git.timeline.*` commands.
  - A history provider: `GitHistoryProvider` (`V/extensions/git/src/repository.ts#L22`, `#L902`).
  - A 3-way merge editor: `git.mergeEditor` setting (`package.json#L4048`), with merge commands enabled `when isMergeEditor` (`#L940`).
- **API for other extensions.**
  - `vscode.extensions.getExtension('vscode.git').exports.getAPI(1)` returns an `API` with `repositories`, `init`, `openRepository`, `registerRemoteSourcePublisher`, `registerCredentialsProvider`, `registerPostCommitCommandsProvider`, `registerPushErrorHandler` and `registerBranchProtectionProvider` (`V/extensions/git/src/api/git.d.ts#L430-L477`).
  - Each `Repository` offers `createBranch`, `getBranches`, `getMergeBase`, `checkout`, `blame`, `log`, `createStash` and more (`git.d.ts#L236-L338`).
  - The PR extension consumes it this way (`P/src/gitProviders/builtinGit.ts#L37`, `#L62`).

### 1.3 GitHub Pull Requests extension and auth

- It is a separate extension, published by GitHub, v0.182.0 (`P/package.json#L47-L48`). It declares `extensionDependencies: ["vscode.github-authentication"]` (`P/package.json#L58-L59`).
- It talks to GitHub with Octokit (REST) and Apollo (GraphQL) (`P/src/github/credentials.ts#L6-L7`). CI state comes from GraphQL `statusCheckRollup`, which mixes `StatusContext` (commit statuses) and `CheckRun` (`P/src/github/queriesShared.gql#L146`, `#L1595-L1609`).
- **Scopes.** It asks for `read:user user:email repo workflow` and, if allowed, also `project read:org`. It falls back to older scope sets (`P/src/github/credentials.ts#L33-L35`, `#L81-L92`).
- **Auth provider API.**
  - `authentication.getSession(providerId, scopes, options)` returns a session. It prompts with `createIfNone`, or with `silent` returns nothing.
  - `registerAuthenticationProvider(id, label, provider)` adds a provider, one per id (`vscode.d.ts#L18316-L18451`).
  - Built-in providers are `github`, `github-enterprise`, `microsoft` and `microsoft-sovereign-cloud` ([API reference](https://code.visualstudio.com/api/references/vscode-api#authentication)).
- **GitHub sign-in flows** (`V/extensions/github-authentication/src/flows.ts`):
  - `LocalServerFlow` (loopback redirect) and `UrlHandlerFlow` (`vscode://` redirect) are both authorization-code with PKCE S256 (`#L117-L168`, `#L239-L250`). They work for github.com and GHE.com, but not for GitHub Enterprise Server (`#L197-L212`, `#L288-L306`).
  - `DeviceCodeFlow` uses `POST /login/device/code`, then polls `/login/oauth/access_token` with `grant_type=urn:ietf:params:oauth:grant-type:device_code` (`#L389-L478`). It is the only OAuth flow marked for GitHub Enterprise Server.
  - `PatFlow`: paste a personal access token (`#L525-L548`).
  - Order: local server, URL handler, device code, PAT. The `github-authentication.preferDeviceCodeFlow` setting moves the device flow first (`#L610-L663`).
- **Token storage.** Sessions go to `context.secrets` (`V/extensions/github-authentication/src/common/keychain.ts#L18-L41`).
  - `SecretStorage` is "stored encrypted. The implementation of the secret storage will be different on each platform and the secrets will not be synced across machines" (`vscode.d.ts#L8634-L8640`).
  - Underneath, values are encrypted with Electron `safeStorage.encryptString` and kept in VS Code's own storage under a `secret://` key (`V/src/vs/platform/encryption/electron-main/encryptionMainService.ts#L37`; `V/src/vs/platform/secrets/common/secrets.ts#L19`, `#L172`).
  - `safeStorage` keeps its key in the macOS Keychain, uses DPAPI on Windows, and uses kwallet or gnome-libsecret on Linux. With no secret store it falls back to `basic_text`, "encrypted via hardcoded plaintext password" ([Electron safeStorage](https://www.electronjs.org/docs/latest/api/safe-storage)).

---

## 2. Zed

### 2.1 How Zed talks to git

- **The git CLI only.** `RealGitRepository::new` picks the system `git` from PATH, or a bundled one, and fails with "no git binary found in PATH" if neither exists (`Z/crates/git/src/repository.rs#L1201-L1215`).
  - The bundled git exists only in macOS release bundles (`app.path_for_auxiliary_executable("git")` when `ZED_BUNDLE=true`) (`Z/crates/zed/src/main.rs#L435-L447`).
  - Neither the workspace `Cargo.toml` nor `crates/git/Cargo.toml` lists `git2` or `gix` at this commit.
- **Commands it runs.**
  - Status: `git status --porcelain=v1 --untracked-files=all --no-renames -z` (`repository.rs#L3684-L3700`).
  - Blame: `git blame --incremental [--contents -]` (`Z/crates/git/src/blame.rs#L92-L95`).
  - Hunk staging: `git update-index --add --cacheinfo` (`repository.rs#L1730`).
  - Stash: `stash push --include-untracked` and `--staged` (`#L2687`, `#L2720`).
  - Worktrees: `worktree list --porcelain` and `worktree add` (`#L2255`, `#L2319`).
  - Commit and push go through `run_remote_command` with an askpass handler (`#L2824`, `#L2906`).

### 2.2 Features ([docs/src/git.md](https://github.com/zed-industries/zed/blob/48293a780e93c758b15fe947a6a8e235fa6bde91/docs/src/git.md))

- **Git panel:** the working tree, staging state, branch, and a commit editor. Zed watches the repository, so CLI changes show at once.
- **Project diff:** a multibuffer of every change, editable in place. Hunks and files can be staged or unstaged. It has split or unified views and word-diff highlighting.
- **Inline blame** on the current line, with an optional delay. **File history.** A **commit view** (`Z/crates/git_ui/src/commit_view.rs`).
- **Branch picker** (`Z/crates/git_ui/src/branch_picker.rs#L70`): create, switch and delete branches. **Worktrees** and **tags**.
- **Stash:** push all, tracked only or staged only; pop, apply and drop; a stash diff view.
- **Merge conflicts:** conflict regions get "Use [branch]", "Use [other]" and "Use Both" buttons (`Z/crates/git_ui/src/conflict_view.rs#L387`). There is no 3-way merge editor.
- **Actions** include `StageRange`, `Restore`, `Blame`, `FileHistory`, `Amend`, `Signoff`, `Uncommit`, `ForcePush`, `PullRebase`, `GenerateCommitMessage` and `CopyFilePermalink` (`Z/crates/git/src/git.rs#L40-L149`).

### 2.3 Hosting providers (`crates/git_hosting_providers`)

- **The trait.** `GitHostingProvider` has `name`, `base_url`, `build_commit_permalink`, `build_permalink`, `build_create_pull_request_url`, `parse_remote_url`, `extract_pull_request` (parses `(#123)` from a commit subject) and `commit_author_avatar_url` (`Z/crates/git/src/hosting_provider.rs#L79-L140`).
- **Built in:** Azure, Bitbucket, Chromium, Codeberg (the Forgejo public instance, `https://codeberg.org`), Gitea, Gitee, GitHub, GitLab, SourceHut and Tangled. Gerrit and Gitiles come only through settings (`Z/crates/git_hosting_providers/src/git_hosting_providers.rs#L18-L31`; `providers/forgejo.rs#L85-L87`).
- **Self-hosted detection uses the origin remote's hostname.** Zed tries GitLab, GitHub, Forgejo, Gitea, Bitbucket and SourceHut in that order (`git_hosting_providers.rs#L38-L58`). Each match is a substring test. For example, Forgejo requires the host to contain `forgejo` and not be `codeberg.org`. The code calls this "not very reliable" (`providers/forgejo.rs#L89-L106`; `providers/gitlab.rs#L61-L78`).
  - Other hosts are configured by hand with `git_hosting_providers: [{provider, name, base_url}]`. The `provider` is one of `github`, `gitlab`, `bitbucket`, `gitea`, `forgejo`, `sourcehut`, `tangled` or `gitiles` (docs "Self-Hosted Instances"; `settings.rs#L40-L57`).
- **Permalinks:** Copy or Open Permalink to Line, and File Permalink (docs "Permalinks").
- **Host APIs:** only to fetch commit-author avatars. GitHub calls its API with `GITHUB_TOKEN` from the environment if set (`providers/github.rs#L124-L140`).

### 2.4 Pull requests

- **Zed has no PR list, review or checks.**
  - "Create Pull Request" opens the URL from `build_create_pull_request_url` in a browser (`Z/crates/git_ui/src/git_panel.rs#L5384-L5399`): GitHub `…/compare`, GitLab `/-/merge_requests/new?merge_request[source_branch]=…`, Forgejo `/{owner}/{repo}/compare/{branch}` (`providers/gitlab.rs#L234`, `providers/forgejo.rs#L241`).
  - After a push it parses the server's "Create a pull request…" message to show a link (`Z/crates/git_ui/src/remote_output.rs#L7-L30`).

### 2.5 Extensions

- Zed extensions can provide languages, debuggers, themes, icon themes, snippets and MCP servers, plus slash commands and agent servers (`Z/docs/src/extensions/developing-extensions.md#L14-L19`; `docs/src/extensions/`).
- The WIT API has a `github` interface, but it only fetches release assets (`Z/crates/extension_api/wit/since_v0.8.0/github.wit`). **Extensions cannot add SCM features or hosting providers.**

---

## 3. T3 Code

- **Scope.** "Each thread can work in its own worktree. Review the diff, then commit, push, and open a pull request with one button" (`T/README.md#L36`).
- **Git backend: the git CLI.**
  - Status is `git status --porcelain=2 --branch -z`, adding `--no-ahead-behind` when divergence is not needed (`T/apps/server/src/vcs/GitVcsDriverCore.ts#L3471-L3478`).
  - Worktrees: `git worktree add` (`#L6635`).
  - Commit: `git commit -m` (`#L4282`).
  - Push: `git push -- <remote> <src>:refs/heads/<branch>` (`#L4502`).
- **Hosts are plug-in packages** behind one `PullRequestProvider` interface (`T/packages/source-control-core/src/server/PullRequestProvider.ts#L359`). The packages are GitHub, GitLab, Forgejo, Bitbucket, Azure DevOps and others (`T/packages/source-control-*`).
- **What the interface covers:**
  - list and get change requests, stats, stacks and activity;
  - `getChangeRequestChecks`, `getCheckLogs`, `rerunChecks`;
  - `getDiff`, `getFilesViewed`, `setFilesViewed`;
  - `updateChangeRequest`, `comment`, `submitReview`, `replyToThread`, `setThreadResolution`, `setReaction`;
  - reviewers, labels and merge (`runAction`).
- **GitHub.**
  - Token sources: `settings`, `app`, `env` and `gh` (`T/packages/source-control-github/src/server/GitHubCredentials.ts#L37`). Lookup takes `GH_TOKEN`/`GITHUB_TOKEN` first, else `gh auth token --hostname <host>`. The token is cached for 5 minutes, and at most 4 `gh` processes run at once (`#L32-L35`, `#L236-L252`).
  - A built-in GitHub App sign-in uses the device flow: `/login/device/code`, then polling `/login/oauth/access_token` with the device-code grant. It keeps expiring user tokens with refresh tokens (`GitHubAppSignIn.ts#L31-L36`, `#L318-L322`, `#L387-L417`).
  - API calls go over HTTP directly, not through `gh`.
  - PR create is REST `POST repos/{owner}/{repo}/pulls` (`GitHubSourceControlProvider.ts#L1182-L1188`).
  - Lists and details use GraphQL with `statusCheckRollup` (`pullRequestListings.graphql.ts#L147`).
  - Checks fall back to REST `commits/{sha}/check-runs` plus `commits/{sha}/status` (`gitHubConditionalChecks.ts#L147-L148`).
- **GitLab.** Everything goes through the `glab` CLI, including `glab api --method POST projects/:id/merge_requests` (`T/packages/source-control-gitlab/src/server/GitLabCli.ts#L42`, `#L865-L873`). CI comes from the MR's `head_pipeline` and its jobs (`gitLabMergeRequestJson.ts#L100`, `#L339`).
- **Forgejo.**
  - It uses `fj` (Forgejo CLI, 0.6+) or `gt` (Gitea CLI, 2.0+) for sign-in state. It reads `fj`'s `keys.json` directly (`T/packages/source-control-forgejo/src/server/ForgejoCli.ts#L67`, `#L143-L149`, `#L428-L462`).
  - It then calls `${baseUrl}/api/v1/` over HTTP with `Authorization: token …` (`#L505-L526`).
  - Checks come from `GET repos/{owner}/{repo}/statuses/{sha}` (`ForgejoPullRequestProvider.ts#L293`).
- **Secrets.** Host tokens set in T3's settings go to its secret store under stable slot names (`T/apps/server/src/sourceControl/sourceControlHostSecrets.ts#L31-L37`). The desktop shell has an Electron `safeStorage` wrapper (`T/apps/desktop/src/electron/ElectronSafeStorage.ts`) and a Linux password-store choice of `gnome-libsecret` or `kwallet` (`T/apps/desktop/src/linuxSecretStorage.ts#L1-L10`).

---

## 4. Git backends for a C++ app

### 4.1 The git CLI

- **Porcelain v2.**
  - `git status --porcelain=v2` "will remain stable across Git versions and regardless of user configuration." With `--branch` it adds `# branch.oid`, `# branch.head`, `# branch.upstream` and `# branch.ab +A -B` headers. `--show-stash` adds `# stash N`.
  - Entries are `1` (changed), `2` (renamed or copied), `u` (unmerged, with all three stage hashes), `?` and `!`.
  - With `-z`, paths are unquoted and NUL-terminated ([git-status](https://git-scm.com/docs/git-status)).
  - Porcelain v2 came in Git 2.11 ([2.11.0 release notes, L168-L171](https://github.com/git/git/blob/566b6997dd4710b625c0882cf10a7443bf52d183/Documentation/RelNotes/2.11.0.adoc#L168-L171)).
- **Credentials.**
  - Helpers are set in `credential.helper` and speak `get`/`store`/`erase` on stdin and stdout.
  - Secure ones: `git-credential-libsecret`, `git-credential-osxkeychain`, `git-credential-wincred` and Git Credential Manager. OAuth-capable ones: Git Credential Manager and `git-credential-oauth`.
  - With no helper, git tries `GIT_ASKPASS`, then `core.askPass`, then `SSH_ASKPASS`, then the terminal ([gitcredentials](https://git-scm.com/docs/gitcredentials)).
  - An app can answer prompts through `GIT_ASKPASS`, as VS Code does (§1.2). It can also feed a token as a helper with `-c credential.helper=…`.
- **Who uses it.**
  - VS Code (§1.2), Zed (§2.1), T3 Code (§3).
  - GitHub Desktop: depends on `dugite` (`https://github.com/desktop/desktop/blob/b668ecbac86e2b73a393c3ea1c45ef4044159a17/app/package.json#L42`), whose README says it works "using the same command line interface that core Git offers" ([dugite](https://github.com/desktop/dugite)).
  - JetBrains IDEs: a "Path to Git executable" setting, and the IDE offers to download Git if it is missing ([Git settings](https://www.jetbrains.com/help/idea/settings-version-control-git.html); [set up a Git repository](https://www.jetbrains.com/help/idea/set-up-a-git-repository.html)).
  - Sublime Merge: "wraps around the core Git functionality" ([FAQ](https://www.sublimemerge.com/docs/faq)). Its changelogs mention a bundled Git on Windows and macOS (latest 2.56.0) ([download page](https://www.sublimemerge.com/download)). The docs found do not say whether it reads repositories with its own code, so that is not claimed here.

### 4.2 libgit2

- **Licence.** GPLv2 with a linking exception. "You can link against the library with any kind of software without making that software fall under the GPL. Changes to libgit2 would still be covered under its GPL license" (`L/README.md#L26-L30`; `L/COPYING`).
- **SSH and HTTPS.**
  - SSH comes from libssh2 or from running OpenSSH (`USE_SSH=libssh2|exec`). It is off by default (`L/README.md#L186-L187`, `#L263-L265`).
  - HTTPS uses the system TLS on macOS and Windows, and OpenSSL or mbedTLS elsewhere (`#L184-L185`).
- **SHA-256** is "experimental" in the README (`#L178-L180`). The changelog says it moves to "supported" with API and ABI changes in v2.0 (`L/docs/changelog.md#L9-L10`).
- **Credentials.** The app supplies them through `git_credential_acquire_cb`, with types for userpass, SSH key, SSH custom, SSH interactive and SSH memory (`L/include/git2/credential.h#L35-L134`). The public headers have no call that runs git's `credential.helper` programs. `credential_helpers.h` only holds a fixed userpass payload (`L/include/git2/credential_helpers.h`). An app must read helpers itself or prompt.
- **Gaps visible in the headers at this commit:**
  - no sparse-checkout API (no header mentions `sparse`);
  - no gc, repack or maintenance;
  - rebase supports pick, reword, edit, squash, fixup and exec as programmatic steps, with no interactive editor (`L/include/git2/rebase.h#L126-L156`).
- **What it does have:** worktrees (`worktree.h`), stash, blame, shallow fetch (`git_fetch_depth_t`, `remote.h#L780-L787`) and custom merge drivers (`git_merge_driver_register`, `L/include/git2/sys/merge.h#L209`).
- **Documented behaviour differences**, for example path trailing slashes and Windows junctions (`L/docs/differences-from-git.md`).
- None of VS Code, Zed, T3 Code, GitHub Desktop or JetBrains uses it as its engine (§4.1).

### 4.3 gitoxide (`gix`, Rust)

- **Licence:** `MIT OR Apache-2.0` (`X/Cargo.toml#L9`). Applications should use the `gix` crate (`X/README.md#L24`).
- **Complete per `crate-status.md`:**
  - `commit` and low-level ref, object and index mutation;
  - `status` and worktree-vs-index comparison;
  - merge-base, revision parsing and describe;
  - worktree checkout streaming;
  - creating linked worktrees;
  - running `git credential` and credential helpers;
  - three-way blob and commit merge analysis;
  - single-file blame
  (`X/crate-status.md#L42-L46`, `#L96-L98`, `#L192`, `#L427-L444`, `#L452`).
- **Not complete:**
  - checkout, switch, restore and reset orchestration;
  - merge workflow state (`MERGE_HEAD`, continue and abort);
  - rebase;
  - stash;
  - **push**;
  - sparse checkout;
  - moving or removing worktrees;
  - client-side hooks;
  - blame of worktree changes
  (`X/crate-status.md#L48-L53`, `#L71-L77`, `#L160`, `#L172`, `#L181`, `#L193`, `#L211`, `#L445-L446`, `#L456`).
- **SHA-256** is "upcoming" (`#L230`).
- It would need a Rust toolchain and an FFI layer from C++. No editor surveyed uses it as its engine.

---

## 5. Hosts

### 5.1 GitHub

- **API.**
  - REST is at `https://api.github.com`. It is versioned with the `X-GitHub-Api-Version` header: `2026-03-10` is newest, and `2022-11-28` is the default without a header, supported until 2028-03-10. An old version stays supported for at least 24 months after a new one ([API versions](https://docs.github.com/en/rest/about-the-rest-api/api-versions)).
  - GitHub Enterprise Server uses `http(s)://HOSTNAME/api/v3` ([GHES 3.22 quickstart](https://docs.github.com/en/enterprise-server@latest/rest/quickstart)).
- **Device flow (RFC 8628): yes.**
  - `POST https://github.com/login/device/code`, the user enters the code at `github.com/login/device`, then the app polls `/login/oauth/access_token` with the device-code grant.
  - It must be enabled in the app's settings. "The `client_secret` is not needed for the device flow" ([authorizing OAuth apps](https://docs.github.com/en/apps/oauth-apps/building-oauth-apps/authorizing-oauth-apps)).
- **Browser flow with PKCE: yes.**
  - `code_challenge_method` "Must be `S256`" (plain is not supported).
  - A loopback redirect can use any port ("`http://127.0.0.1:1234/path`" for a registered `http://127.0.0.1/path`) (same page).
- **Scopes (OAuth apps and classic PATs).**
  - `repo` gives full access to public and private repos, including commit statuses. `public_repo` covers public repos only. `repo:status` covers statuses only. `workflow` is needed to change Actions workflow files ([scopes](https://docs.github.com/en/apps/oauth-apps/building-oauth-apps/scopes-for-oauth-apps)).
  - Classic tokens "need the repo scope" to read check runs on a private repository ([check runs](https://docs.github.com/en/rest/checks/runs)).
- **Fine-grained PATs.**
  - Pull requests read covers `GET /repos/{o}/{r}/pulls`. Pull requests write covers creating PRs, reviews and review comments.
  - **Merging needs Contents write.**
  - Commit statuses read covers `GET …/commits/{ref}/status`.
  - The check-runs endpoint is not on the fine-grained permission page ([fine-grained permissions](https://docs.github.com/en/rest/authentication/permissions-required-for-fine-grained-personal-access-tokens)).
- **CI** has two systems: commit statuses (`/commits/{ref}/status`) and check runs (`GET /repos/{o}/{r}/commits/{ref}/check-runs`). "Write permission … to interact with checks is only available to GitHub Apps" ([check runs](https://docs.github.com/en/rest/checks/runs)). GraphQL `statusCheckRollup` merges both (§1.3).
- **PR endpoints:** `GET/POST /repos/{owner}/{repo}/pulls` ([pulls](https://docs.github.com/en/rest/pulls/pulls)). Reviews and comments are under `/pulls/{n}/reviews` and `/pulls/{n}/comments` ([fine-grained permissions](https://docs.github.com/en/rest/authentication/permissions-required-for-fine-grained-personal-access-tokens)).

### 5.2 GitLab

- **API:** "The path must start with `/api/v4`", e.g. `https://gitlab.example.com/api/v4/projects`. The same rule applies to self-managed hosts ([REST API](https://docs.gitlab.com/api/rest/)).
- **Device grant: yes.**
  - "Introduced in GitLab 17.2 with a feature flag named `oauth2_device_grant_flow`. Enabled by default in 17.3. Generally available in GitLab 17.9."
  - Endpoints: `POST /oauth/authorize_device`, the user visits `/oauth/device`, then the app polls `POST /oauth/token` with the device-code grant. The page's flow list says "17.1 and later", which contradicts its own history note ([OAuth 2.0](https://docs.gitlab.com/api/oauth2/)).
- **PKCE:** "Authorization code with Proof Key for Code Exchange (PKCE)" is the "most secure" flow. It uses `code_challenge_method=S256`, and the token request has no client secret. Access tokens last 7200 s, with refresh tokens (same page).
- **PAT scopes.**
  - `api`: "complete read and write access to the API".
  - `read_api`: "read access to the API".
  - `read_repository` and `write_repository`: Git over HTTP. `write_repository` "Does not support API authentication."
  - Default expiry is 365 days, which administrators can change from 17.6 ([token scopes](https://docs.gitlab.com/security/tokens/access_token_scopes/); [PATs](https://docs.gitlab.com/user/profile/personal_access_tokens/)).
- **Merge requests.**
  - `GET/POST /projects/:id/merge_requests`, `PUT …/:iid/merge`, and `GET …/:iid/pipelines`.
  - `head_pipeline` is the "Pipeline that runs on the HEAD commit of the merge request's source branch".
  - `merge_status` has been deprecated for `detailed_merge_status` since 15.6 ([merge requests](https://docs.gitlab.com/api/merge_requests/)).
- **Review comments.**
  - Threads: `GET/POST /projects/:id/merge_requests/:iid/discussions`.
  - A diff-line thread needs `position[base_sha|start_sha|head_sha|position_type|old_path|new_path|new_line|old_line]`, with SHAs from `/versions`.
  - Resolve with `PUT …/discussions/:id resolved=true` ([discussions](https://docs.gitlab.com/api/discussions/)).

### 5.3 Forgejo (and Gitea, Codeberg)

- **API.**
  - All examples use `https://HOST/api/v1/…`. The Swagger UI is at `/api/swagger` and the OpenAPI document at `/swagger.v1.json`.
  - Auth is basic, `Authorization: Bearer …` or `Authorization: token …`.
  - "The Forgejo API for all versions that have the same major number … are compatible", and breaking changes come only with a new major ([API usage](https://forgejo.org/docs/latest/user/api-usage/)).
- **Device grant: no.**
  - "Forgejo only supports the Authorization Code Grant standard" plus PKCE and OIDC ([OAuth2 provider, docs v17.0](https://forgejo.org/docs/latest/user/oauth2-provider/)).
  - The token handler switches only on `refresh_token` and `authorization_code`. Anything else returns `unsupported_grant_type` (`F/routers/web/auth/oauth.go#L750-L757`).
  - Gitea's docs say the same: "only supports the Authorization Code Grant standard" with PKCE and OIDC ([Gitea OAuth2 provider](https://docs.gitea.com/development/oauth2-provider)).
- **PKCE and public clients: yes.**
  - "For public clients, a redirect URI of a loopback IP address such as `http://127.0.0.1/` allows any port."
  - Git Credential Manager and git-credential-oauth are pre-registered on every instance. The client id `a4792ccc-144e-407e-86c9-5e7d8d9c3269` "is identical for all Forgejo instances" ([OAuth2 provider](https://forgejo.org/docs/latest/user/oauth2-provider/)).
  - Gitea also pre-registers `tea` ([Gitea OAuth2 provider](https://docs.gitea.com/development/oauth2-provider)).
- **OAuth scopes: none.** "Scopes are not implemented for OAuth2 tokens and they can be used to execute any actions on behalf of the user" ([OAuth2 provider](https://forgejo.org/docs/latest/user/oauth2-provider/)). Gitea added granular OAuth scopes in v1.23 ([Gitea OAuth2 provider](https://docs.gitea.com/development/oauth2-provider)), so the two have diverged here.
- **Access token scopes** are `read:`/`write:` for `activitypub`, `admin`, `misc`, `notification`, `organization`, `package`, `issue`, `repository`, `user` and `project`, plus `all` and `public-only` (`F/models/auth/access_token_scope.go#L58-L89`). The whole `/repos/{owner}/{repo}` group, including pulls, reviews and statuses, sits under the `repository` category (`F/routers/api/v1/api.go#L846-L1165`).
- **PRs and reviews:** `/repos/{o}/{r}/pulls`, `/pulls/{index}/reviews`, review comments and replies (`api.go#L1049-L1090`).
- **CI.**
  - Commit statuses: `GET …/commits/{ref}/status` (combined) and `…/statuses` (`api.go#L1097-L1105`).
  - Forgejo Actions also has `…/actions/runs`, with jobs, logs, rerun and cancel (`api.go#L955-L975`).
- **Forgejo vs Gitea.** "Early 2024, Forgejo became a 'hard-fork' and its codebase began to diverge from Gitea" ([compare to Gitea](https://forgejo.org/compare-to-gitea/)). Neither project documents API compatibility with the other. The shared base (`/api/v1`, `token` header, pulls and statuses paths) still matches. T3 Code serves both through one provider (§3).
- **Codeberg.** "Codeberg is powered by Forgejo". It is run by Codeberg e.V., a Berlin non-profit. It offers hosted CI (Woodpecker) and Forgejo Actions with self-hosted runners ([what is Codeberg](https://docs.codeberg.org/getting-started/what-is-codeberg/)). Zed treats `codeberg.org` as the Forgejo public instance (§2.3).

---

## 6. Diffs and merges for ASS files

- **The format.** An ASS file is INI-like sections. libass switches on `[Script Info]`, `[V4+ Styles]`, `[Events]` and `[Fonts]` headers. Inside `[Events]`, a `Format:` line names the fields and each `Dialogue:` line is one event (`https://github.com/libass/libass/blob/841c52561c39df6767e3948efa8e5307efb11f1f/libass/ass.c#L1178-L1188`, `#L995-L1015`). Events also carry a `ReadOrder` used to drop duplicates (`ass.c#L1280-L1286`).
- **Diff drivers.** `.gitattributes` `*.ass diff=ass` selects driver `ass`, defined in git config:
  - `diff.ass.textconv`: a program that turns the file into text for diffing. It is one-way, so the output is "*not* suitable for applying".
  - `diff.ass.xfuncname`: a regex for hunk headers, e.g. the section name.
  - `diff.ass.wordRegex`: word splitting for `--word-diff`.
  - `diff.ass.command`: a full external diff
  ([gitattributes](https://git-scm.com/docs/gitattributes)).
- **Merge drivers.**
  - Built-ins are `text`, `binary` and `union`. `union` "tends to leave the added lines in the resulting file in random order".
  - A custom `merge.ass.driver = prog %O %A %B %L %P` gets the ancestor, ours and theirs, the marker size and the path. It writes the result into `%A` and exits non-zero on conflict. `merge.*.recursive` picks the driver for inner merge-base merges (same page).
- **Drivers are not in the repo.** "The definition of a merge driver is done in the `.git/config` file, not in the `gitattributes` file", and the same holds for diff drivers (same page). A clone gets the attribute but not the driver, so the app or a setup step must install it. libgit2 can register merge drivers in-process (§4.2).
- **How editors show diffs.** VS Code computes gutter and inline diffs itself from the original text the provider supplies (§1.1). Zed reads the HEAD and index text with `git cat-file` and diffs in the editor (`Z/crates/git/src/repository.rs#L1621-L1625`). Neither consults `.gitattributes` diff drivers for these views (inference from the code paths above). A structured view, such as a table of changed events, is the app's own work on top of the two texts.

---

## 7. OS credential storage

- **macOS Keychain.**
  - Keychain Services: "Securely store small chunks of data on behalf of the user" ([Keychain services](https://developer.apple.com/documentation/security/keychain-services)).
  - macOS has a file-based keychain and a data protection keychain. "The file-based keychain is on the road to deprecation". `SecItem` calls target it unless `kSecUseDataProtectionKeychain` is true.
  - Data protection keychain access groups come from code-signing entitlements, which "must be authorized by a provisioning profile" ([TN3137](https://developer.apple.com/documentation/technotes/tn3137-on-mac-keychains)).
- **Windows Credential Manager.**
  - `CredWriteW` creates or replaces a credential keyed by `TargetName` and `Type` ([CredWriteW](https://learn.microsoft.com/en-us/windows/win32/api/wincred/nf-wincred-credwritew)).
  - `CRED_TYPE_GENERIC` is app-defined. The blob is at most `CRED_MAX_CREDENTIAL_BLOB_SIZE` (5×512 = 2560 bytes).
  - Persistence is `SESSION`, `LOCAL_MACHINE` or `ENTERPRISE` (roams with the profile) ([CREDENTIALW](https://learn.microsoft.com/en-us/windows/win32/api/wincred/ns-wincred-credentialw)).
  - The 2560-byte cap matters for long OAuth access tokens plus refresh tokens. That is an inference from the cap, not a documented problem.
- **Linux Secret Service.**
  - A D-Bus API (`org.freedesktop.Secret.*`) with collections and items. "An item contains a secret, lookup attributes and has a label". The spec is still "Secret Service 0.2 DRAFT" ([spec](https://specifications.freedesktop.org/secret-service/latest/)).
  - libsecret (LGPL-2.1) wraps it. Without it, libsecret uses a file "encrypted using a master secret that was provided by the secret portal" ([libsecret README](https://gitlab.gnome.org/GNOME/libsecret/-/blob/72f53119acf3e6a69d382a998a1025e8669ac8eb/README.md); [COPYING](https://gitlab.gnome.org/GNOME/libsecret/-/blob/72f53119acf3e6a69d382a998a1025e8669ac8eb/COPYING)).
- **QtKeychain.**
  - Licence: "Modified BSD License". It supports Qt 5 and Qt 6 from 0.12 ([README](https://github.com/frankosterfeld/qtkeychain)).
  - Backends:
    - macOS: Keychain;
    - Windows: Credential Store, or `CryptProtectData` plus QSettings when built with `-DUSE_CREDENTIAL_STORE=OFF`;
    - Linux: GNOME Keyring, then KWallet over D-Bus, plus libsecret;
    - Android and iOS keystores.
  - "It will not store any data unencrypted unless explicitly requested (`setInsecureFallback( true )`)" (same).
  - Status: 0.18.0 was released 2026-11-10, adding the macOS data protection keychain ("no more popups") and non-blocking KWallet. 0.19.0 is in progress ([ChangeLog](https://github.com/frankosterfeld/qtkeychain/blob/bf15b9a9ecec13f9edc3792ff49e537c7e15bb89/ChangeLog)).
  - Qt itself ships no keychain module in its own docs; none was found.
- **Electron's approach (VS Code, T3 Code)** is to encrypt with a key held in the OS store and keep the ciphertext in app storage (§1.3). On Linux with no secret store, this falls back to a hard-coded key ([safeStorage](https://www.electronjs.org/docs/latest/api/safe-storage)).

---

## What this means for the design

These are open choices for the owner. Each lists the facts above that bear on it.

1. **Git backend: git CLI, libgit2, gitoxide, or a mix?**
   - Every editor surveyed uses the CLI (§4.1). The CLI gives the user's config, hooks, credential helpers, `.gitattributes` drivers, SSH agent and LFS for free. Porcelain v2 is stable and parseable (§4.1).
   - Costs of the CLI: git must be installed. Zed bundles git only on macOS; Sublime Merge bundles it on Windows and macOS. It also costs a process per command.
   - libgit2 is linkable (GPLv2 with linking exception) but lacks sparse checkout, runs no credential helpers, and keeps SSH off by default (§4.2).
   - gitoxide lacks push, rebase, stash and merge state, and needs Rust (§4.3).
   - A mix is possible: a library for fast reads (status, blame, diff text), with the CLI for writes and network.
2. **Bundle git, or require it?** Facts: Zed (macOS only) and Sublime Merge (Windows and macOS) bundle it. VS Code and JetBrains find the system git and warn below 2.x or 2.27 on Windows (§1.2, §4.1). HikariSub already ships for Windows, where git is often missing.
3. **Built in, or a plugin?**
   - VS Code splits the work: a core SCM API, a Git extension, and a GitHub PR extension (§1). Zed builds git in and keeps hosts out of extensions (§2.5). T3 Code builds git in and makes each host a package behind one interface (§3).
   - HikariSub plugins (LuaJIT, process-isolated, see [hikari-plugins.md](hikari-plugins.md)) would need new APIs for SCM views, tokens and network to host this.
4. **Which host features, and how deep?** Options run from Zed-level (permalinks, an "open compare page" link) to T3-level (list and create PRs, checks, review threads). Comparable endpoints exist on all three hosts (§5). CI is two systems on GitHub (checks and statuses), pipelines on GitLab, and statuses plus Actions runs on Forgejo.
5. **Sign-in flow per host.**
   - GitHub: device flow or PKCE loopback. Device flow must be enabled per app; PKCE is S256 only (§5.1).
   - GitLab: device grant on 17.9+ (17.3+ by default), or PKCE (§5.2). Older self-managed instances lack the device grant.
   - Forgejo/Gitea: **PKCE loopback only, no device grant**. A public client must be registered per instance by an admin or user, unless the app reuses a pre-registered client id. Forgejo OAuth tokens are unscoped (§5.3).
   - PATs work on all three as a fallback, as do existing CLI logins (`gh`, `glab`, `fj`/`tea`), which T3 Code reuses (§3).
6. **Self-hosted detection.** Zed's hostname-substring guess is self-described as unreliable. The fallback is a user setting (§2.3). Probing `/api/v1/version` or `/api/v4/version` is possible, but not researched here.
7. **Where tokens live.** QtKeychain (BSD, maintained) or direct platform calls (§7). Points to weigh:
   - the Windows 2560-byte blob cap;
   - macOS file-based keychain prompts vs data protection keychain entitlements;
   - Linux without a running Secret Service;
   - for git pushes: feed the app's token to git, or leave it to the user's credential helper.
8. **Surfaces.**
   - Candidates from the editors: a source-control panel (groups, message box), gutter marks, per-hunk stage, inline blame, branch picker, stash, history and timeline, a conflict UI (VS Code 3-way editor vs Zed inline buttons), and a PR panel.
   - For subtitles, the open question is whether these work per text line or per ASS event. That ties into choice 9.
9. **ASS diff and merge.** Options: rely on plain line diffs, install `diff=`/`merge=` drivers in the user's git config (they do not travel with clones), or merge in-app (libgit2 merge-driver hook, or the app's own 3-way merge on events) (§6). `union` is unsafe for ordered events.

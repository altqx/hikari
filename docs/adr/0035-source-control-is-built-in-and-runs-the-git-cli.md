---
status: accepted
amends: 0022, 0030, 0034
---

# Source control is built in and runs the git CLI

On 2026-12-01 altqx decided, in five grilling rounds on [#1562](https://github.com/altqx/hikari/issues/1562) (Q828–Q858), with the spec's follow-ups Q874–Q878, that HikariSub gets first-class source control in 0.1.0-beta.7. That means local Git, plus GitHub, GitLab and Forgejo as Hosts, with reviewing pull requests in the app (Q829 C). The prior art is the [source control research](../research/source-control.md), and the surfaces are in [source-control.md](../ux/source-control.md). Where this record and those pages differ, the pages win on detail and this record on intent.

## Built in, not a plugin

Q831:

- **Source control is part of the app.** It is the main way to share a Project, it needs new panels, the Grid's row marks and its own tabs, and every Project user meets it.
- **This reverses [ADR 0022](0022-hikarisub-plugins.md)'s "plugin first" for Git-ref line marks.** The Grid's own row marks replace that official plugin (Q839). Its listing becomes "Built in since 0.1.0-beta.7" and is unlisted.
- **[ADR 0034](0034-plugins-grow-into-an-extension-system.md)'s rule holds.** Every operation the built-in views use is open to every plugin in API v1, and no operation is kept for `hikarisub.*` plugins. See [What plugins get](#what-plugins-get).
- **API v1 stays.** The API version stays 1, and every new operation and event has `since` 1.

## The git CLI is the only engine

Q847, Q848:

- **One engine.** HikariSub runs `git`, as every editor in the research does. `backends::GitReader`, which today runs `vcs.refs` and `vcs.show` through `QProcess`, grows into reads and writes. Status is porcelain v2 (`--porcelain=v2 --branch -z`). Staging writes blobs with `hash-object` and points the index at them with `update-index --cacheinfo`. Network operations have per-operation timeouts. There is no libgit2 and no gitoxide.
- **Why.** The CLI brings the user's config, hooks, credential helpers, SSH agent, LFS, signing and `.gitattributes` drivers with no extra code. libgit2 runs no credential helpers and keeps SSH off by default, and gitoxide can't push, rebase or stash yet.
- **Git 2.34 or newer.** Windows ships MinGit with git-lfs and prefers a system Git that is new enough. Linux and macOS use the system Git and show an install card when it is missing or too old. The rest of the app never depends on Git.

## Two environments

Q844, which amends [ADR 0030](0030-open-a-folder-as-a-project.md)'s trust:

- **In a Trusted folder,** Git runs with the user's whole setup: config, credential helpers, the SSH agent, hooks, LFS and signing.
- **In an untrusted folder,** Git runs as `vcs.*` runs today: no system config, no pager, hooks, fsmonitor, signature checks, filters, textconv or external diff, and every transport off. The app shows changes, diffs and history there. Every write and every network operation waits until the folder is trusted.
- **A Repository's trust is the trust of its folder,** by the one Trusted folders list.

## Sign-in and credentials

Q845, Q849–Q852:

- **One Account per Host instance,** chosen by the remote URL's host name. The token is kept as AI provider keys are (QtKeychain, or the DPAPI `FileKeyStore` on Windows; `src/app/plugin_secrets.cpp`). It never goes in settings, the Project or `.git/config`.
- **The flows reuse `backends::AiSignIn`.** GitHub uses a device code, with browser sign-in as the fallback. GitLab uses a device code, with browser sign-in before 17.3. Forgejo uses browser sign-in with PKCE on a loopback only. A pasted token is always offered.
- **The app's client IDs.** HikariSub is registered as a public client, with no secret, on github.com, gitlab.com and codeberg.org, by the owner. A self-hosted instance takes the user's own client ID, or a token.
- **Other tools' tokens.** The app never reads the stored tokens of other Git tools.
- **Git's own prompts** go through `GIT_ASKPASS` and `SSH_ASKPASS` to a helper that asks the app over a local channel. Git tries the user's credential helper first. The app answers only for a signed-in Host instance, and otherwise asks the user in a dialog without storing the answer.
- **An unknown host** is identified by asking it (`/api/v4/version`, `/api/v1/version`, `/api/v3/meta`), confirmed by the user and saved (Q853). There is no guessing from the host name.

## What plugins get

These are additions to API v1. The exact names and schemas land in [api.md](../api.md) with the part that implements each one.

| Group | Operations | Permission |
| --- | --- | --- |
| Read | `vcs.refs`, `vcs.show` (as today); `vcs.repositories`, `vcs.status`, `vcs.diff` (per Line for subtitle files, or text), `vcs.log`, `vcs.line_history`, `vcs.stashes`, `vcs.remotes` | `vcs.read` |
| Write | `vcs.stage`, `vcs.unstage`, `vcs.discard`, `vcs.commit`, `vcs.branch_create`, `vcs.switch`, `vcs.branch_delete`, `vcs.stash_push`, `vcs.stash_apply`, `vcs.stash_drop`, `vcs.fetch`, `vcs.pull`, `vcs.push`, `vcs.init`, `vcs.clone`, `vcs.merge_resolve` | `vcs.write` (new) |
| Hosts | `hosts.instances`, `hosts.pull_requests`, `hosts.pull_request`, `hosts.pull_request_create`, `hosts.comment`, `hosts.review_submit`, `hosts.thread_resolve`, `hosts.merge`, `hosts.checks`, `hosts.checks_rerun` | `hosts` (new) |
| Events | `vcs.changed` (status or HEAD), `hosts.pull_requests_changed` | the read or hosts permission |

- **The same terms as the views.** A write in an untrusted folder is refused with `untrusted`. Discard asks the user, as it does in the app. A force push runs only with lease, and never to the default branch.
- **No tokens are handed out.** Plugins act through the user's Account but never see its token. `hosts.instances` lists instances and user names only.
- **AI threads (Q842, Q876)** read Git freely. Commit, branch creation, push, `hosts.pull_request_create`, discard, reset, stash, switch, pull, merge and Publish to… are on the always-ask list. Staging asks as other writes do. This changes [plugins.md](../plugins.md#git)'s "AI and MCP callers never do" for threads. MCP callers get the reads, and their writes are refused like every write except `document.apply`.
- **`vcs.refs` and `vcs.show`** keep their untrusted environment and their answers.

## What changes

- [plugins.md](../plugins.md#git) and [api.md](../api.md) gain the operations above as each part lands. The API reference is regenerated with additions only.
- [ai-agent.md](../ai-agent.md#modes) adds the Git writes to the always-ask list.
- ADR 0022's list of first official plugins loses Git-ref line marks.
- ADR 0030's Trusted folders also govern Git writes, hooks and network.
- `CONTEXT.md` gains Repository, Host, Host instance, Account, Pull request and Check.

# Source control

Source control for 0.1.0-beta.7 ([#1562](https://github.com/altqx/hikari/issues/1562)): Git built in, with GitHub, GitLab and Forgejo as hosts, for Projects and for single files in a repository. This document says what the user sees, where, in which states, and how it looks in [Quiet](visual-language.md). Why it is built in and how it runs Git is [ADR 0035](../adr/0035-source-control-is-built-in-and-runs-the-git-cli.md). The prior art is the [source control research](../research/source-control.md). The words Repository, Host, Host instance, Account, Pull request and Check are defined in [CONTEXT.md](../../CONTEXT.md).

The owner decided the scope and the behaviour in five grilling rounds on 2026-12-01, Q828–Q858 (see [Decisions](#decisions)). beta.7 ships local Git, the hosts (sign-in, clone, opening a pull request, its status and its Checks) and reviewing pull requests in the app (Q829 C). Outside it are host issue trackers ([#1564](https://github.com/altqx/hikari/issues/1564), Future; `#123` still links), Check logs inside the app ([#1565](https://github.com/altqx/hikari/issues/1565), Future), Bitbucket and Azure DevOps, and collaboration on DeltaDB ([#858](https://github.com/altqx/hikari/issues/858)).

**Subtitle files are compared, merged and traced per Line.** The first format these views serve is the HikariSub Source File, `.hss` ([#859](https://github.com/altqx/hikari/issues/859), also beta.7), which is built to diff and merge cleanly. `.ass` comes second. The `.hss` syntax is in [hss.md](../formats/hss.md). Any other file gets a plain text diff, or none if it is binary.

## Where things are

| Surface | What it holds |
| --- | --- |
| [Source control side bar](#the-source-control-side-bar) | The working tree's changes, the commit box, branches and stashes, per Repository |
| [Pull requests side bar](#the-pull-requests-side-bar) | This branch's pull request, those waiting for your review, yours, and all open ones |
| [Status bar](#the-status-bar) | The branch, ahead and behind, and this branch's pull request with its Checks |
| [Grid row marks](#row-marks) | Lines changed against HEAD or another ref, and Lines with review threads |
| [Changes tab](#the-changes-tab) | One file's diff: per Line for subtitles, with a Raw text switch |
| [Merge tab](#the-merge-tab) | One subtitle file's conflicts, per Line |
| [Pull request tab](#the-pull-request-tab) | The conversation, the files by Line, the Checks, review and merge |
| [Line history](#line-history) | The last commit that changed a Line, on hover and in its menu |
| Home and the File menu | [Clone repository…](#clone-start-and-publish) |
| [Settings › Source control and › Accounts](#settings) | Git, fetching, notifications, and the sign-ins to each Host instance |

The Changes, Merge and Pull request tabs open in the Document tab row, after the current tab (Q874). Each has its glyph and a name: "ep01.hss · Changes", "ep01.hss · Merge", "#42 Typeset the signs". They have no Workspace of their own. While one is the current tab, the middle shows only that view, and the side bars stay.

## Repositories

- **Which ones (Q830).** Every Repository in the window's Project folder is found, nested ones and submodules too. Each is shown on its own. A Document opened from outside the Project, or with no Project, adds the Repository holding its file, without the panel being opened. That starts after the first picture of the window. The search skips `.git` internals and folders Git ignores, and stops 6 folders deep.
- **Watching.** Changes on disk show at once: the app watches each Repository's `HEAD`, index and refs, and its working tree, and refreshes no more than every 300 ms. A change made in a terminal shows the same way. Folders that Git ignores aren't watched. When the system can't watch any more folders, a bar says so with **Refresh**, and the app also reads the Repository again when its window gets focus. **Refresh** is always in the ⋯ menu.
- **The current Repository** is the one holding the current tab's Document, or else the one picked last in the side bar. The status bar, Commit and the keys act on it.
- **Git is the git CLI only** (Q847). See [ADR 0035](../adr/0035-source-control-is-built-in-and-runs-the-git-cli.md) for how it runs, and [Git missing or too old](#git-missing-or-too-old).

## The Source control side bar

A new panel, **Source control** (panel id 20, glyph `source-control`). It starts in the tools side bar after the Explorer, like every panel can move ([ADR 0032](../adr/0032-side-bars.md)). Its icon in the strip has a count badge with the number of changed files in the current Repository; the badge hides at 0.

From top to bottom:

1. **Header.** The panel's header row, with the Repository picker when there is more than one: a `combo` with the Repository's folder name and its branch in `muted`. Then **Pull**, **Push** and ⋯. Push reads **Publish branch** while the branch has no upstream. It always pushes to the branch of the same name, or to the one that the user's `push.default` picks. ⋯ holds Fetch, Pull (rebase), Commit and push, Amend the last commit, Undo the last commit, Stash ▸ (Stash changes, Stash staged changes, Apply the latest, Pop the latest), Discard all changes…, Refresh, Open in the file manager, Open in the browser (its page on the Host), and Settings…
2. **Bars.** At most one, in this order: Git missing or too old, an untrusted folder ([Trust](#trust)), a merge or rebase in progress ("Merging feature/signs into main: 2 files have conflicts" with **Abort merge…**, or **Abort rebase…**), and the driver setup ([Merge and diff drivers](#merge-and-diff-drivers)).
3. **The commit box.** A `field` 3 lines high that grows to 8, with the placeholder "Message (Ctrl+Enter to commit on main)". At its trailing top corner sits **Write message** (`ai-assistant` glyph; see [AI](#ai)). Under it is the **Commit** split button, full width: Commit, then a ▾ with Commit and push, and Amend the last commit. It is disabled with nothing staged, and its tooltip says why. With nothing staged and changes present, it reads **Commit all** and stages the files Stage all would ([Large files and media](#large-files-and-media)). Once the conflicts of a merge are resolved, Commit finishes it, with Git's own message when the box is empty. For a rebase the button reads **Continue the rebase**.
   - **Amend the last commit** adds what is staged to it. An empty box keeps its message. When the upstream already has the commit, amending and undoing it first say that this then needs a force push.
   - **Who is committing?** When Git has no name or e-mail for the user, the app asks for both before anything is saved, staged or committed: for a commit, an amend, a merge, a rebase that goes on, a pull that may merge or rebase, the driver setup, and the commit of a file converted to `.hss`. The fields start with what Git knows, then with the signed-in Account's name and public e-mail, or the site's no-reply address when the Account hides it. The dialog says that both go into every commit and that anyone who can see the repository can see them. **Save and continue** writes them with `git config --global`, and the commit goes on by itself. A Repository's own values still win. **Cancel** leaves everything as it was. Plugins and AI threads never bring up this question: their call fails with the reason `no_committer`.
4. **Groups**, each a folding heading with its count and actions on hover:
   - **Merge conflicts**, only during a merge. A row opens the [Merge tab](#the-merge-tab) for a subtitle file, and the text with its markers for any other file. Its action is **Mark resolved**.
   - **Staged changes**, with **Unstage all**.
   - **Changes**, with **Stage all** and **Discard all…**. New files are here too, marked U.
5. **Branches** (folded at first): local branches, the current one in semibold, each with its ahead and behind. Then **Remote branches** ▸ and **Tags** ▸. Right-click: Switch to, New branch from here…, Merge into the current branch, Rename…, Delete….
6. **Stashes** (folded, hidden when there are none): each with its message and age. Right-click: Apply, Pop, Show changes (which asks for the file when there is more than one), Drop….

**A file row** is 24 high: the file's glyph, its name, its folder in `muted`, and its status letter at the trailing end, coloured. M is `accent`, A and U are `success`, D is `danger`, R is `accent`, and C (conflict) is `warning`. Hovering shows three tool buttons: **Open changes**, **Open file**, and **Stage** or **Unstage**. Changes rows add **Discard…**. A click opens the [Changes tab](#the-changes-tab), except on a conflict; a double-click opens the file. Right-click adds Open changes, Stage, Unstage, Discard…, Add to .gitignore, Copy path, and Reveal in the explorer, for a file inside the Project. When the Explorer hides the file, it shows the folder.

**The keyboard.** Up, Down, Home and End move through the rows, Left and Right fold a heading. Enter opens a file or switches to a branch, Space stages or unstages, Delete asks to discard, and the Menu key or Shift+F10 opens the row's menu.

**A job that takes a moment** shows a line under Commit with what Git is doing, its percentage when Git gives one, and **Cancel**.

**Opening a file** opens subtitles, video, audio, keyframes and timecodes in HikariSub. Any other file is shown in the file manager and never run, because a repository can bring any file.

**Without a Repository.** In a Project folder that has none, the panel shows a short text and two buttons: **Start a repository** and **Clone repository…** ([Clone, start and publish](#clone-start-and-publish)). Starting one needs trust, so an untrusted folder also gets **Trust folder…** there. With no Project and a Document outside any Repository, it says "Open a folder or a file in a Git repository to see its changes" and offers **Open folder…** and **Clone repository…**.

## The Pull requests side bar

A new panel, **Pull requests** (panel id 21, glyph `pull-request`), starts in the tools side bar after Source control. Its strip icon shows a badge with the number waiting for your review (Q846). On a GitLab Repository its rows and buttons say "merge request". The panel's name stays the same.

- **Which repository.** Pull requests go to the remote named `upstream` when there is one, which is how a fork's clone names the original. Otherwise it is `origin`, or else the first remote.
- **Header.** The Repository picker, as in Source control, the Account with the `account` glyph and the user name in `muted`, and **Refresh**. If the Host instance has no Account, the panel shows **Sign in to github.com** (or the instance's name) and nothing else. A remote whose Host isn't known shows **Connect this host…** ([Connect this host](#connect-this-host)).
- **A filter field**: "Filter by title, author or #".
- **Sections**, each folding with its count:
  - **This branch**: the open pull request whose head is the current branch in the repository it is pushed to, so a fork's branch of the same name doesn't count. A merged or closed one shows as long as the branch has nothing newer. If there is none, it offers **Create pull request…**, except on the default branch. A branch with no upstream reads **Publish branch and create pull request…**.
  - **Waiting for your review**. On GitLab, a merge request leaves this list once you reviewed it. On Forgejo, only a request to you by name counts, not one to your team.
  - **Yours**: opened by you.
  - **All open**: the newest 50, then **Show more**.
- **A row** is two lines, 40 high. The first line has the state glyph (open, draft, merged, closed), the title, and `#42` in `muted`. The second line, in `muted`, has the author, the branch → base, and the age. At the trailing end sit the Checks glyph (passed `success`, failed `danger`, running `accent`, none hidden) and the review state (approved, changes requested, or n of m approvals, where the Host says how many it needs). Forgejo gives checks and reviews only one pull request at a time, so they come after the list. A click opens the [Pull request tab](#the-pull-request-tab).
- **Refreshing (Q846).** While a Project is open, the app asks the Host every 5 minutes and when the window gets focus. Nothing is asked before the user signs in. Desktop notifications are off by default (`scm.notifications`). Background fetch is separate and runs only with **Fetch automatically** on.
- **Create pull request…** opens a dialog: Title (the last commit's subject), Description (the commit messages of the branch, as a list), Base (the default branch), **Draft**, and **Create** (primary). It pushes the branch first if it has no upstream. When the Host refuses, the dialog comes back with the text and the Host's reason. `#123` in the text links to the Host. The new pull request opens in its tab.

## The status bar

Leading items come first, before the selection counts:

- **The branch**, with the `branch` glyph: "main". A detached HEAD reads the short commit. A click opens **Switch branch…**: the [quick pick](command-palette.md) of local branches, then remote ones, with **New branch…** at the top.
- **Ahead and behind**: "↓2 ↑1", hidden when both are 0 or there is no upstream. A click opens a menu: Pull, Push, Fetch. While a fetch, pull or push that the user started runs, this item shows a turning `sync` glyph.
- **This branch's pull request**: "#42" with its Checks glyph. A click opens its tab (`source_control.open_pull_request`).
- **An untrusted Repository** adds the `trust` glyph in `warning` before the branch, with the tooltip "Commit, pull and push wait for trust".

Outside a Repository, none of these show.

## The Changes tab

One file's diff between two sides. Each window has one Changes tab, and the next file opens in it. **Open changes** compares the working tree with the index; a staged file compares the index with HEAD. A commit's file compares it with its parent, and a pull request's file compares its base with its head.

**For a subtitle file** it is a table of Lines (Q833), not lines of text:

| Column | Shows |
| --- | --- |
| Change | `+` added (`success`), `−` removed (`danger`), `~` changed (`accent`), `↕` moved |
| # | The Line's number on each side, old → new |
| Start, End, Style, Actor, Effect, Layer, Margins | One value. A changed field shows the old value struck through in `muted` and the new one under it |
| Text | The new text, with removed words struck through on a `danger` tint and added words on a `success` tint. Override blocks are compared as units |

- **Unchanged Lines** fold into a row, "18 unchanged Lines", which opens on click. Three Lines of context show around each change.
- **The header sections** (`[Script Info]` and its keys, Styles, and every other section) diff by key, in folding blocks above the Lines. A changed Style shows only its changed fields.
- **Matching Lines across the two sides.** In `.hss`, a Line or Karaoke block with the same [id](../formats/hss.md#ids) on both sides is the same one. It is changed when a field differs, and moved when its place among the matched blocks differs. An id on one side only is added or removed. If one side holds an id twice (a hand edit), the second copy is matched by the `.ass` rule. Styles match by name, and the other blocks by id, in the header sections. A changed block shows its changed fields under its first line, and it is staged, unstaged or discarded as a whole. The block of a [changed generated Line](../formats/hss.md#changes-to-generated-lines) says beside its first line which Line that one is made from, and shows each value as it was and as it is: a new change goes from the made value to the user's, and an undone one back to the made value. When the two sides can't be compared by block, the file shows as Raw text. For `.ass`, which has no ids (Q875):
  1. Identical Lines are matched first, in order.
  2. Between the same two matched neighbours, a removed Line and an added Line become one changed Line when at least two of start, end, style and text are equal.
  3. Any other removed or added Line stays removed or added.

  `LineId` is per session and isn't saved, so it can't be used.
- **Raw text** (a `seg` at the trailing end of the tab's toolbar, **Lines | Raw text**) shows the plain text diff of the file instead, with the line numbers.
- **Toolbar.** The two sides ("On disk ↔ Staged"), **Previous change** and **Next change**, **Lines | Raw text**, and **Side by side | Inline** for Raw text only. For a working tree file it adds **Stage**, or **Unstage**, and **Discard…**.
- **Staging part of a file.** In the Lines view each change row has **Stage this Line** and **Discard this Line…** on hover. Discarding asks. Raw text stages and discards hunks. Both build the new index text and write it as a blob, never with `git apply`. Only the chosen Lines or hunks change: comments, blank lines, line endings and the BOM stay as they are. If the file changed since the tab showed it, nothing is written and the tab loads it again. When the two sides order their event fields differently, a Line can't be staged on its own.
- **Any other text file** opens in Raw text only. **A binary file** shows "Binary file · 12.4 MB → 12.6 MB" with no diff (Q834).
- **Double-click a row** or press Enter on it to open the Document at that Line, when the right side is the working tree. Up, Down, Home and End move through the rows, and Space stages or unstages the selected change.

## The Merge tab

It opens from a conflicted subtitle file in Source control, or when a pull, merge or stash pop leaves one (Q840). A file that can only be merged as text opens as text instead. Closing the tab with answers in it asks first. It reads the three sides from the index stages, so it works without the [merge driver](#merge-and-diff-drivers).

- **Merging on their own.** Lines changed on one side only, or changed the same way on both, are merged without asking. So are header keys changed on one side only. View state, which is `[Aegisub Project Garbage]` and keys such as `Active Line` in `[Script Info]`, never conflicts: yours stays. Changes leaves it out, except in Raw text. The tab opens with them done and counts them: "36 Lines merged on their own".
- **Conflicts** are the Lines both sides changed differently, a Line changed on one side and removed on the other, and a header key both changed. Each is a card with three columns, **Base**, **Yours** (the current branch) and **Theirs** (the incoming branch's name). During a rebase Yours stays the branch being rebased, and after a stash pop Theirs reads "Stashed changes". Changed fields are marked as in the Changes tab. The card's buttons are **Take yours**, **Take theirs**, **Take both** (only for Lines: keeps both, Yours first) and **Edit…**, which opens the result inside the card as the text it has in the file. Text that doesn't fit there is refused.
- **Toolbar**: "3 conflicts left", **Previous conflict** and **Next conflict** (the Previous change and Next change keys), **Conflicts | All changes**, **Open as text**, and **Abort merge…**. Open as text shows the file on disk with its conflict marks in the Changes tab, as Raw text against the version from before the merge. Nothing can be staged from there.
- **Finish** (primary, enabled when no conflict is left) writes the file and stages it. If the file is open in a tab, that tab reloads; with unsaved changes there, Finish asks to save or undo them first. If something else wrote the file since the Merge tab opened, the tab says that Finish replaces it. The tab then closes and Source control moves the file to Staged.
- **Matching Lines** across the three sides follows the same rule as the Changes tab: by id for `.hss`, and Q875's rule for `.ass`. Two `.hss` Lines inserted at the same place on both sides are kept, ordered by start (Q882). Two changes of the same generated Line merge value by value ([hss.md](../formats/hss.md#git)), and a conflict between them says which Line it is made from.

## Line history

The last commit that changed a Line, tracked by Line (Q841):

- **Hover.** Resting on a Grid row's number for 600 ms shows a tooltip: the author, the age, the commit's subject, and its short hash. "Not committed yet" means the Line has changed since HEAD.
- **Line history…** (Grid context menu, Grid key 4561) opens a searchable list of the commits that changed this Line, newest first, up to 50. Each entry has the commit, its author and age, and what changed in this Line, as in the Changes tab. A click opens the commit's file in the Changes tab, scrolled to the Line.
- **Following a Line** through commits uses the same matching rule as the diff: by id for `.hss`, and Q875's rule for `.ass`. History stops at the commit where the Line can no longer be matched, and says so. At the commit that converted `x.ass` to `x.hss`, it says "converted from x.ass" (#859 Q867).

## Row marks

The Grid's own row marks replace the Git-ref line marks plugin (Q839). They sit in the row-mark bar right of the row number, as plugin marks do ([plugins.md](../plugins.md#grid-row-marks)), and come before them.

| Mark | Look | Tooltip |
| --- | --- | --- |
| Added since the ref | 3-unit bar, `success` | "Added since HEAD" |
| Changed since the ref | 3-unit bar, `accent` | "Changed since HEAD: Text, End" |
| Removed here | a `danger` wedge at the row's edge, where the Lines were | "2 Lines removed since HEAD" |
| Review thread | the `review-comment` glyph in `accent` (a resolved thread in `muted`) | "2 comments · Alex: The sign should fade in." |

- **Against what.** The marks compare the open Document, saved or not, with HEAD. **Compare rows with…** (Global 5390) opens a quick pick of the last commit, branches, tags and recent commits. The choice is the tab's, kept in the Session. While it isn't HEAD, the Grid's header shows a chip, "Marks: v1.2" with ×. A file that isn't in that version has no marks.
- **Lines are matched** by the `.ass` rule of the Changes tab in every format. For `.ass`, times count as equal when the file would hold them the same.
- **Next change** and **Previous change** (Alt+F5, Shift+Alt+F5) move to the next marked row in the Grid, and to the next change in the Changes and Merge tabs.
- **Review threads (Q837)** mark rows only while a pull request's branch is checked out, for the threads that aren't resolved. Pointing at the mark says who wrote what. A click on it, or **Open the review thread** in the row's menu, opens the pull request's tab at the thread, with its comments, **Reply**, and **Resolve** or **Unresolve**, which Forgejo has no call for, so they don't show there. A thread on a Line that changed after the comment reads "Outdated".
- **The plugin.** Its marketplace listing says "Built in since 0.1.0-beta.7" and is unlisted, so it can't be installed again. An installed copy still runs. `marks.*` and `vcs.*` stay open to every plugin.

## Clone, start and publish

- **Clone repository…** (Global 5378). It is in the File menu after Open folder…, and on Home in More's menu, first (Q838). The dialog has a URL field, and **From github.com…** for each Host instance with an Account, which lists that Account's repositories with a filter. It also has the parent folder and the new folder's name, plus **Clone** (primary). A user name or password in the URL is left out, and Git asks for them. While it clones, a dialog shows the progress with Cancel, which removes the half-made folder. Then the folder opens as a Project in a new window, or in this one if it is empty. Its **Trust this folder** box is off by default, so a clone opens untrusted, as any folder does, and commit waits for Trust folder (Q877).
- **Start a repository** (Global 5379, Q856) runs `git init` in the Project folder with the default branch the user's Git gives. It offers a `.gitignore` in a dialog that shows its lines: video and audio files, the media index files (`*.lwi`, `*.ffindex`), and the private files in `.hikari/` (`project.local.toml`, `credentials.toml`), which `.hikari/.gitignore` already lists ([ADR 0030](../adr/0030-open-a-folder-as-a-project.md)). **Start** writes both. **Start without .gitignore** leaves the `.gitignore` out. Either way it writes the `.gitattributes` lines that [keep line endings](#line-endings).
- **Publish to…** (Global 5380) is offered in Source control while the Repository has no remote. It asks which signed-in Host instance, the owner (you or one of your organisations or groups), the name (the folder's), **Private** or **Public**, and an optional description. It creates the repository on the Host, adds it as `origin`, and pushes the current branch with its upstream set.

## Accounts and hosts

### Hosts and accounts

- **Hosts (Q832).** GitHub, including GitHub Enterprise Server; GitLab, both gitlab.com and self-managed; Forgejo, both codeberg.org and self-hosted. Gitea runs through the Forgejo code and isn't tested.
- **One Account per Host instance (Q845),** chosen by the remote URL's host name. The Account's token is kept as AI provider keys are, in the system keychain, or on Windows in the DPAPI file store. The app never reads the tokens of other Git tools' sign-ins (Q851).
- **Signing in (Q849)**, from Settings › Accounts, the Pull requests side bar, or a push that needs it:
  - **GitHub:** a device code, laid out as [ChatGPT's sign-in](../ai-settings.md): the code, Copy, "Open github.com/login/device", and the countdown. The browser sign-in isn't offered, because GitHub takes it only from apps with a client secret.
  - **GitLab:** a device code, or browser sign-in on instances older than 17.3.
  - **Forgejo:** browser sign-in only, through a loopback on 127.0.0.1.
  - **Every host:** **Use a token instead**, a field with the scopes to give it listed above it:

    | Host | Token scopes |
    | --- | --- |
    | GitHub (classic) | `repo`, `workflow`, `read:org` |
    | GitHub (fine-grained) | Contents read and write, Pull requests read and write, Commit statuses read, Actions read and write, Metadata read |
    | GitLab | `api` |
    | Forgejo | `write:repository`, `write:issue`, `read:user`, `read:organization`; add `write:user` or `write:organization` to publish there |

    [Rights per call](#rights-per-call) says what each one is for.
- **Staying signed in.** The credential store holds one entry per Host instance: the tokens, their end, and the user name. A token that ends is renewed a minute before, by one running HikariSub at a time, and the others take the new one. When the site refuses that, the user signs in again. When only the network fails, the sign-in stays. If the credential store refuses the new token, it lasts until HikariSub closes, and the app says so. **Stay signed in until HikariSub closes** does that by choice, asked each time. Nothing ever goes into a plain file.
- **Git's own credential helpers never get it.** Git hands every answer it used to the user's helpers, and one of them may write it to a plain file. So when they have no sign-in of their own for a site, the run that HikariSub answers for leaves them out.
- **A token only goes to its own site:** to its API address, and to Git for the same host and port over HTTPS. A redirect, a submodule or a Git LFS address elsewhere gets none.
- **The app's own client IDs (Q850).** HikariSub is registered on github.com, gitlab.com and codeberg.org as a public client with no secret, by the owner, through [the registration wizard](#implementing). A self-hosted instance takes the user's own client ID (the dialog says how to register one), or a token.

### Rights per call

Checked on 2026-12-22 against GitHub's REST documentation, GitLab's OAuth scopes and its `auth.rb`, and the routes of Forgejo 17.0, which Codeberg runs. Browser and device sign-ins ask for exactly these rights, never for an empty list, which Forgejo reads as every right. Forgejo ties them to the first sign-in: with another list it refuses until the user removes HikariSub in the site's settings.

| What HikariSub does | GitHub | GitLab | Forgejo |
| --- | --- | --- | --- |
| The user name (`/user`) | any | `api` | `read:user` |
| Clone, fetch, pull and push over HTTPS | `repo` | `api` | `write:repository` |
| Push or merge a change to GitHub's workflow files | `workflow` | none | none |
| List the user's repositories | `repo` | `api` | `read:user`, `read:repository` |
| List the user's organisations or groups | `read:org` | `api` | `read:user`, `read:organization` |
| Pull requests: list, read, create, edit, check out, merge | `repo` | `api` | `write:repository` |
| Reviews, comments on Lines, and asking for a review | `repo` | `api` | `write:repository` |
| Resolve or unresolve a thread | `repo` | `api` | no call exists |
| Comments in the conversation, labels and assignees | `repo` | `api` | `write:issue` |
| Search for "waiting for your review" and "yours" | `repo` | `api` | `read:issue` |
| Checks, and running failed ones again | `repo` | `api` | `write:repository` |
| Create a repository | `repo` | `api` | `write:user` or `write:organization`, with `write:repository` |

HikariSub doesn't ask Forgejo for the last one, because `write:user` also lets it change the account. After a browser sign-in there, **Publish to…** opens the site's New repository page and asks for the address, then pushes. With a pasted token that has the right, it creates the repository itself.

### Connect this host

A remote whose host name isn't github.com, gitlab.com, codeberg.org or a saved instance shows **Connect this host…** in the Pull requests side bar (Q853). The first push of a branch to such a host points to it. The app never guesses from the host name.

1. The dialog names the host and asks **Look it up**. The app tries `/api/v4/version` (GitLab, where a "401 needs sign-in" answer also counts), then `/api/v1/version` (Forgejo or Gitea), then `/api/v3/meta` (GitHub Enterprise Server), over HTTPS.
2. It shows what it found, such as "GitLab 17.6 · git.example.org". If nothing answers, the user picks the kind and enters the API address by hand. An optional **Client ID** says how to register an app at that kind of site; without one, the user signs in with a token. **Connect** goes on.
3. The instance is saved in `hosts.instances` (user setting), then sign-in starts.

### Git sign-in for HTTPS and SSH

Q852:

- **HTTPS.** Every Git run gets `GIT_ASKPASS`, a small helper shipped with the app. Git asks the user's own credential helper first. When that has no answer, HikariSub answers for a signed-in Host instance with its Account. Before a push to a known Host instance where neither has a sign-in, HikariSub offers the Host's own sign-in or **Use a password or token**, which it then keeps to for that Host until it closes. Otherwise it shows a dialog, "Sign in to git.example.org", with User name, Password or token, and **Sign in**. HikariSub keeps the answer only until the action that asked ends, for that address and user alone, so a push that has to pull first asks once. It forgets the answer at once when Git refuses it. For an address without encryption, the dialog warns about it. **Cancel** refuses every further prompt of that Git run.
- **SSH.** Git uses the user's SSH agent and config. Passphrase prompts and new host key questions show in the app as dialogs, through `SSH_ASKPASS`. A host key question shows the fingerprint and **Trust this host**, which is never the default.
- **Signing (Q854)** follows the user's Git config. The app adds no switch. Commits the Host verifies show a `verified` badge in history and in pull requests.

## Checks

Q857:

- **Where.** The Checks glyph on pull request rows and in the status bar, and the Pull request tab's **Checks** section.
- **The list.** Each Check has its status glyph, its name, its time and **Open log**, which opens the Host's page in the browser. Logs inside the app are [#1565](https://github.com/altqx/hikari/issues/1565).
- **What counts as a Check.** On GitHub, check runs and commit statuses. On GitLab, the head pipeline's jobs. On Forgejo, commit statuses and Actions runs.
- **Re-run failed** shows when the Account's token may do it, and is hidden otherwise.

## The Pull request tab

The pull request's whole view (Q836):

- **Header.** The state pill (Open, Draft, Merged, Closed), the title, `#42`, and "alex wants to merge feature/signs into main" in `muted`. At the trailing end:
  - **Check out** (Q836, one step: fetch, then switch, with the [unsaved-work guard](#guards)), which reads **Checked out** when it is;
  - **Merge ▾**, showing only the methods the repository allows (Merge commit, Squash and merge, Rebase and merge). It is disabled with the Host's reason when the pull request can't merge, such as "2 approvals needed" or "Checks failed";
  - ⋯, with Open on the Host, Copy link, Review with AI ([AI](#ai)), Mark ready for review or Convert to draft, and Close….
- **Sections** in a tab strip: **Conversation**, **Files (n)** and **Checks (n)**.
  - **Conversation:** the description, then the timeline of comments, reviews and commits, the Check result, and a reply box at the bottom. The box has **Comment**, and **Approve** and **Request changes** for a review without comments on Lines. Neither shows on your own pull request.
  - **Files:** the changed files on the left, each with its open threads counted, and the selected file's [Changes view](#the-changes-tab) between base and head, by Line for subtitles. The commits are fetched the first time, without making a branch. Hovering a row shows **+**, and Enter does the same, which starts a comment on that Line (or, in Raw text, on that line). GitHub takes comments only within 3 text lines of a change, so **+** shows only there. Threads show under their row, with Reply and Resolve. A resolved one folds to its count. A thread whose Line isn't there any more shows above the rows.
  - **Apply suggestion** shows on suggested changes to a subtitle file once the branch is checked out and the file is open. It changes the open Document as one undo step and never commits. When the Line is different now, or the suggestion adds or removes Lines, nothing changes and a notice says so.
- **The review bar** sits at the bottom while there are pending comments: "Pending review · 3 comments", a summary field, and **Submit review ▾** with Comment, Approve and Request changes. The review goes out in one piece. Request changes shows only on GitHub and Forgejo. Closing the tab with unsent text asks first.
- **New commits** don't change the tab under the user. It says "There are new commits" and shows them on **Show them**, which waits until the pending comments are sent or removed, so each comment stays on the line it was written for. New replies, resolved threads and the pull request's state show at once.
- **Merging** asks first and names the commit the tab shows, so the Host refuses when somebody pushed meanwhile.
- **How a comment maps to the Host.** Hosts place comments on a file's text lines at a commit. In `.ass` one Line is one text line, so a comment on a Line is placed on that Line's text line in the head commit. In `.hss` a comment on a Line or Karaoke block is placed on its head text line (`@id …` or `[karaoke id] …`) in the head commit. Read back, a comment on any text line of a block belongs to that block, found by its id. A note's or a group's comment goes to its Line or its first member, one on a changed generated Line goes to the Line it is made from, and a comment outside any block goes to the file. An outdated comment is found by id in its own commit, then by the same id now.

## AI

- **Write message (Q835)** writes the commit message from the staged changes, summarised per Line for subtitle files. It uses the provider the user has set up and is hidden when there is none, or when AI is off. The titles of the last five commits go along, so the message fits their language and style. Files on the `ai.exclude` list are left out of what is sent, and a notice names them. While it writes, the button stops it. The text lands in the box, below what the user has written there, for them to edit. It never commits.
- **AI Git tools (Q842).** Threads read Git freely: the Repositories, status, diffs per Line, history, Line history, branches, pull requests and Checks. Commit, creating a branch, push and opening a pull request are on the [always-ask list](../ai-agent.md#modes), so they ask every time in every mode. So do discard, reset, stash, switch, pull, merge and Publish to… (Q876). Staging and unstaging ask as other writes do, and always when they lose a staged version or settle a conflict. Files on an `ai.exclude` list are left out. The list of every Project that a file lies in counts, and a Project whose settings can't be read keeps all its files. A Project that isn't in the working tree, such as a deleted one in an old commit, has no list that could count.
- **Review with AI** (the Pull request tab's ⋯, or "Review this pull request" in a thread) writes a draft review: comments placed on Lines, each marked "Draft · AI", plus a summary. They sit in the review bar as pending, and nothing is posted until the user presses Submit review. The user can edit or remove each comment first. A comment that fits on no changed Line goes into the summary, and files on the `ai.exclude` list are left out of what is sent.

## Guards

Q843:

- **Discard and reset ask.** "Discard changes to 3 files? This can't be undone." with **Discard** as a danger button, never the default. New files go to the system trash, not away for good.
- **Undo the last commit and Merge into the current branch act at once.** A notice names the commit the branch was at, and its **Undo** goes back there, unless the branch has moved, changes were staged since, or uncommitted work would be lost. Undoing a commit keeps its changes staged. It asks first when the commit is already pushed or other changes are staged; a merge asks first when there are uncommitted changes.
- **Branch names** are typed in the input box at the top of the window, which says why a name can't be used.
- **A rejected push** says that the remote branch has other commits and offers **Pull, then push**. **Force push (with lease)…** is offered only there, asks once more, and runs `--force-with-lease --force-if-includes`, so commits that somebody pushed and this branch never held stay. It's never offered for the branch that the remote itself calls its default, or when the remote names none.
- **Unsaved work before a pull, switch, merge or stash.** If a tab in the Repository has unsaved changes, a dialog lists them and asks, each time: **Save and continue**, **Stash and continue** (saves, stashes those files with the rest, and pops them back after the switch, as Git allows), or **Cancel**. Tabs whose files change on disk reload afterwards.
  For a stash, and for aborting a merge or rebase, only **Save and continue** and **Cancel** are offered. If the stashed changes don't fit the branch switched to, they stay in the newest stash and the app says so. It says so again when the Repository opens the next time and they are still there.
- **A leftover lock.** When a Git command fails on `index.lock`, or was cancelled and left one, a dialog says so. It offers **Remove the lock** only while no Git command of HikariSub runs there, never as the default, and only for the lock it asked about.
- **A tab whose file Git changes** (pull, switch, discard or merge) reloads without asking when it has no unsaved changes.

### Large files and media

Q834:

- **Every file is listed.** Binary files have no diff.
- **Committing a file over 50 MB** asks first: "ep01.mkv is 1.2 GB. Large files slow the repository down for everyone." The choices are **Add to .gitignore**, **Track with Git LFS** (only when git-lfs is installed), **Commit anyway** and **Cancel**.
- **Video is never staged automatically.** Stage all and Commit all leave out video and audio files, and their rows say "Stage all leaves video out". Staging one by hand is allowed.

## Git missing or too old

Q848:

- **The version.** HikariSub needs Git 2.34 or newer.
- **On Windows**, the app ships MinGit with git-lfs. It uses the system Git instead when that is new enough.
- **On Linux and macOS** it uses the system Git.
- **When Git is missing or too old,** the Source control side bar and Settings › Source control › Git show a card: "Git isn't installed" or "Git 2.30 is too old: HikariSub needs 2.34 or newer". The card has **How to install Git** (a page per platform), **Choose git…**, which sets `scm.gitPath`, and **Check again**. The Pull requests side bar shows the same card. Everything else in the app keeps working.
- **Settings shows which Git runs:** "Git 2.47.1 · bundled" or "Git 2.51.0 · /usr/bin/git".

## Trust

Q844, with [Trusted folders](../adr/0030-open-a-folder-as-a-project.md):

- **In a Trusted folder,** Git runs with the user's whole setup: global and system config, credential helpers, the SSH agent, hooks, LFS and signing.
- **In an untrusted folder,** Git runs as `vcs.*` does today: no system config, no hooks, fsmonitor, filters, textconv or external diff, and no transport. The app shows changes, diffs, history and Line history. Staging, commit, pull, push, fetch, switching and stash wait for trust. Their controls are disabled with "Trust this folder to commit", and the bar offers **Trust folder…**.
- **The question** is the same wherever trust is offered: this bar, a pull request's Files, the Project's trust bar, Settings › AI, and the bar of a `.hss` with Lua. "Trust this folder?" names the folder and says what then runs and is used: the Lua in templates and graphs, the Project's scripts, Git's hooks and filters, plugin settings and AI keys. For a home folder or a whole drive it adds that everything in it is trusted too. **Cancel** is the default. Clone's tick for trust says the same under it, once it is on.
- **Plugins' read-only `vcs.refs` and `vcs.show`** stay as they are, untrusted environment included.

## Merge and diff drivers

Q855:

- **The opt-in.** It is a per-Repository choice in Source control's ⋯: **Merge subtitles with HikariSub…**. The dialog shows what it writes and commits:
  - `.gitattributes` lines that name the `hikarisub` drivers for `.hss` and `.ass` files (`merge=hikarisub diff=hikarisub`; [hss.md](../formats/hss.md#git)) and [keep their line endings](#line-endings);
  - this clone's `.git/config` definition of the merge driver, which runs this HikariSub without a window and merges per Line as the [Merge tab](#the-merge-tab) does. On conflicts it leaves Git's markers around the conflicting Lines only.

  The same opt-in also defines a diff driver, so `git diff` in a terminal shows changes per Line. The `.gitattributes` change is committed alone, with the message "Merge subtitle files with HikariSub". If `.gitattributes` already had changes, it isn't committed, and the notice at the end says so. The opt-in waits while a merge or rebase is open. In an AppImage, `.git/config` names the AppImage file itself. The Flatpak doesn't offer the drivers, because Git outside it can't start HikariSub.
- **One-click setup.** A clone whose `.gitattributes` names the driver, but whose `.git/config` doesn't define it (or points at a HikariSub that no longer exists), gets the driver bar: "This repository merges subtitles with HikariSub. Set it up for this clone." with **Set up**. Setup writes only `.git/config`.
- **The Merge tab doesn't need the driver.** It reads the index stages, so conflicts in the app work with or without it.

### Line endings

Git for Windows converts line endings by default, so a checkout, merge or discard could change every line of a subtitle file. Two `.gitattributes` lines stop that:

```
*.ass -text
*.hss text eol=lf linguist-language=HikariSub-Source
```

An `.ass` file keeps the line endings it has. An `.hss` file always has LF, as [its format](../formats/hss.md) says.

- **A new repository** gets the lines from the start.
- **An existing repository** gets them only with the driver opt-in. Its dialog says that Git will stop converting the line endings of subtitle files, and that unchanged files are checked out again. Without the second step, every file Git had converted would show as changed.
- **Only unchanged files are checked out again.** Which ones those are is worked out before `.gitattributes` is written. A changed, staged or untracked file, or one open with unsaved edits, is never touched.
- **What is left is named.** The result lists each file that still has the old line endings and why: it has changes, it has unsaved edits, or it couldn't be replaced.
- **The user's own rules win.** The lines are added to an existing `.gitattributes`. A line that already sets line endings or drivers for these files stays, HikariSub adds nothing against it, and the result names it. A rule for all files, such as `* text=auto`, doesn't count.

## Settings

### Settings › Source control

A new node after Automation (glyph `source-control`). Its sections:

| Section | Row | Key | Default |
| --- | --- | --- | --- |
| Git | Which Git runs, with its version, and the missing card | `scm.gitPath` | empty: find it |
| Fetching | Fetch automatically (every 5 minutes, and when the window gets focus) | `scm.fetchAutomatically` | off |
| Pull requests | Desktop notifications for reviews requested and Checks finished | `scm.notifications` | off |
| Grid | Show source control row marks | `scm.rowMarks` | on |
| Grid | Show Line history on hover | `scm.lineHistoryHover` | on |

None of these can be set by a Project.

### Settings › Accounts

A new node after AI (glyph `account`). It lists one row per Host instance with an Account: the Host's glyph, the instance ("github.com", "git.example.org"), the user name, how it signed in (Device code, Browser or Token), the token's scopes, and **Sign out**. Under the list:

- **Add account ▸** lists GitHub, GitLab, Codeberg and Another host…, which opens [Connect this host](#connect-this-host);
- **Saved hosts** lists the self-hosted instances, with their kind and client ID, plus **Edit…** and **Remove**. Edit changes the kind, the API address and the client ID. It signs the Account out when the old sign-in can't be used any more: another kind, another address, or another app than the one it was made with.

It lists Git Host instances only. AI sign-ins stay in Settings › AI › Providers (Q878). The Accounts node can't be set by a Project.

## Keys

Commands, in the Global context unless marked Grid. All of them are in the command palette, and every key can be changed in Settings › Shortcuts.

| Id | Command | Context | Default |
| --- | --- | --- | --- |
| 5376 | Source control (show or hide the panel) | Global | Ctrl+Alt+G |
| 5377 | Pull requests (show the panel) | Global | none |
| 5378 | Clone repository… | Global | none |
| 5379 | Start a repository | Global | none |
| 5380 | Publish to… | Global | none |
| 5381 | Commit | Global | none (Ctrl+Enter in the commit box) |
| 5382 | Commit and push | Global | none |
| 5383 | Pull | Global | none |
| 5384 | Push | Global | none |
| 5385 | Fetch | Global | none |
| 5386 | Switch branch… | Global | none |
| 5387 | New branch… | Global | none |
| 5388 | Stash changes | Global | none |
| 5389 | Open changes (the current Document's) | Global | none |
| 5390 | Compare rows with… | Global | none |
| 5391 | Next change | Global | Alt+F5 |
| 5392 | Previous change | Global | Shift+Alt+F5 |
| 5393 | Write commit message | Global | none |
| 4561 | Line history… | Grid | none |
| 4562 | Open the review thread | Grid | none |

Every one of these commands has a name that starts with `source_control.`, so the rules for plugins and AI agents cover it. **Commit** with an empty message shows the panel instead.

The next free ids are Global 5394 and Grid 4563. Ctrl+Alt+G, Alt+F5 and Shift+Alt+F5 are free on main at c7902713f. The part that adds each key checks again at its main merge and recounts the rows `hotkeys_tests` and `settings_import` expect.

## Icons

These new roles are drawn on the 16-unit grid ([icons.md](icons.md)), with the gate's icon role check run when they land: `source-control`, `pull-request`, `branch`, `git-commit`, `push`, `pull`, `stash`, `merge-conflict`, `review-comment`, `check-passed`, `check-failed`, `check-running`, `verified`, `account`, `host-github`, `host-gitlab` and `host-forgejo`, `sync` and `merge`. `trust` exists already. The audio `commit` role isn't reused. Each part adds the roles it uses.

## Plugins

Every operation these views use is open to plugins in API v1 (Q831). The list and the permissions are in [ADR 0035](../adr/0035-source-control-is-built-in-and-runs-the-git-cli.md#what-plugins-get). Each part adds its operations to [api.md](../api.md), [plugins.md](../plugins.md#git) and the regenerated API reference, as additions only.

## Implementing

Eleven PR-sized parts. Parts 1, 1w and 6 start at once. After part 1, parts 2, 3 and 7 can run side by side. New strings follow [the translations rule](../localisation.md), and RF reviews each part with a UI against this document and the gate board. Each part with operations adds them to the API reference at its one main merge. `hotkeys.h/.cpp`, `command_names.cpp` and the Settings tree take add-only rows from several parts.

| Part | What | Needs | Done when |
| --- | --- | --- | --- |
| 1. The Git engine | `backends::GitReader` grows into reads and writes, with no UI: finding Git and checking its version (2.34 or newer, `scm.gitPath`); the trusted and untrusted environments; porcelain v2 status with `--branch` and `-z`; log, show, blame, diff texts and index stages; staging through `hash-object` and `update-index --cacheinfo`; commit, branch, switch, merge state, stash, init, clone, fetch, pull and push as cancellable jobs with progress; per-operation network timeouts (stop after 60 s without progress); the `GIT_ASKPASS` and `SSH_ASKPASS` helper and its local channel; finding Repositories and watching them | none | Tests on throwaway repositories made in the test cover each read and write, an untrusted run that refuses a hook (the hook's marker file never appears), a prompt answered through the helper and a cancelled one, a stalled fetch ending at its timeout, a 2.33 Git refused, and nested Repositories found. `vcs.refs` and `vcs.show` behave as before |
| 1w. MinGit on Windows | MinGit and git-lfs in the Windows package, pinned with checksums; preferring a system Git that is 2.34 or newer | none | The installer and the portable zip hold MinGit with git-lfs. On the Winix VM, the app finds the bundled Git with no system Git, finds a system 2.47, and refuses a system 2.30 for the bundled one |
| 2. The Source control side bar | Panel 20; the status bar items; Start a repository; the guards; untrusted mode; the Git missing card; Settings › Source control; keys 5376, 5379, 5381–5388; large files and media; the `vcs.*` writes for plugins (`vcs.write`) | 1 | `hikari_ui` tests drive the panel over a throwaway repository: stage, unstage, commit, amend, undo, switch with an unsaved tab (all three answers), stash, discard (asks; new files go to the trash), the 50 MB question, video left out of Stage all, untrusted locks, and the missing-Git card. RF has the shots in four themes |
| 3. The Changes tab and row marks | The Changes tab with Lines and Raw text, per-Line and per-hunk staging, header sections by key; the row marks, Compare rows with…, Next change and Previous change (5389–5392); the plugin listing unlisted; `vcs.diff` per Line. `.ass` first, with its matching rule; `.hss` after [#859 part 1](../formats/hss.md#parts) | 1; #859 part 1 for `.hss` | Tests diff fixture pairs (added, removed, changed fields, moved, a Style change, Script Info keys) to the expected rows; staging one Line leaves the others unstaged; marks against HEAD and against a tag; the marketplace listing is changed in the official plugins repository |
| 4. Line history | The hover, Line history… (4561), and `vcs.line_history` | 3 | Tests trace a Line across fixture commits with edits, moves and a rename of the file, and stop where it can't be matched |
| 5. The Merge tab and drivers | The Merge tab over index stages; Finish and Abort; the opt-in, the `hikarisub` merge and diff drivers as a windowless HikariSub run, and one-click setup; `vcs.merge_resolve`. The `.hss` driver is [#859 part 7](../formats/hss.md#parts) | 3 | Tests merge fixture triples: changes on one side merge on their own; both-side conflicts, edit and delete, and header keys come up as cards; the driver merges the same triples in a terminal `git merge`; `git diff` uses the diff driver after the opt-in |
| 6. The OAuth app registration wizard | A wizard the owner runs, which walks through registering HikariSub as a public client (no secret) on github.com (OAuth App with device flow), gitlab.com and codeberg.org, with the loopback redirect. It writes the three client IDs into the app's host list | none | The owner has run it; the three client IDs are on main; no secret is asked for or stored |
| 7. Accounts and hosts | Settings › Accounts; device code, browser and token sign-in through `AiSignIn`; tokens in the keychain or the DPAPI store; Connect this host and `hosts.instances`; one host interface with GitHub (REST and GraphQL), GitLab v4 and Forgejo v1; HTTPS prompts answered for signed-in instances; `hosts.*` reads | 1; 6 for the built-in IDs (fake servers until then) | `ai_signin`-style tests against fake GitHub, GitLab and Forgejo servers: each flow, refusals, expiry, sign-out, the probe order and a 401 GitLab, and a push answered with the Account. The token scope lists are checked against each Host. Whether github.com's browser fallback works without a client secret is checked, and if it doesn't, GitHub offers device code and token only |
| 8. Clone, publish and pull requests | Clone repository… (Home, File menu), Publish to…, panel 21 with its sections, badge and refreshing, Create pull request…, Checks and Re-run failed, `#123` links; keys 5377, 5378, 5380; `hosts.*` writes | 2, 7 | Tests against the fake Hosts: clone with progress and Cancel, publish public and private, the four sections and the badge, create with an unpublished branch, Checks from each Host's kinds, Re-run failed hidden without the right |
| 9. The Pull request tab | Conversation, Files by Line, Checks; comments, replies, resolve, suggestions, Submit review; Merge with the allowed methods; Check out; review threads as row marks (4562) | 3, 8; #859 part 1 for `.hss` comments | Tests against the fake Hosts post a Line comment to the right text line, reply, resolve, apply a suggestion as one undo step, submit each review kind, merge with each allowed method, refuse a blocked merge with the Host's reason, and mark rows on the checked-out branch, outdated threads included |
| 10. AI | Write message (5393); the Git tools in threads with the always-ask writes; Review with AI's draft | 2 for Write message, 9 for the review | Tests with the fake sidecar: Write message hidden without a provider and leaving `ai.exclude` files out; each always-ask write asks in Full access; a draft review posts nothing until Submit |

Part 1 keeps the name `GitReader` or renames it as its PR sees fit. `src/backends/git_reader.cpp`, `src/api/vcs_operations.cpp` and [plugins.md](../plugins.md#git) change in part 1 first, and every later part merges them before adding to them.

## Decisions

The owner decided [#1562](https://github.com/altqx/hikari/issues/1562) in five rounds on 2026-12-01:

| Q | Decision |
| --- | --- |
| Q828 | 0.1.0 stable doesn't wait for #1311 (Future); reverses Q790 |
| Q829 | C: beta.7 ships local Git, the Hosts (sign-in, clone, opening a pull request, its status and Checks) and reviewing pull requests in the app |
| Q830 | Every Repository in the Project folder, nested ones too, each shown separately; a single file in a Repository still gets status and marks |
| Q831 | Built in; every operation open to plugins through API v1; the version stays 1 |
| Q832 | GitHub (and Enterprise Server), GitLab (gitlab.com and self-managed), Forgejo (Codeberg and self-hosted); Gitea through Forgejo, untested; no Bitbucket or Azure DevOps |
| Q833 | Subtitle diffs per Line with changed fields and words marked; header sections by key; a Raw text switch |
| Q834 | Every file listed; no diff for binaries; a warning over 50 MB; video never staged automatically |
| Q835 | Write message with the user's AI provider, hidden without one |
| Q836 | Reviewing in the app: the diff by Line, comments with replies and resolve, suggestions, submitting a review, merging with the allowed methods, checking out in one step |
| Q837 | Review threads as Grid row marks on the checked-out branch; the mark opens the thread |
| Q838 | The Source control and Pull requests side bars, the status bar items, Clone repository on Home and in the File menu |
| Q839 | Built-in row marks against HEAD or any ref replace the Git-ref line marks plugin, which is unlisted |
| Q840 | A per-Line merge editor; Lines that don't conflict merge on their own; the merge driver is opt-in per Repository |
| Q841 | The last commit that changed a Line, on hover and in its menu, tracked by Line |
| Q842 | Threads read Git freely; commit, branch, push and opening a pull request ask every time; an AI review is a draft until sent |
| Q843 | Discard and reset ask; force pushes only with lease and never to the default branch; unsaved work is saved or stashed first, as the user chooses each time |
| Q844 | Hooks only in Trusted folders; an untrusted folder shows changes but won't commit, pull or push; `vcs.*` for plugins unchanged |
| Q845 | One Account per Host instance from the remote URL; tokens stored like AI provider keys; Settings › Accounts lists them and signs each out |
| Q846 | Host checks every 5 minutes and on focus; a count badge; desktop notifications off by default; background fetch only when turned on |
| Q847 | The git CLI is the only engine; porcelain v2; network timeouts per operation; trusted folders use the user's Git setup; no libgit2 or gitoxide |
| Q848 | Git 2.34 or newer; MinGit with git-lfs on Windows, preferring a new enough system Git; an install card elsewhere |
| Q849 | GitHub: device flow, then browser; GitLab: device flow, browser before 17.3; Forgejo: browser only; a token always offered with its scopes; reuses `AiSignIn` |
| Q850 | The app registered on github.com, gitlab.com and codeberg.org by the owner through a wizard; self-hosted instances take your own client ID or a token |
| Q851 | Never reads other Git tools' tokens |
| Q852 | HTTPS through `GIT_ASKPASS` after the user's credential helper; SSH through the agent, with prompts in the app |
| Q853 | Connect this host probes `/api/v4/version`, `/api/v1/version`, `/api/v3/meta`, the user confirms, the answer is saved; no host name guessing |
| Q854 | Signing follows the user's Git config; the verified badge comes from the Host |
| Q855 | The merge driver opt-in commits `.gitattributes` and writes this clone's `.git/config`; one-click setup for other clones; a diff driver for terminal `git diff` too |
| Q856 | Start a repository with a suggested `.gitignore`; Publish to… creates the repository on a Host, public or private, and pushes |
| Q857 | Checks listed with status, each opening its log in the browser; Re-run failed when the token allows |
| Q858 | No host issue trackers in beta.7; `#123` still links |

The owner answered the spec's questions on 2026-12-01:

| Q | Decision |
| --- | --- |
| Q874 | The Changes, Merge and Pull request views open as tabs in the Document tab row |
| Q875 | `.ass` Lines match identical Lines in order; between the same matched neighbours, a removed and an added Line are one changed Line when at least two of start, end, style and text are equal |
| Q876 | Discard, reset, stash, switch, pull, merge and Publish to… also always ask the AI; staging asks as other writes do |
| Q877 | Clone's Trust this folder is off by default |
| Q878 | Settings › Accounts lists Git Host instances only; AI sign-ins stay in Settings › AI › Providers |

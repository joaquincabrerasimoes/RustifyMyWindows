# Testing and releasing

How a change gets from the source to the people who use it, and what we mean by the words: **compile**, **paste in the
VM**, **commit**, **tag** and **push**.

| We say | It means | Who sees it |
|---|---|---|
| Compile | Build everything into one installer with `build.ps1` | Only this PC |
| Paste in the VM | Copy that installer to the test virtual machine and try it by hand | Only this PC |
| Commit | Save the work in the local git history | Only this PC, until it is pushed |
| Tag | Name a version. GitHub Actions does it, never by hand | Everyone |
| Push | Send the commits to GitHub. On `main`, a new version is **released** | Everyone |

Compiling, committing and pushing are three decisions: none of them follows from another.

## Testing

What decides is testing by hand in a virtual machine. Rusty Explorer replaces the whole desktop, and the installer
changes the shell and the Task Manager of the PC it runs on, so **never install a test build on the PC you work on**.

### 1. Check

Quick, and enough to know that a change compiles. In the folder of the project:

```powershell
cargo check --release --locked --target-dir target-dev
```

There must be no warnings. `target-dev` is ignored by git, and is needed while the exe in `target` is running. For
changed texts, `.\lang.ps1` in the root says which translations are missing ([translating.md](translating.md)).

How something looks can be seen without installing it: most programs draw themselves to a picture (`--screenshot`,
`--quick-shot <folder>`, `--panel-shot <folder> <content.json>`...).

### 2. Compile

```powershell
.\build.ps1
```

It builds the Open / Save As dialogs, the apps, the plugins, the updater and, last, the installer with all of them
inside. It takes 10 minutes or more. Don't change the sources meanwhile. The result:

- `dist\rustify-my-windows.exe`: the installer, the one to test.
- `dist\release\`: the files of a GitHub release.

`.\build.ps1 -Test` runs the automatic tests of every project too. They are a help, not the test that decides.

The client IDs for signing in to Microsoft and Google are read from environment variables while compiling:
`RMW_MICROSOFT_SECRET_ID`, `RMW_GOOGLE_CLIENT_ID` and `RMW_GOOGLE_CLIENT_SECRET`. Without them everything compiles, and
those plugins ask for a client ID in their settings ([plugins.md](plugins.md#oauth-client-ids)). Never write their
values in the repository.

### 3. Paste in the VM

The virtual machine is a Hyper-V one with a clean or stripped-down Windows (tiny11, for example), because everything has
to start there too. Its *Guest services* must be on, and PowerShell needs administrator rights or the Hyper-V
Administrators group:

```powershell
# once
Enable-VMIntegrationService -VMName '<vm>' -Name 'Guest Service Interface'

# each time
Copy-VMFile -VMName '<vm>' -SourcePath "$PWD\dist\rustify-my-windows.exe" `
  -DestinationPath 'C:\Users\<user>\Desktop\rustify-my-windows.exe' -FileSource Host -Force
```

If it fails with `0x80070020`, the installer is still open in the virtual machine: close it. The name of the Windows
service is translated: `Get-VMIntegrationService -VMName '<vm>'` lists it.

### 4. Try it

In the virtual machine, run the installer over the version that is there, as people will, and try:

- what changed, and what is next to it;
- signing out and in again, and a restart;
- light and dark mode, and another language if texts changed;
- the logs, if something failed: `%LOCALAPPDATA%\RustyExplorer\logs`, or `crash.log` in the settings folder of the app.

A virtual machine has no graphics card, battery or wireless devices of its own. What needs them has to be tried on a
real PC, or the release notes shouldn't promise it.

## Releasing

### 1. Versions and changelog

- Each project that changed gets a new version in its `Cargo.toml` **and** `Cargo.lock`; a plugin also in `plugin.ini`.
  A change in `shared/` or `plugins/sdk/` counts for every project that includes it.
- The installer always gets one, and `updater/` the same as the installer. **The installer's version is the version of
  the release.**
- The tables in the root `README.md` have the new versions.
- In `CHANGELOG.md`, `## Next version` becomes `## <installer version> (<date>)`, for example
  `## 0.10.0-beta (29 December 2026)`. That section is the release notes, so it is written for users. Without it the
  release fails.

Then compile and test once more: what is released must be what was tested.

### 2. Commit

A commit saves the work in the history of this PC. Nothing is published, and it can still be changed.

```powershell
git status
git diff HEAD          # and read the new files: the repository is public
git add -A
git commit
```

Before it, make sure there is nothing in it that shouldn't be public:

- passwords, keys, client IDs or secrets;
- names, email addresses, paths with a user name, or screenshots and logs with somebody's data;
- code or pictures whose license doesn't allow them here. The project is GPL-3.0, and nothing of Microsoft's is shipped.

The message of a release says the versions and what is new, for example `Rusty Explorer 0.7.0-beta, installer
0.10.0-beta: desktop icons where Windows has them`. Commit with the git identity of the owner, with GitHub's `noreply`
address, and without co-author lines or notes of the tools that were used.

### 3. Push

A push sends the commits to GitHub, where anybody can read and copy them. **Treat it as final**: removing something
later doesn't take it back from who has it.

```powershell
git switch main
git merge --ff-only <branch>
git push origin main
```

- A push to **`main`** starts `.github/workflows/build.yml`. It runs `build.ps1` on GitHub and, if the installer's version
  has no release yet, **publishes it**. So don't push a new installer version to `main` before it is ready.
- With a version that was already released, it only builds.
- A push to another branch publishes its commits, but builds and releases nothing. A pull request builds the installer
  without releasing it.

GitHub compiles with its own client IDs, the repository's secrets with the same three names.

### 4. Tag

A tag is the name of a version, stuck to the commit it was made from. **Nobody makes or pushes them by hand**:
`.github/scripts/release.sh` does, together with the two releases of each version:

| Tag | Release |
|---|---|
| `rustify-my-windows-v<version>` | The update files: every app and plugin on its own, and `packages.json`. Installed copies look for this name, so it must never change |
| `v<version>` | Only the installer, for people to download. The one marked as *Latest* |
| `online-installer-v<version>` | The online installer, with a version of its own. **This one is made by hand**, see below |

So "commit, tag and push" is: commit, push to `main`, and let GitHub build, tag and release.

**The online installer** (`online/`) gets the newest release by itself, so a release of the apps doesn't need a new one.
It is built and released only when somebody pushes its tag, which has to be the version in `online/Cargo.toml`:

```powershell
.\build.ps1 -Online     # to try it first: dist\online\rustify-my-windows-online.exe
git tag online-installer-v1.0.0
git push origin online-installer-v1.0.0
```

A new one is needed only when something in `online/` (or in `shared/`, for it) changes: then its `Cargo.toml`, `Cargo.lock` and the
link in the `README.md` get the new version. Copies of it stay around for years, so what it reads of a release must stay as it
is; `online/src/get.rs` says what that is.

### 5. Check the release

```powershell
gh run watch            # the build on GitHub
gh release list -L 4    # the two releases of the version
```

- Both releases are there, and `v<version>` is the *Latest*.
- Its installer downloads and opens in the virtual machine.
- An installed copy of the version before finds the update (Control Panel > Rustify My Windows > Updates).

### If something goes wrong

- **The build or the release failed on GitHub**: fix it and push again, or run the job again. A release that was left half
  way is a draft that nobody sees, and the next run makes it again. The version stays the same.
- **The released version has a bug**: release a new one with a higher version. Never replace the files of a release or use its
  version again: installed copies compare versions, so who has the bad one wouldn't get the fix, and they never go back to
  an older one.

# ADR-0003: Build cache and automatic cleanup

Status: accepted (2026-12-12).

## Context

sorcar is built in many git worktrees at once: Orca worktrees, SO run worktrees (`<name>-worktrees/<run>`)
and the main checkout. Each had its own `target/` of 5-22 GB (about 130 GB in total), every worktree
compiled gpui and the SO crates again, and some agent briefs pointed `CARGO_TARGET_DIR` at `/tmp`,
a 3.8 GB tmpfs on a machine with 7.7 GB of RAM.

## Decision

1. **sccache, wired in the committed `.cargo/config.toml`**, so every worktree and SO run picks it up
   with no setup:
   - `build.rustc-wrapper = "sccache"`;
   - `[env] SCCACHE_BASEDIRS = { value = "", relative = true }` resolves to the checkout root, so
     sccache strips it before hashing. Crates whose rustc arguments carry `OUT_DIR` (anything with a
     build script) then hit the same entries from every worktree. Measured: 81% hits across two
     checkouts without it, 100% with it;
   - `SCCACHE_CACHE_SIZE = "20G"` (an LRU that sccache enforces itself; the environment wins).
   - Dependencies are built without debug info (`[profile.dev.package."*"] debug = false`), which
     shrinks every `target/` and the cache.
   - CI installs sccache next to cargo-deny and cargo-nextest.
2. **`cargo xtask clean-builds`** removes the `target/` of every worktree (from `git worktree list`)
   that is idle (nothing inside it modified and no git activity for `SORCAR_CLEAN_IDLE_HOURS`, default
   6), and the leftovers of removed worktrees. It prunes the shared target caches
   (`SORCAR_SHARED_TARGET_DIRS` plus `~/.cache/cargo-target/wt`, one entry per `CACHEDIR.TAG` dir),
   oldest idle entry first, down to `SORCAR_BUILD_CACHE_CAP_GB` (default 40). `--dry-run` only reports.
   A directory is never removed when any of these is true:
   - a process has its cwd, an open file or a mapped file under it or its worktree (`/proc`; on
     systems without `/proc` nothing is removed);
   - cargo holds one of its build locks (`.cargo-lock`, `.cargo-build-lock`, `.cargo-artifact-lock`);
   - a live Orca worker owns the worktree or its `-worktrees/*` family;
   - an active SO run owns it.

   The checks are made again just before each deletion. Only one cleanup runs at a time.
3. **Runs automatically**:
   - `cargo xtask install-hooks` adds `post-merge` and `post-checkout` hooks, which start the
     systemd unit (or a background, niced `clean-builds`). They never fail the git command.
   - `cargo xtask install-cleanup-timer` copies the xtask binary to `~/.local/share/sorcar/xtask` and
     installs `sorcar-clean-builds.{service,timer}`: hourly, `Nice=19`, idle I/O, and it passes on the
     `SORCAR_*` variables set when it is installed.
4. **Orca worktree hooks** (`orca.yaml`): `setup` sets `core.hooksPath` and warns when sccache is
   missing. `archive` runs `disk-clean worktree "$ORCA_WORKTREE_PATH"` (agent-home) so an archived
   worktree drops its build output at once.
5. **No build output in temp dirs**: the gate's first step, `build-env`, fails when cargo's target or
   build directory resolves under `/tmp`, `/var/tmp` or the OS temp dir. Agents keep the default
   `target/`; the cache is shared through sccache, not through `CARGO_TARGET_DIR`.

## Alternatives rejected

- **One shared `CARGO_TARGET_DIR` per branch family.** Cargo locks the whole build directory
  (fine-grained locking is still unstable), so parallel worktree builds and `cargo nextest` runs
  would queue behind each other. Path dependencies inside the workspace are hashed relative to the
  workspace, so two branches would overwrite each other's workspace-crate artifacts and rebuild on
  every switch.
- **Documentation only.** Briefs drifted (`/tmp` targets), so the rules are enforced: config, gate
  step, hooks and timer.

## Consequences

- Building needs `sccache` on `PATH` (`mise use -g sccache` or `cargo install sccache --locked`).
- Workspace crates are compiled incrementally and so are not cached. They rebuild per worktree,
  which is cheap next to gpui.
- An idle worktree loses its `target/` after 6 hours. The next build relinks from the sccache cache
  instead of recompiling the dependencies.
- `~/.local/bin/cargo-target-prune` stays the tool for the user's own cache in
  `~/.cache/cargo-target` (old incremental sessions). `clean-builds` reuses its safety ideas (cargo
  locks, `CACHEDIR.TAG`, the process checks) for whole target dirs.

- sccache runs `rustc` in its server process, not under the client's cargo, so a memory guard
  that freezes process trees has to treat the sccache server as the build root. Otherwise a frozen
  compile job stalls every worktree's build. agent-home's `mem-guard` does this, and it resumes
  frozen builds one at a time when they are what holds the memory.

## WSL disk (user action)

On WSL 2 the Linux filesystem lives in one `ext4.vhdx` on the Windows drive. That file grows but
never shrinks on its own, so space freed inside WSL (by this cleanup or anything else) only returns
to Windows after compaction. The user does this once from an Administrator PowerShell:
`wsl --shutdown`, then `compact vdisk` in diskpart, or `Optimize-VHD`. To keep it from happening
again:

- enable sparse mode: `wsl --manage <distro> --set-sparse true`;
- run `sudo fstrim -av` now and then, so freed blocks are handed back.

These are user actions. The timer does not run them, because `wsl --shutdown` stops every agent.

# M0 codebase quality: audit notes, open questions, work split

Audit of commit `01c1e6a` (2026-12-12). The specs are in [quality.toml](quality.toml) (QUAL-001..054).
This file holds the evidence behind them, the open questions (each with a recommended answer),
and the proposed work split. Numbers come from static reads of `crates/`, `cargo metadata`, and
the logs of PR #1 run 48951093489. The workspace was not rebuilt locally, because the machine was
memory-limited.

## 1. Architecture and Rust practice

**Crate graph** (normal dependencies between workspace crates; the SO crates come from git):

```
sorcar-core ── sorcar-git ── sorcar-workspace-rpc ─┐
     │                                            ├─ sorcar-runtime ── sorcar-cli, sorcar-app
     ├──── sorcar-orchestration ─ orch-rpc ───────┤
sorcar-so ─ sorcar-agents ──────── agents-rpc ────┤
sorcar-terminal ── terminal-rpc ──────────────────┘
sorcar-terminal ── sorcar-ptyd
sorcar-ui (gpui) ── sorcar-core, sorcar-git, sorcar-terminal  (no runtime/rpc dependency)
sorcar-orchestration ── so-supervisor, so-core directly (bypasses sorcar-so)
```

| crate | LOC | pub fn | pub types | pub fields |
|---|---|---|---|---|
| sorcar-ui | 13.1k | 277 | 95 | 125 |
| sorcar-orchestration | 10.3k | 119 | 73 | 309 |
| sorcar-terminal | 10.0k | 117 | 61 | 109 |
| sorcar-agents | 9.2k | 168 | 65 | 178 |
| sorcar-git | 4.9k | 53 | 39 | 92 |
| sorcar-cli | 4.1k | 30 | 9 | 30 |
| sorcar-rpc | 3.5k | 65 | 24 | 29 |
| sorcar-core | 2.4k | 46 | 11 | 14 |
| others (rpc crates, so, ptyd, runtime, app) | 0.3-1.7k each | 0-63 | ≤6 | ≤9 |

Findings (each one becomes a QUAL feature):

- **Two SO adapters.** `sorcar-orchestration/src/so_backend.rs` (582 lines at the audit) wrapped `SupervisorClient` again, with its own `SoError` (`backend.rs:20`) and `SoEvent` (`backend.rs:294`), next to `sorcar-so` (`error.rs:8`, `connection.rs:41`). The result is two reconnect paths and two error mappings. → QUAL-001.
- **Duplicated concepts.** The audit found three `ErrorCode` enums (`sorcar-core/src/error.rs:6`, `sorcar-rpc/src/proto.rs:14`, `sorcar-terminal/src/protocol/messages.rs:299`). The ptyd protocol had its own `Endpoint` and `Listener` in `sorcar-terminal/src/protocol/transport.rs`, now shared with runtime RPC through `sorcar-rpc/src/transport/local.rs`. Both protocols define `Request` and `Response`. There are two `SpawnSpec` types. → QUAL-002, QUAL-003.
- **Stringly-typed IDs.** 74 `pub *_id: String` fields; only `ProjectId` and `WorkspaceId` are newtypes (`sorcar-core/src/types.rs:16,72`). The worst files are `sorcar-orchestration/src/engine/types.rs` (22) and `model.rs` (18). → QUAL-004.
- **The UI bypasses the runtime.** `sorcar-ui` calls `sorcar-git` directly (`views/shell/content.rs:433,466`, `views/shell/sidebar_wiring.rs:138`), so UI and CLI have different code paths for the same action. It also does so synchronously on the UI thread. `model/files/listing.rs:271` spawns `git` itself. → QUAL-005, QUAL-006, Q6.
- **Two SQLite layers.** `sorcar-agents/src/store/mod.rs` (then a single file, lines 35-113) opened `chats.db` with `CREATE TABLE IF NOT EXISTS` and no schema version. It wraps a `std::sync::Mutex<Connection>` that async services call directly. → QUAL-008.
- **Several tokio runtimes in the app process** (`sorcar-app/src/runtime.rs:19`, `sorcar-ui-model/src/model/terminal/host.rs:74`). → QUAL-007.
- **Errors are swallowed.** There are 105 `let _ =` and 19 `Err(_) =>` in non-test code. For example, `content.rs:436-442` shows an empty diff when git fails, and `content.rs:467` hides source control when status fails. There are 14 `Result<_, String>` APIs. → QUAL-009.
- **Unwrap-like escapes** are covered: clippy denies `unwrap_used`/`expect_used`/`panic` (`Cargo.toml:62-71`). There are 10 redundant `#[allow(clippy::unwrap_used, ...)]` on test modules (`clippy.toml:1-2` already allows them), and 2 `#[allow(dead_code)]` (`sorcar-git/src/lib.rs:20`, `so_backend.rs:171`). → QUAL-010, QUAL-011, QUAL-032.
- **Oversized modules.** No file is over 600 lines, but 16 `src/` files are between 510 and 595 lines (`sorcar-ui-model/src/model/keymap.rs` has 595). That suggests splitting just to pass the cap; there is no function-length cap. `Shell` has 41 fields (`views/shell/mod.rs:109`). → QUAL-010, QUAL-023.
- **Public API surface** is not limited: no `unreachable_pub`, and `sorcar-ui` exports 28 modules. → QUAL-010.
- **Test-only code in production paths** is gated correctly (`#[cfg(any(test, feature = "test-fake"))]`, `sorcar-orchestration/src/lib.rs:11`). The feature names differ, though: `test-fake` vs `test-support`. → QUAL-011.
- **The view-model layer** (6.3k lines at the audit) was inside the GPUI crate, so its tests compiled GPUI. → QUAL-012.

## 2. UI/UX

**Views in sorcar-ui** (`crates/sorcar-ui/src/views`): shell (`mod.rs`, `render.rs`, `content.rs`, `actions.rs`, `sidebar_wiring.rs`, `prompt_input.rs`, `listing.rs`), sidebar, pane (tab strip and drag), palette (command palette and quick open), editor, diff, source_control, terminal_slot and terminal_ptyd, status_bar, keys.

**Ad-hoc widgets.** Two private `fn button` (`editor/render.rs:173`, `source_control.rs:263`). Four separate text inputs implement `EntityInputHandler` (`palette.rs:155`, `editor/mod.rs:286`, `source_control.rs:301` CommitMessageInput, `shell/prompt_input.rs:78` InlineTextInput). `text_panel` sits in the editor. Prompt buttons are in `sidebar.rs:282`. 25 colour literals bypass `model/shell/theme.rs:22` `Palette`, so light mode is broken for the status bar, panes, terminal, sidebar and palette.

**Candidate components** (Orca's `src/renderer/src/components/ui` has about 70 primitives): Button/IconButton, TextInput (one IME-aware input), TextArea, ListRow/TreeRow, SectionHeader, TabStrip, Badge/StatusDot, Tooltip, ContextMenu/DropdownMenu, Dialog/Prompt, Toast, ScrollArea/VirtualList, SplitHandle, StatusBarSegment, KeyHint. → QUAL-021, QUAL-022.

**Layout.** sorcar has left sidebar, panes with tabs, right sidebar (explorer and source control) and a fixed status bar. Orca's `app-shell/AppWorkspaceShell.tsx` adds a titlebar strip, an app rail (pages), a right-sidebar activity bar (checks, ports, file explorer, source control) and a segmented status bar (accounts, attention, git blame, host connections). → QUAL-023.

**Flows compared with Orca** (`tests/e2e/golden-journeys`):

| flow | Orca | sorcar today | gap that matters |
|---|---|---|---|
| create workspace | new-workspace composer: project selection, branch/base search, smart name, setup script, run target | inline sidebar prompt with a name only; synchronous worktree create | no base-ref picker, no progress or error surface, UI thread blocks |
| open terminal | tab-bar "+" menu, quick commands, agent launch | terminal tab via keymap or palette | no new-tab menu (M1 timeline tab needs it), no agent launch from the tab bar |
| edit + commit | file open/edit/save, source-control commit, open diff golden journeys | editor, stage, commit message, commit exist | errors shown as empty views; no golden journey test |
| chat | native-chat (composer, conversation, cards) | none in the UI (headless sorcar-agents only) | whole view missing (M1) |
| orchestrate | orchestration setup, task page, workspace board | none in the UI (headless engine and CLI only) | board and agent tree missing (M1) |

→ QUAL-024 (journeys; chat and orchestrate stay planned for M1).

## 3. Rules only in prose

| rule | where | check proposed |
|---|---|---|
| SupervisorClient only, no embedded supervisor | CONTEXT.md:10, ADR-0001:8 | metadata: so-harness/so-testkit dev-only (QUAL-031) |
| pinned toolchain, edition 2024 | ADR-0001:7 | manifest step (QUAL-031) |
| SO deps pinned by rev | ADR-0001:8 | manifest step (QUAL-031) |
| three-OS CI | ADR-0001:10 | ci-policy step (QUAL-031) |
| sccache wired, deps without debug info | ADR-0003:15-22 | manifest step (QUAL-031) |
| engine never imports so_core | sorcar-orchestration/src/backend.rs:4, crates/sorcar-orchestration/DESIGN.md:31 | layering path check (QUAL-031) |
| lock order store → sessions → operator | sorcar-orchestration/src/engine/mod.rs:9 | ordered mutex in debug (QUAL-014) |
| core never runs git; only sorcar-git runs git | sorcar-core/src/lib.rs:5 | process-spawn step (QUAL-005) |
| callers must not change the schema | sorcar-core/src/store/mod.rs:58 | sql step (QUAL-008) |
| view models stay GPUI-free | sorcar-ui-model/src/model/mod.rs | crate split and layering (QUAL-012) |
| chrono only through so-core | deny.toml:11 (false today) | deny-ignore test (QUAL-013) |
| oracle parity for pure units | ADR-0001:9, schema.rs:33 | features check (QUAL-045) |
| test output never in /tmp | sorcar-so/src/testing/build.rs:3 | covered by build-env only for cargo; extend build-env to the test-support build dir |
| hooks never fail git | ADR-0003:40 | existing hooks tests; keep |
| reference clones read-only | README.md:34, CONTEXT.md:9 | not checkable in this repo: keep as information, mark `<!-- not a rule -->` |

**Prose to delete or generate** (it restates code or a check): the gate step list in README.md:15-17 and ADR-0001:11 (generate it from `cargo xtask ci --list`, QUAL-032). The 10 `allow(clippy::unwrap_used/expect_used)` on test modules. The `Schema: see task brief / CONTEXT.md` headers in features/*.toml (point to `xtask/src/features/schema.rs`). ADR-0003 item 5 restates `build_env.rs` (keep the decision, drop the mechanics).

## 4. Tests

**Test inventory** (static count of `#[test]`, `#[tokio::test]` and `#[gpui::test]`; nextest reported 757 tests in 59 binaries):

| crate | unit (src) | integration (tests/) | e2e | gpui | test binaries |
|---|---|---|---|---|---|
| sorcar-ui | 143 | 0 | 0 | 26 (of the unit) | lib |
| sorcar-agents | 0 | 139 | 0 | 0 | 14 |
| sorcar-git | 86 | 0 | 0 | 0 | lib |
| sorcar-orchestration | 86 | 0 | 15 | 0 | 2 |
| sorcar-terminal | 51 | 43 | 0 | 0 | 6 |
| sorcar-cli | 18 | 13 | 16 | 0 | 4 |
| sorcar-core | 20 | 0 | 0 | 0 | lib |
| rpc crates (agents/orch/terminal/workspace) | 2 | 33 | 0 | 0 | 7 |
| sorcar-rpc / runtime / so / ptyd / app | 4 | 40 | 0 | 0 | 8 |
| xtask | 58 | 0 | 0 | 0 | bin |

**Runtimes from PR #1.** On Linux, nextest ran 234/757 tests in 49.9 s before fail-fast stopped it. On macOS it ran 52/756 in 103 s. The slowest tests are all in the sorcar-agents SO-backed account suite: `acct_canary.rs:21`, `acct_manage.rs:26,100,160` took 33-34 s each on Linux and 98 s on macOS. They look like a fixed wait inside SO routing (to be confirmed by QUAL-042). Next come `acct_013` at 6.8 s and `chat_006` at 6.3 s, then `cli_011_*` e2e at about 1.8 s each. Compiling the tests took 2m11s on Linux and 5m22s on macOS, cold.

**Missing layers.** There are no UI golden journeys (QUAL-024) and no doctests in the gate (QUAL-043). There are no oracle recordings: 45 oracle features, 41 of them done (QUAL-045). There is no nextest config (QUAL-040). Tests are not hermetic: they depend on the ambient git identity and on GIT_DIR (QUAL-041).

**rust-anything recordings.** Good first candidates are the pure functions under Orca `src/shared/*`. Each needs only node, no Electron:
GIT-001..004, 008, 012, 014 (git status/diff parsers), WS-003 (naming), TERM-007, 012, 016, 017, 020 (OSC/status/title), UI-002, 004, 005, 007, 013 (layout and keybinding normalisation), EDIT-008, 010, 011 (file filter, quick open, text search), CHAT-008, 014, 017, ACCT-007 (labels), CLI-003..005, 009 (arg parsing in `src/cli`).
Harder: ORCH-002, 003, 011, 022, 023 (`src/main/runtime/orchestration/db` needs SQLite fixtures), TERM-002/003 (local-pty spawn env, platform-specific) and TERM-022 (headless xterm emulator: record VT input → screen text).
Setup: node 24 and pnpm 12 (`refs/orca/package.json`), `pnpm install --frozen-lockfile --ignore-scripts` in an Orca checkout pinned by SHA, `pnpm --filter @orca/process-host build`, and `npm i -g rust-anything`. Each unit then goes through `rust-anything bridge` → `record` → a committed `parity/<ID>/cases.jsonl` → a pure-Rust replay test in the owning crate. CI only needs node in the path-filtered parity job (QUAL-046).

## 5. CI

**PR #1 run 48951093489** (cold; every job failed):

| job | total | setup (checkout, toolchain, apt, tools, cache) | gate start → clippy done | deny | test build | tests | failure |
|---|---|---|---|---|---|---|---|
| ubuntu | 5m50s | 53 s (apt 31 s) | 1m48s | 2 s | 2m11s | 50 s (stopped) | git_008: no author identity |
| macos | 13m11s | 20 s | 5m17s | 16 s | 5m22s | 103 s (stopped) | acct_001 sign-in state; three tests over 98 s |
| windows | 5m51s | 39 s | 5m07s (failed) | – | – | – | clippy, `sorcar-ui-model/src/model/shell/onboarding.rs:65` |

Cache: rust-cache reported "No cache found" on all three runners, and with `cache-on-failure` off a failed run never saves, so every red run starts cold. sccache has no shared backend in CI and prints no stats. Hit rate: 0% everywhere. cargo-deny printed 43 duplicate-version warnings (about 7k log lines).

**Proposed gate design** (QUAL-050..054):

1. **lint** (ubuntu, about 3 min warm): fmt, clippy (host, plus Windows target for the headless crates), deny `--hide-inclusion-graph`, and the static xtask steps (features, lint-size, layering, manifest, ci-policy, rules, doc-refs, dup-types).
2. **test-linux** (ubuntu, parallel with lint): nextest `--profile ci`, plus doctests and JUnit upload.
3. **test-macos, test-windows**: `needs: lint`, skipped on draft PRs, run on `ready_for_review`, synchronize of non-drafts, and merge_group/main.
4. **parity** (ubuntu, path-filtered): rust-anything record and diff.
5. **ci-ok**: needs all jobs and is the single required check.

Draft gate: lint and test-linux. Ready gate: adds macOS, Windows and parity (when touched). Merge gate: merge_group, or a push to main if no merge queue, runs everything again. `paths-ignore` covers docs/adr, `features/*.md` and the root markdown. Concurrency already cancels superseded PR runs (`ci.yml:9-11`); keep that. Fail-fast ordering: cheap static steps first inside lint. macOS and Windows wait for lint, so a clippy error costs about 3 Linux minutes instead of 2×5 minutes of macOS and Windows time.

Cost: the repository is public, so standard GitHub-hosted runners (including macOS) cost no minutes. The limits are wall-clock time and concurrent jobs. macOS is the long pole (about 13 min cold). With rust-cache and sccache warm, the expected times are ubuntu about 4 min and macOS about 6-7 min.

## Open questions

1. **Merge queue or branch protection?** The repository is owned by a personal account (`gh api users/datamonsterr`: User), and main has no protection or ruleset. GitHub's merge queue page does not say which accounts may use it; as I recall, it is limited to organisation-owned repositories (not verified). **Rec:** add a ruleset on main now: require a PR, require `ci-ok`, require the branch to be up to date. Add `merge_group` to the workflow anyway (it does no harm). Move the repository to an organisation only if the up-to-date rule makes rebases painful.
2. **Which jobs run on drafts?** **Rec:** lint and test-linux only; macOS, Windows and parity from `ready_for_review` on.
3. **Should the pre-push hook keep running the full gate?** On this 7.7 GB machine at `-j 2` it takes many minutes, and on 2026-12-12 it ran tests with the hook's GIT_DIR. **Rec:** pre-push runs `cargo xtask ci --fast` (fmt, clippy, static steps, the tests of changed crates) with `GIT_*` cleared, and CI runs the full gate. QUAL-041 makes the tests safe regardless.
4. **What test pyramid ratios?** **Rec:** no hard ratio. Instead: every library crate has unit tests; every RPC module has at least one integration test through `sorcar-runtime`; each core UI flow has one golden journey; e2e tests (real binaries or a real SO supervisor) stay at ≤15% of tests and ≤25% of nextest time, reported by `cargo xtask test-report` and reviewed per milestone, not gated.
5. **Where does the component library live?** **Decided:** `sorcar-ui-kit` owns GPUI primitives and theme tokens, with dependencies restricted to GPUI crates. `sorcar-ui-model` owns the GPUI-free model layer. `sorcar-ui` owns app views and retains the `sorcar_ui::model` compatibility exports.
6. **Should the UI go through the runtime (RPC) like the CLI?** **Rec:** yes for every mutation (workspace create/remove, git stage/commit, terminal create), using an in-process runtime client, so UI and CLI share one path and one set of tests. Reads used for rendering (status, diff) can stay direct in M0, provided they run on background executors (QUAL-006).
7. **Where do typed IDs live, and does the wire format change?** **Rec:** `sorcar-core::ids`, `#[serde(transparent)]`, so the wire format stays the same. RPC DTOs convert at the boundary.
8. **Should orchestration move its SO backend into sorcar-so?** **Rec:** yes. `sorcar-orchestration` keeps its `SoBackend` trait (the engine stays SO-neutral), and the implementation moves to `sorcar-so` on top of `SoConnection`, so reconnects and error codes exist once.
9. **How is Orca pinned for oracle recordings?** **Rec:** `parity/orca.lock` with the SHA, a shallow fetch in the CI parity job, and committed `cases.jsonl`, so replay tests need no node. Refresh recordings only when the SHA is bumped.
10. **One SQLite file or two?** **Rec:** keep `sorcar.db` and `chats.db` (separate writers, separate WAL), but both go through sorcar-core's migration runner with their own `user_version`.
11. **Which new lints, and how to treat existing offenders?** **Rec:** `unreachable_pub`, `clippy::too_many_lines` (100), `clippy::allow_attributes_without_reason` and `clippy::allow_attributes` (forcing `#[expect(..., reason)]`). Existing offenders get `#[expect]` with a reason in the same PR, so no allowlist file is needed for lints.
12. **Keep the 600-line file cap?** **Rec:** keep 600 and add the 100-line function cap. Do not lower the file cap, because files would just be cut again at the new number.
13. **How should cargo-deny's `multiple-versions` noise be handled?** **Rec:** keep `warn`, but pass `--hide-inclusion-graph` in the gate. A weekly scheduled job prints the full graph.
14. **Where do prose rules get registered?** **Rec:** `docs/rules.toml` (id, source, check), with `<!-- not a rule -->` markers for informational sentences. Inline markers in every ADR are harder to review.
15. **How can Windows-only clippy errors be caught before push?** **Rec:** the lint job runs clippy for `x86_64-pc-windows-gnu` on the headless crates. gpui's Windows backend may not cross-check on Linux, so `sorcar-ui`, `sorcar-ui-kit`, and `sorcar-app` use the native Windows job. If the cross-check proves flaky, drop it and rely on the ready gate.

## Proposed work split

Six workers. Each owns its files exclusively; changes outside them go through the owning worker.

| # | worker | owns | features | depends on |
|---|---|---|---|---|
| W1 | CI pipeline | `.github/workflows/ci.yml`, `.config/nextest.toml`, `xtask/src/ci.rs` (step list, `--only/--skip/--list/--fast`), `.githooks/pre-push`, `deny.toml` | QUAL-040, 043, 050 (policy step in a new `xtask/src/policy/`), 051, 052, 053, 054 | none (first) |
| W2 | Test hermeticity and speed | `crates/*/tests/**`, `crates/sorcar-so/src/testing/**`, `crates/sorcar-git/src/test_repo.rs`, test modules in `src/**/tests*.rs` | QUAL-041, 042, 044 (merge tests/*.rs into tests/it per crate), 047 | W1 (nextest profile and groups) |
| W3 | Static rule checks | new `xtask/src/{manifest,dup_types,typed_ids,spawn,sql,errors,doc_refs,rules,components_check,theme_check,flaky}.rs`, `xtask/allow/**`, `xtask/src/layering.rs`, `xtask/src/features/**`, `docs/rules.toml`, README/ADR/CONTEXT prose edits | QUAL-002, 005 (check), 010, 011, 013, 030, 031, 032, 045 (features check); each lands with an allowlist of today's violations so main stays green | W1 (registering steps in `ci.rs`) |
| W4 | SO adapter, IDs, stores | `crates/sorcar-so/**`, `crates/sorcar-orchestration/src/{backend,so_backend,engine/**,model,dag}.rs`, `crates/sorcar-core/src/{ids,store/**}`, `crates/sorcar-agents/src/store/**`, the `*-rpc` crates' DTO conversions | QUAL-001, 004, 008, 014; shrinks W3's dup-types/typed-ids/sql allowlists | W3 (checks exist) |
| W5 | UI kit, models, flows | `crates/sorcar-ui/**`, new `crates/sorcar-ui-kit`, new `crates/sorcar-ui-model`, `crates/sorcar-app/**` | QUAL-006, 007, 009 (UI part), 012, 020, 021, 022, 023, 024; QUAL-005 fix (`model/files/listing.rs:271`) | W3 (theme and component checks), W1; independent of W4 |
| W6 | Oracle parity | `parity/**`, `.github/workflows/parity.yml`, the `*_oracle_replay` tests in the owning crates (test files only) | QUAL-046, then recordings for the src/shared units listed in section 4 | W1 (gate jobs), W3 (QUAL-045 check) |

Order: W1, then W2, W3 and W6 in parallel, then W4 and W5 in parallel. QUAL-003 (one IPC transport) is p2 and stays unassigned until W4 finishes; it touches `sorcar-terminal` and `sorcar-ptyd`, which no worker owns in this round.

## W5 UI foundation

The M0 gallery covers the primitives used in existing views. Orca's button, input, dialog, command list, tabs, badge, and toast surfaces informed the component set. The shared input backs shell prompts, the palette, the commit message, chat, and board replies. The editor keeps the input handler tied to its document model.

`cargo xtask layering` checks the model graph and the kit dependency boundary. The `theme` and `components` steps check desktop source usage. GPUI tests exercise the input and button, inspect light shell paint output, and render the fixture registry in both themes. Open the gallery with `cargo run -p sorcar-app --example component_gallery`.

## Decisions (2026-12-12)

- User: Q1 ruleset on main now (PR required, required check `ci-ok`, up to date; workflow also listens to `merge_group`). Q3 pre-push runs `cargo xtask ci --fast` with `GIT_*` cleared; CI runs the full gate. Q5 new crates `sorcar-ui-kit` and `sorcar-ui-model`. Q6 all UI mutations go through an in-process runtime client; rendering reads stay direct on background executors.
- Coordinator, following the recommendations: Q2, Q4, Q7-Q15 as recommended above.

### Update (2026-12-12): collect all failures, do not stop early

User decision, replaces the fail-fast ordering above. One CI round must report every failure so they can be fixed at once:
- `cargo xtask ci` runs all steps even after one fails and ends with a summary of every failed step; `--fast` keeps the same behaviour.
- nextest: `--no-fail-fast` in every profile used by CI and the gate; JUnit output; the failing tests listed in `$GITHUB_STEP_SUMMARY`.
- Workflow: `fail-fast: false` on every matrix; lint, test and the 3 OS jobs start in parallel (macOS and Windows no longer wait for lint); tests split with nextest partitions (`--partition count:i/N`) where it shortens wall time; build once per OS and share the test archive (`cargo nextest archive`) across partitions.
- `ci-ok` aggregates all jobs and fails if any failed, after all of them finish.
- Cost stays low with path filters, concurrency cancellation of superseded runs, caching and job timeouts, not by early exit.

## Published v1 / M0 closeout (2026-12-13)

Draft CI passed Linux lint and 699 unit tests. macOS, Windows, and parity were skipped ([Draft CI run 49074470791](https://github.com/datamonsterr/sorcar/actions/runs/49074470791)). Ready CI passed on Linux, macOS, and Windows and re-recorded 41 oracle units ([Ready CI run 49076661326](https://github.com/datamonsterr/sorcar/actions/runs/49076661326)). Main CI was also all green ([Main CI run 49081750994](https://github.com/datamonsterr/sorcar/actions/runs/49081750994)). The docs-only release PR preserved `ci-ok` ([Release PR run 49079531357](https://github.com/datamonsterr/sorcar/actions/runs/49079531357)).

Release-plz tagged exactly `v0.1.0` at `f59484b7babfa3977cb16f72b5cb239617293d19` and drafted the changelog release ([Release workflow run 49080554705](https://github.com/datamonsterr/sorcar/actions/runs/49080554705)). The tagged workflow passed all five archive targets, four desktop build jobs, the version/tag/changelog gate, and the host ([Tagged release workflow run 49080582867](https://github.com/datamonsterr/sorcar/actions/runs/49080582867)). The public v0.1.0 release was published at 07:33:58 UTC on December 13, 2026 ([Public v0.1.0 release](https://github.com/datamonsterr/sorcar/releases/tag/v0.1.0)).

The 38 release assets were downloaded and verified. They include 10 binary archives, each containing the correct executable. They also include four installers and five unsigned desktop bundles (AppImage, deb, two DMGs, and MSI). All expected SHA-256 files, the source archive, and the dist manifest were present.

The pre-release Main CI run reported 24.751 seconds in root JUnit time, within the 120-second limit ([Pre-release Main CI run 49079473891](https://github.com/datamonsterr/sorcar/actions/runs/49079473891)). It executed 40 of 1,067 tests in `*_e2e` suites (3.7% of tests), accounting for 37.8% of summed testcase time. This exceeded the non-gating 25% review target for e2e time.

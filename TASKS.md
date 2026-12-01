# TASKS.md

## Project objective

Develop a Windows desktop application for registering, organizing, previewing, classifying, searching, grouping, and safely deduplicating media files represented as image-oriented containers, including images, videos, folders, and archives.

## Scope and constraints

- In scope: registration, metadata persistence, thumbnails, search, classification, container hierarchy, maintenance, and user-driven duplicate management.
- Out of scope: automatic duplicate deletion and unconfirmed destructive cleanup.
- Deployment target: Windows desktop using Tauri v2, SvelteKit, TypeScript, Rust, and SQLite.
- Important constraints: ffmpeg.exe and ffprobe.exe are available in PATH; archive extraction depends on 7z or 7za; long-running operations must preserve UI responsiveness; executable and UI milestones require user verification when not fully testable by the agent.

## Current status

The project has a buildable desktop baseline with completed registration, persistence, classification search, container modeling, registration progress controls, image/video/archive previews, thumbnail maintenance, archive diagnostics, archive-derived virtual container hierarchy, combined-container UX and search semantics, and a persisted nested-archive traversal policy. Dedupe flow, creation-datetime persistence/search criteria, network-storage registration baseline tuning, extension targeting, stale-reference repair, and T027 bounded tag-discovery/Classification tag editing are completed and user-confirmed where recorded.

A 2026-11-30 review identified critical gaps before real-library operating evaluation (`Register (performance) -> Add properties (UI) -> Evaluation`):
- Commit `7192b34` silently regressed T009/D002 and leaked temporary `archive_extract` / `archive_extract_virtual` directories under `%AppData%`; **T029 is now completed and user-verified on Windows** (background thumbnail/archive jobs restored, local SQLite WAL + `busy_timeout` enabled, single-pass archive extraction + RAII temp-dir cleanup and Maintenance leaked-dir cleanup verified).
- T014's opt-in unchanged-file skip mode is currently CLI-only and not exposed in the desktop UI (`T030`).
- The monolithic single-scroll UI and file-only classification schema block everyday tagging/rating workflows across containers (`image_folder`, `archive`, `video`, `virtual_group`, `combined`).

The agreed execution path moves Phase 1 (`T029`, `T030`) to registration performance and safety, Phase 2 (`T032`, `T028`, `T031`) to container-first classification (`D009`) and an everyday UI, Phase 3 to the first operating evaluation on the user's NAS media library, and Phase 4 (`T019`) to video-in-archive previews immediately post-evaluation, followed by `T013`, `T014`, `T015`, `T023`, and `T021` based on evaluation evidence. Real-library tag/rating measurements remain deferred until natural population during evaluation; do not ask the user to manufacture tag data.

## Active task

- Task: T030
- Current step: T029 completed and user-verified; paused before starting T030 so the user can commit T029.
- Next step: Start T030 after the user commits T029.
- Waiting on: User commit / go-ahead to begin T030.
- Required action: Commit T029 if desired and confirm when ready to start T030.

## Current plan

This ordered list expresses the agreed execution order. Task IDs provide stable identity only; their numbering does not imply priority or sequence. Continue actionable active work first. Otherwise, select the first actionable item here, skipping work that is blocked or waiting on the user without silently reordering the plan.

Planning date: 2026-10-30
Last reviewed: 2026-11-30

1. Phase 1 - Registration readiness (`T029`, `T030`; conditional `T033` only if post-fix measurements demand it)
  - Why now: real-library operating evaluation requires fast, repeatable, disk-safe registration before adding properties. Restores background thumbnail/archive jobs (T009/D002 regression), eliminates the 2x `%AppData%` archive temp-dir leak, exposes opt-in unchanged-file skip in the UI (`D007`), switches scans to recognized media/archive extensions (`D010`), and fixes `image_folder` detection and move-identity preservation.
  - Deliverables:
    - `T029`: background thumbnail + archive hierarchy job pipeline, local SQLite `WAL` + `busy_timeout` (`D011`), single-pass archive extraction with immediate temp-dir deletion, and maintenance cleanup for leaked `archive_extract*` directories.
    - `T030`: UI opt-in unchanged-file skip toggle (`D007`), media/archive extension scan filter + quarantine exclusion (`D010`), cached `7z` lookup, separated hash vs thumbnail telemetry, and `image_folder`/`virtual_group`/`archive_virtual` detection and identity preservation across folder moves.
    - `T033` (conditional): cold-registration and thumbnail-generation throughput optimizations only if real-folder measurements after `T029`/`T030` show a clear bottleneck with worthwhile expected gain.
  - Verification target: `cargo check`, `cargo test --lib`, `npm run check`, and user-observed cold/warm registration and `%AppData%` disk hygiene on real Windows folders.
2. Phase 2 - Container-first classification and everyday UI (`T032`, `T028`, `T031`)
  - Why next: makes adding tags and ratings across `video`, `archive`, `image_folder`, `virtual_group`, and `combined` containers (and individual `image` containers on drill-down) practical for ordinary use.
  - Deliverables:
    - `T032`: `container_tags` and `container_ratings` schema + safe migration from `file_tags`/`file_ratings`, container classification/bulk commands, container tag/rating/untagged/unrated search filters, default top-level container browsing, and `T010` duplicate-view linkage.
    - `T028`: modular tabbed UI shell (`Browse & Search`, `Register`, `Duplicates`, `Maintenance/Diagnostics`), persistent status and background-job progress bar, lazy tab loading, checkbox CSS/`formatBytes`/window title & size defaults, and Diagnostics placement for registration benchmarks.
    - `T031`: master–detail container inspector with 16-slot preview grid, external `Open File` / `Open Folder` (`tauri-plugin-opener`), tags/rating in result rows, 1-click rating, Save + Next/Previous triage, pagination/sorting/total counts, `Untagged`/`Unrated` filters, and multi-select bulk classification.
  - Verification target: `cargo check`, `cargo test --lib`, `npm run check`, `npm run build`, and user validation of Windows container classification, preview, and triage workflows.
3. Phase 3 - First actual operating evaluation checkpoint
  - Why here: exercise `Register -> Add properties -> Evaluation` end-to-end on the user's real NAS media library before investing in post-evaluation schema evolution or speculative optimizations.
  - Deliverables: real-library registration, container classification, search, and duplicate review feedback, plus natural tag/rating population for downstream decisions.
  - Verification target: user confirmation of evaluation outcomes, observed bottlenecks, and post-evaluation priorities.
4. Phase 4 - `T019` archive video previews
  - Why first post-evaluation: the user's library contains non-ignorable video-in-archive items; deferred from first evaluation to reach evaluation quickly, then placed at the top of the post-evaluation queue, building on `T029`'s single-extraction archive pipeline.
  - Deliverables: extracted-video detection, sampled representative frames, deterministic image-versus-video fallback rules aligned with traversal policy from `T012`.
  - Verification target: backend tests for fallback ordering and skip reasons; user validation on mixed archive datasets.
5. Phase 5 - `T013` classification schema evolution
  - Why after evaluation: safely evolve ratings and tag management once real evaluation confirms which dimensions and tag rules are needed.
  - Deliverables: multi-dimension ratings, tag normalization and suggestion support, explicit management of unused tag definitions (`D008`), migration-safe classification versioning.
  - Verification target: migration and backward-compatibility tests; UI checks for edit and bulk operations.
6. Phase 6 - `T014` evidence-led scale hardening
  - Why after evaluation: resume performance tuning only where evaluation measurements on naturally populated real data identify a bottleneck with a worthwhile expected gain.
  - Deliverables:
    - Repeat full-hash cold-registration measurements on a representative high-file-count Windows library; keep the opt-in unchanged-file mode separate from default correctness behavior.
    - Profile real tag/rating searches once the evaluation library naturally contains a representative tagged/rated population; continue profiling substring and listing hot paths before deciding on FTS, extra indexes, or other structural changes.
    - Document measured baseline, bottleneck, and expected benefit before implementing; extend benchmarks toward TB-scale workloads with file counts, bytes, cache state, throughput, variance, and correctness checks.
  - Verification target: repeatable current-build measurements, query-plan and result-correctness tests, and green Rust/frontend checks; user-run Windows evidence where needed.
7. Phase 7 - `T015` testing and release reliability
  - Why here: keep targeted automated checks alongside Phases 1–4, then finalize the full Windows packaging, upgrade, and release verification matrix once UX and schema settle post-evaluation.
  - Deliverables: expanded backend/frontend regression coverage, Windows packaging/upgrade checklist, release readiness verification matrix.
  - Verification target: green automated checks and reproducible release checklist execution.
8. Phase 8 - `T023` configurable local app-data storage
  - Why later: per `D011`, live SQLite + thumbnail cache remain on local storage (local storage has sufficient capacity once `T029` fixes the archive extraction leak). Support relocating live app data to another *local* drive and optional explicit NAS backup/snapshot after schema and migration strategy stabilize.
  - Deliverables: configurable local app-data root with deterministic initialization/relocation, UNC/SMB live-DB guardrail, and optional explicit backup/snapshot considerations.
  - Verification target: migration-path checks and user validation of custom local storage-root behavior on Windows.
9. Phase 9 - `T021` migration cleanup
  - Why last: perform cleanup only after `T032` and `T013` schema evolutions have stabilized for release.
  - Deliverables: temporary-migration cutover and cleanup.
  - Verification target: fresh-database initialization checks and migration-path checks.
Cross-phase execution rules:
- Preserve D001 and never perform automatic destructive duplicate cleanup.
- Avoid dependency, plugin, capability, or permission changes without explicit user approval per D004.
- Keep long-running file, archive, hash, and media processing off the interactive path.
- Keep TASKS.md synchronized with each implementation milestone and verification run.
- Record verification succinctly per milestone and avoid repeating unchanged command-pass entries.
- Keep full-hash registration as the default correctness path per D007; faster optional modes must remain explicit opt-in and separately labeled.
- Preserve container-first classification semantics per D009 while keeping individual `image` containers classifiable on drill-down.
- Register only recognized media and archive extensions per D010 and skip `.thumbscontainer_quarantine`.
- Keep live SQLite DB and thumbnail cache on local storage per D011; never host live SQLite WAL files on SMB/CIFS shares.
- Do not infer TB-scale performance from the existing 4.48 GB network benchmark or 50,000-file synthetic query test; record dataset size and repeated-sample variance with each conclusion.
- Keep tasks that require a user-owned Windows dataset or UI check explicitly in progress and waiting; do not silently mark them complete or reorder around their evidence requirements.

## Tasks

Use stable IDs. Append newly discovered work using the next unused ID. Never reuse an ID or renumber existing tasks without explicit user approval.

### T001 - Establish project scaffold

- Status: completed
- Objective: Produce a buildable desktop application baseline.
- Scope:
  - Initialize Rust and Tauri v2 backend with SvelteKit and TypeScript frontend.
  - Initialize SQLite and local application data storage.
  - Wire basic frontend interaction to backend commands.
- Acceptance criteria:
  - The objective is implemented without violating project constraints.
  - Relevant configured checks pass, and user verification is recorded where required.
- Implemented:
  - Rust and Tauri backend plus SvelteKit frontend were initialized.
  - SQLite initialization and local storage were implemented.
  - Basic UI to backend command wiring was implemented.
- Verification:
  - Source project record marks executable baseline completed.
- Remaining:
  - None.
- Notes:
  - None.

### T002 - Implement registration and persistence

- Status: completed
- Objective: Register media files from folders and persist stable core metadata.
- Scope:
  - Scan folders and register files.
  - Persist hash, path, filename, size, and timestamps.
  - Detect moves by hash while preserving non-path metadata.
- Acceptance criteria:
  - The objective is implemented without violating project constraints.
  - Relevant configured checks pass, and user verification is recorded where required.
- Implemented:
  - Folder scanning and DB registration were implemented.
  - Core metadata persistence and hash-based move handling were implemented.
- Verification:
  - Source project record marks workflow completed.
- Remaining:
  - None.
- Notes:
  - Registration runs in a blocking worker context to keep UI responsive.

### T003 - Implement search and classification

- Status: completed
- Objective: Allow users to find files and edit tags and ratings.
- Scope:
  - Search by path, filename, tags, and minimum rating.
  - Edit classification metadata.
- Acceptance criteria:
  - The objective is implemented without violating project constraints.
  - Relevant configured checks pass, and user verification is recorded where required.
- Implemented:
  - Search and classification editing were implemented.
- Verification:
  - Source project record marks workflow completed.
- Remaining:
  - None.
- Notes:
  - None.

### T004 - Model containers and grouping

- Status: completed
- Objective: Represent media through containers and parent-child group relationships.
- Scope:
  - Persist containers and relationships.
  - Create and maintain groups.
  - Show recent containers and expandable children.
- Acceptance criteria:
  - The objective is implemented without violating project constraints.
  - Relevant configured checks pass, and user verification is recorded where required.
- Implemented:
  - Container records, relationships, group maintenance, and UI listing were implemented.
- Verification:
  - Source project record marks workflow completed.
- Remaining:
  - None.
- Notes:
  - None.

### T005 - Add registration progress and cancellation

- Status: completed
- Objective: Make long-running registration transparent and controllable.
- Scope:
  - Report overall and per-file progress.
  - Support cancellation.
  - Display ETA.
- Acceptance criteria:
  - The objective is implemented without violating project constraints.
  - Relevant configured checks pass, and user verification is recorded where required.
- Implemented:
  - Overall progress, large-file sub-progress, cancellation, and ETA were implemented.
- Verification:
  - Source project record marks workflow completed.
- Remaining:
  - None.
- Notes:
  - None.

### T006 - Generate image and video thumbnails

- Status: completed
- Objective: Produce reliable visual previews for image and video content.
- Scope:
  - Generate image thumbnails.
  - Generate up to 16 interval-sampled video slots.
  - Deliver previews safely to the frontend.
- Acceptance criteria:
  - The objective is implemented without violating project constraints.
  - Relevant configured checks pass, and user verification is recorded where required.
- Implemented:
  - Image thumbnails, video slot sampling, and data URL delivery were implemented.
- Verification:
  - Source project record marks workflow completed.
- Remaining:
  - None.
- Notes:
  - None.

### T007 - Support archive previews and grids

- Status: completed
- Objective: Generate and display preview slots for image archives.
- Scope:
  - Detect 7z or 7za.
  - Extract candidate images and generate up to 16 slots.
  - Render compact and expanded grids.
  - Support archive backfill for existing records.
- Acceptance criteria:
  - The objective is implemented without violating project constraints.
  - Relevant configured checks pass, and user verification is recorded where required.
- Implemented:
  - Archive extraction detection, thumbnail generation, grid rendering, extra comic archive extensions, backfill command, and per-container action were implemented.
- Verification:
  - Executable verification was recorded for archive backfill, status flow, and existing archive data.
- Remaining:
  - None.
- Notes:
  - None.

### T008 - Maintain thumbnail cache consistency

- Status: completed
- Objective: Inspect and repair stale thumbnail records and orphaned cache files.
- Scope:
  - Provide targeted archive backfill.
  - Inspect missing records and orphaned files.
  - Clean identified stale data and refresh the UI.
- Acceptance criteria:
  - The objective is implemented without violating project constraints.
  - Relevant configured checks pass, and user verification is recorded where required.
- Implemented:
  - Inspection, cleanup, targeted backfill, and UI summaries were implemented.
- Verification:
  - Normal-data verification reported no stale data.
  - Injected stale-data verification reported and removed missing-record and orphaned-file cases.
- Remaining:
  - None.
- Notes:
  - None.

### T009 - Run thumbnail work as background jobs

- Status: completed
- Objective: Separate heavy thumbnail processing from interactive registration.
- Scope:
  - Queue and serialize thumbnail jobs.
  - Report task progress and persistent last-error information.
  - Refresh previews after jobs finish.
  - Support deterministic debug failure injection.
- Acceptance criteria:
  - The objective is implemented without violating project constraints.
  - Relevant configured checks pass, and user verification is recorded where required.
- Implemented:
  - Background queueing, progress events, frontend summaries, group-thumbnail rebuild, preview refresh, failure injection, and final error preservation were implemented.
- Verification:
  - Success-path executable verification was recorded.
  - Deterministic failure-path executable verification was recorded.
- Remaining:
  - None.
- Notes:
  - Commit `7192b34` silently regressed the background thumbnail job queue back to synchronous registration-time execution; restoration is tracked under T029.

### T010 - Implement safe duplicate management

- Status: completed
- Objective: Allow users to review and explicitly act on duplicate candidates without automatic deletion.
- Scope:
  - List candidates by hash and metadata.
  - Provide side-by-side preview and metadata comparison.
  - Require explicit confirmation before move or delete.
  - Prefer Recycle Bin or an equivalent safe target initially.
- Acceptance criteria:
  - The objective is implemented without violating project constraints.
  - Relevant configured checks pass, and user verification is recorded where required.
- Implemented:
  - Added backend duplicate-candidate grouping by hash and size via `list_duplicate_groups`, including per-file metadata, preview path, tags, and rating details for side-by-side review.
  - Added backend guarded duplicate actions that require a current duplicate peer before applying changes:
    - `move_duplicate_file_to_directory` moves a selected duplicate to a user-selected target directory and updates persisted file and container paths.
    - `quarantine_duplicate_file` performs a safe-delete-style action by moving a selected duplicate into app-data `duplicate_quarantine` and updating persisted paths.
  - Added backend archive-container consistency handling after duplicate moves so archive virtual hierarchy paths are rebuilt when the moved file is an archive container source.
  - Added a frontend Duplicates panel with explicit refresh, duplicate-group inspection, side-by-side comparison selectors, and per-file actions.
  - Added explicit confirmation prompts before both move and quarantine actions.
  - Corrected registration move detection so duplicate copies with different paths are not incorrectly treated as moved-path updates when the original path still exists.
  - Added persisted quarantine history tracking for explicit undo and purge lifecycle actions.
  - Updated quarantine placement to use a same-location `.thumbscontainer_quarantine` directory near the source file to avoid expensive cross-drive copies for large media.
  - Added `list_quarantined_duplicates`, `undo_quarantined_duplicate`, and `purge_quarantined_duplicate` commands and connected the UI workflow.
  - Added a dedicated Quarantined list in the Duplicates panel with explicit Undo and Purge actions and confirmation prompts.
  - Added `purge_all_quarantined_duplicates` command with per-file failure aggregation for explicit bulk purge.
  - Added `Purge all` action next to `Refresh Quarantine` in the Duplicates panel.
  - Updated duplicate comparison rendering to show all files in the selected duplicate group at once, rather than only two selected items.
  - Prevented repeated quarantine attempts for files that already have an active quarantine history entry.
  - Added duplicate overview counters (`registered files`, `duplicate groups`, `duplicate files`, `quarantined files`) and displayed them in the Duplicates panel to clarify that zero duplicates does not mean zero registered files.
  - Added empty quarantine folder cleanup so `.thumbscontainer_quarantine` directories are removed automatically after undo or purge when no files remain.
  - Updated duplicate comparison card actions to disable `Quarantine` for files that are already in active quarantine, reducing avoidable repeated-action attempts.
  - Added focused backend unit coverage for duplicate-group ordering, duplicate action path-update behavior, and extension-preserving collision naming.
- Verification:
  - Latest automated verification passed: `cargo check`; `cargo test --lib` (12 passed, 0 failed).
  - Previous full-stack verification set already passed for existing duplicate workflow behavior: `npm run check` (0 errors, 0 warnings), `npm run build`, `cargo check`, `cargo test --lib` (10 passed, 0 failed).
  - Earlier intermediate iterations also passed the same check set after each major T010 behavior change.
  - User verification confirmed re-quarantine attempts are now prevented.
  - User verification confirmed empty `.thumbscontainer_quarantine` folder cleanup after final undo or purge.
  - User verification confirmed duplicate summary still reflects registered file counts when duplicate groups are zero.
  - User verification confirmed duplicate-card quarantine actions are proactively disabled for already-quarantined files.
  - User verification confirmed target-collision handling no longer overwrites the original file and preserves the original extension while suffixing the basename: `TESTTEST1_1.mp4` instead of `TESTTEST1.mp4_1` (verified after implementation).
  - User verification confirmed restore-target conflicts are blocked safely: quarantining a file, recreating the original file path, and then choosing Undo fails with `cannot undo quarantine because target already exists` and does not overwrite the existing file.
  - User verification remains pending for missing-source handling: create a stale duplicate candidate whose file no longer exists on disk and confirm the action is rejected without mutation.
  - User verification confirmed the archive-duplicate safety path for a duplicate archive containing image subfolders: moving or quarantining the archive updates the archive file path while preserving archive-container consistency and leaving the derived archive-virtual hierarchy coherent.
  - User verification confirmed missing-source handling: attempting to move or quarantine a stale duplicate candidate whose file no longer exists on disk is safely rejected with error message `source file no longer exists on disk: [path]` without any database or filesystem mutations.
- Remaining:
  - None.
- Notes:
  - The default delete-equivalent behavior remains non-destructive until the user explicitly runs Purge.
  - Manual purge-only behavior is the accepted policy for T010 and remains sufficient for the current stage; automatic purge-on-exit is not enabled by default and would require an explicit later design change.
  - Purge marks quarantine history entries as purged in the database but does not remove stale quarantine directory paths or orphaned thumbnail records; this database cleanup is addressed by the separate T026 maintenance task.
  - The separate stale-file maintenance task remains tracked as T026, because database drift from externally deleted files (including stale quarantine directory references) is a repair workflow rather than a duplicate-action policy.

### T011 - Complete combined-container UX and search semantics

- Status: completed
- Objective: Make combined containers first-class creation, browsing, and search entities.
- Scope:
  - Search containers directly.
  - Create and edit combined containers.
  - Control whether children of combined containers appear in search.
  - Improve previews and parent-child navigation.
- Acceptance criteria:
  - The objective is implemented without violating project constraints.
  - Relevant configured checks pass, and user verification is recorded where required.
- Implemented:
  - Container search, include or exclude toggle, result listing, quick-open behavior, and conditional auto-expansion were implemented.
  - Combined-container metadata schema was added with include_children_in_search persistence.
  - Backend commands for create, update, and detail retrieval of combined containers were implemented.
  - Combined-container thumbnail slots now rebuild from child container thumbnails on create or update.
  - Search semantics now hide child containers when any parent combined container has child inclusion disabled.
  - Frontend combined-container editor was added with create, edit, child selection, and include-children toggle support.
  - Container search and recent-container views now show combined child-search visibility state and provide combined edit actions.
  - Search now includes an explicit `Respect combined child visibility` toggle so users can directly see the effect of combined child visibility rules.
  - Combined-container child selection now uses a dedicated container-candidate loader with query filtering and optional archive-virtual inclusion, removing the previous reliance on limited Recent Containers.
  - Combined containers can now be deleted explicitly with confirmation from both editor and container tables, enabling one-action ungroup and removal.
  - Search visibility label text was clarified to indicate that checked state applies combined child-visibility rules.
- Verification:
  - npm run check passed.
  - npm run build passed.
  - cargo check passed.
  - cargo test --lib passed (4 passed, 0 failed).
  - npm run check passed after feedback-driven UX updates.
  - npm run build passed after feedback-driven UX updates.
  - cargo check passed after feedback-driven UX updates.
  - cargo test --lib passed after feedback-driven UX updates (4 passed, 0 failed).
  - npm run check passed after combined delete and label updates.
  - npm run build passed after combined delete and label updates.
  - cargo check passed after combined delete and label updates.
  - cargo test --lib passed after combined delete and label updates (4 passed, 0 failed).
  - User verification confirmed delete from Search and Recent Containers removes only the combined container while children remain.
  - User verification confirmed delete from Combined Containers editor matches the same behavior.
  - User verification confirmed updated visibility semantics label is clearer and behavior is reasonable.
- Remaining:
  - None.
- Notes:
  - Search criteria differentiation between Name and Source Path for combined versus filesystem-backed containers remains a potential future UX refinement.

### T012 - Define nested archive traversal policy

- Status: completed
- Objective: Handle nested archives and mixed structures predictably and reproducibly.
- Scope:
  - Add configurable traversal depth with a safe default.
  - Persist traversal decisions.
  - Improve corrupt and unsupported archive diagnostics.
  - Keep behavior deterministic across archive-processing paths.
- Acceptance criteria:
  - The objective is implemented without violating project constraints.
  - Relevant configured checks pass, and user verification is recorded where required.
- Implemented:
  - Added a persisted archive traversal-depth setting with a default of 2 and a hard cap of 10.
  - Added `get_archive_traversal_depth` and `set_archive_traversal_depth` commands for app-level access.
  - Replaced the hard-coded nested extraction limit with the persisted value during archive virtual hierarchy rebuilding.
  - Added a backend regression test covering default, persistence, clamp, and zero-depth behavior.
- Verification:
  - `cargo test --lib archive_traversal_depth_is_persisted_and_clamped -- --nocapture` passed (1 passed, 0 failed).
  - `npm run check` passed with 0 errors and 0 warnings.
  - `cargo check` passed.
- Remaining:
  - UI controls for selecting the depth are still a future enhancement, but the backend policy and persistence are now in place.
- Notes:
  - The traversal policy remains constrained to an explicit safe maximum to avoid runaway nested extraction.

### T013 - Evolve classification schemas safely

- Status: pending
- Objective: Allow user-defined rating dimensions and scalable tag management without unsafe schema rewrites.
- Scope:
  - Support multiple rating dimensions.
  - Add tag suggestions, normalization, and bulk operations.
  - Support explicit user-initiated removal of tag definitions that no longer have assigned files; never delete such definitions automatically when the last assignment is removed.
  - Define migration-safe classification versioning.
- Acceptance criteria:
  - The objective is implemented without violating project constraints.
  - Relevant configured checks pass, and user verification is recorded where required.
- Implemented:
  - None.
- Verification:
  - Not run.
- Remaining:
  - All implementation and verification remain.
- Notes:
  - Unassigned tag definitions are intentionally retained. Any future removal capability should be explicit and limited to the requested unused tag.

### T014 - Harden performance at scale

- Status: pending
- Objective: Keep registration, browsing, and search responsive for large media libraries.
- Scope:
  - Review indexes and tune common queries used by search, recent listings, and container navigation.
  - Optimize registration throughput for high file-count and high total-size datasets while preserving correctness and cancellation behavior.
  - Define baselines and profiling checkpoints with repeatable benchmark inputs.
  - Evaluate and document staged follow-ups (for example, incremental scan policy or watch-based updates) without regressing default correctness.
- Acceptance criteria:
  - The objective is implemented without violating project constraints.
  - Relevant configured checks pass, and user verification is recorded where required.
- Implemented:
  - Added `idx_files_updated_at` index to improve recent-file and search ordering on large libraries.
  - Reworked file search query construction from static nullable-OR predicates into dynamic SQL with only active filters, reducing planner overhead and broad OR branches for large datasets.
  - Reworked container search query construction similarly to dynamic active-filter SQL, including conditional archive-virtual and combined-child-visibility predicates.
  - Optimized exact tag search by resolving tag ID once and filtering via `file_tags.tag_id` existence, avoiding per-row `tags` join work in the search predicate.
  - Fixed registration write-path batch finalization by committing the final pending transaction batch before post-processing.
  - Added query-plan regression coverage to assert recent-file ordering uses `idx_files_updated_at`, guarding planner/index regressions in future changes.
  - Updated `scripts/t024-benchmark-harness.ps1` to normalize PowerShell FileSystem provider prefixes from benchmark folder inputs so UNC paths are passed to the benchmark CLI correctly.
  - Captured new large-dataset cold and warm benchmark snapshots in `scripts/t024-real-bench/t014-20261031/report.md`.
  - Added an opt-in unchanged-file fast path in registration that skips hashing when path, size, and source-modified timestamp match an existing file record.
  - Preserved full-hash as the default registration path and wired the opt-in mode through benchmark CLI preset configuration for measured comparisons.
  - Added `source_modified_unix_ms` persistence and migration/index coverage for stable unchanged-file shortcut checks.
  - Reduced skip-mode cold-path overhead by preloading existing-file hints for the target folder and switching unchanged-file checks from per-file DB queries to in-memory lookups.
  - Skipped group-container postprocess rebuild when registration produced no inserted files and no moved-path updates, removing unnecessary warm-path postprocess work.
  - Reworked `list_containers_for_combining` from nullable-OR predicates to dynamic SQL predicates so inactive filters do not widen planner branches.
  - Added `idx_containers_type_updated_at` index to improve container listing paths that filter by type and order by recency.
  - Reworked `list_containers_for_combining` into a two-phase query (candidate rows first, child counts only for selected IDs) to avoid whole-table child-count aggregation work.
  - Simplified `search_containers` child-count computation into an indexed correlated subquery path to avoid global child-count aggregation in each search call.
  - Reworked `search_containers` combined-child visibility filtering from per-row correlated `NOT EXISTS` to a set-based exclusion predicate over hidden combined children.
  - Added regression coverage that checks search-container query plans keep using indexed container-children access paths for child counting and hidden-child filtering.
  - Reworked `search_containers` into a two-phase path (filtered/sorted base container rows first, then child counts only for selected IDs) to avoid counting work for non-returned rows.
  - Reworked `search_files` to avoid unconditional joins by using dynamic rating filters and two-phase thumbnail lookup for selected result IDs.
  - Reworked `search_files` rating filtering from correlated `EXISTS` to a conditional `INNER JOIN file_ratings` path (`min_rating` only), preserving no-rating fast path while giving the planner a direct indexed rating join when enabled.
  - Reworked `search_files` tag filtering from correlated `EXISTS` to a conditional `INNER JOIN file_tags` path (`tag_query` only), preserving no-tag fast path while giving the planner a direct indexed tag join when enabled.
  - Added a bounded recent-file probe for tag-only searches, using `idx_files_updated_at` and indexed tag membership to return early for common tags; when the probe cannot fill the requested page, it falls back to the existing tag-index join so sparse-tag results remain complete.
  - Added composite indexes `idx_file_ratings_rating_file_id` and `idx_file_tags_tag_id_file_id` to improve join-locality for active rating/tag filters in file search.
  - Added regression coverage `search_files_rating_filter_uses_rating_index` to verify file search rating queries keep using `idx_file_ratings_rating`.
  - Added regression coverage `search_files_tag_filter_uses_tag_index` to verify file search tag queries keep using `idx_file_tags_tag_id`.
  - Added regression coverage for ordered-probe result correctness on dense and sparse tags and for use of `idx_files_updated_at`.
  - Added per-request thumbnail data-url cache reuse across `list_recent_files`, `search_files`, `list_duplicate_groups`, `list_quarantined_duplicates`, and `list_container_thumbnails` to reduce repeated thumbnail file reads when the same thumbnail path appears multiple times in one response.
  - Reworked `list_recent_files` into a two-phase query path (`list_recent_files_for_connection`): fetch capped recent rows from `files` first, then resolve thumbnails only for selected file IDs.
  - Reworked `list_recent_containers` into a two-phase query path (`list_recent_containers_for_connection`): fetch capped recent container rows first (with archive thumbnail-priority ordering preserved), then resolve child counts only for selected container IDs.
  - Reworked `list_container_children` into a two-phase query path (`list_container_children_for_connection`): fetch ordered child rows for the selected parent first, then resolve child counts only for selected child container IDs.
  - Reworked `list_quarantined_duplicates` into a two-phase query path (`list_quarantined_duplicates_for_connection`): fetch capped active quarantine rows first, then resolve thumbnails only for selected file IDs.
  - Added partial index `idx_duplicate_quarantine_history_active_id` (`id DESC` where `restored_at IS NULL AND purged_at IS NULL`) to accelerate active quarantine recency queries.
  - Added regression coverage `quarantined_duplicates_query_plan_uses_active_history_index` to verify quarantined-duplicate listing keeps using `idx_duplicate_quarantine_history_active_id`.
  - Reworked `get_duplicate_overview` into a consolidated one-pass aggregation path (`get_duplicate_overview_for_connection`) that computes `total_files`, `duplicate_groups`, and `duplicate_files` from a single grouped scan of `files`, then resolves active quarantine count.
  - Added regression coverage `duplicate_overview_aggregates_counts_in_one_pass` to verify duplicate-overview counter correctness across mixed duplicate and non-duplicate groups.
  - Added regression coverage `duplicate_overview_query_plan_uses_hash_size_index` to verify duplicate-overview aggregation keeps using `idx_files_hash_size`.
  - Reworked bulk quarantine purge to reuse a single database connection by introducing `purge_quarantined_duplicate_for_connection` and routing `purge_all_quarantined_duplicates` through the helper, removing per-file database reopen overhead during large purge batches.
  - Reworked orphan-container cleanup in `remove_file_and_orphaned_container` from three `COUNT` probes into a single conditional `DELETE ... WHERE NOT EXISTS (...)` statement, and explicitly remove `file_containers` links before file deletion so helper behavior stays consistent in both FK and non-FK test schemas.
  - Reworked `purge_all_quarantined_duplicates` to batch-load active quarantine candidates with one `duplicate_quarantine_history` + `files` read, then purge with resolved history and path values, removing per-file active-entry and file-identity lookup queries during bulk purge.
  - Extended bulk purge candidate preloading to include `file_containers.container_id` and reused that linked container ID in purge removal, removing one per-file lookup query from the bulk purge loop.
  - Deferred quarantine-directory empty checks during bulk purge and performed directory cleanup once per successfully purged quarantine directory, removing repeated per-file `read_dir` scans for shared quarantine folders.
  - Removed per-file pre-delete `Path::exists` checks in quarantine purge and switched to direct delete with `NotFound` handling, avoiding an extra filesystem stat per purge candidate.
  - Added regression coverage `purge_quarantined_duplicate_helper_reuses_connection_and_marks_purged` to verify helper-level purge semantics (disk delete, file-row removal, and `purged_at` history update).
  - Added regression coverage `bulk_purge_quarantined_duplicates_removes_empty_quarantine_directory` to verify deferred bulk cleanup still removes empty quarantine directories after successful purge.
  - Added regression coverage `remove_file_and_orphaned_container_preserves_referenced_parent_and_removes_orphan` to verify conditional orphan cleanup preserves referenced containers and removes unreferenced ones.
  - Added regression coverage `bulk_purge_quarantined_duplicates_reports_missing_file_rows` to verify bulk purge still reports stale quarantine-history rows whose file records are missing.
  - Added ignored benchmark-style test `purge_quarantined_duplicate_connection_reuse_benchmark_smoke` and recorded timing evidence in `scripts/t024-real-bench/t014-query-slice/bulk-purge-report.md`.
  - Reworked `list_duplicate_groups_for_connection` into a set-based query path that preselects capped duplicate groups and resolves ranked files, ratings, and sorted tags in one statement, removing per-group duplicate-file query execution.
  - Anchored duplicate-group grouped/ranked scans to `idx_files_hash_size` via `INDEXED BY` and added regression coverage `duplicate_groups_query_plan_uses_hash_size_index` to guard against planner regressions.
  - Added regression coverage `duplicate_group_query_includes_sorted_tags_and_rating` to verify duplicate-group payloads preserve sorted tag lists and rating values.
  - Added ignored benchmark-style test `container_query_slice_benchmark_smoke` for focused runtime checks on large synthetic container sets.
  - Added ignored benchmark-style test `recent_files_query_slice_benchmark_smoke` and recorded timing evidence in `scripts/t024-real-bench/t014-query-slice/recent-report.md`.
  - Added ignored benchmark-style test `recent_containers_query_slice_benchmark_smoke` and recorded timing evidence in `scripts/t024-real-bench/t014-query-slice/recent-containers-report.md`.
  - Added ignored benchmark-style test `container_children_query_slice_benchmark_smoke` and recorded timing evidence in `scripts/t024-real-bench/t014-query-slice/container-children-report.md`.
  - Added ignored benchmark-style test `quarantined_duplicates_query_slice_benchmark_smoke` and recorded timing evidence in `scripts/t024-real-bench/t014-query-slice/quarantine-report.md`.
  - Added ignored benchmark test `quarantined_duplicates_query_slice_benchmark_real_db_if_available` to capture quarantine-listing timings from the shared real benchmark database when available.
  - Added ignored benchmark-style test `duplicate_overview_query_slice_benchmark_smoke` and recorded timing evidence in `scripts/t024-real-bench/t014-query-slice/duplicate-overview-report.md`.
  - Added ignored benchmark-style test `duplicate_groups_query_slice_benchmark_smoke` and recorded timing evidence in `scripts/t024-real-bench/t014-query-slice/duplicate-groups-report.md`.
  - Added ignored benchmark test `duplicate_groups_query_slice_benchmark_real_db_if_available` to capture duplicate-group listing timings from the shared real benchmark database when available.
  - Recorded focused container query-slice timing evidence in `scripts/t024-real-bench/t014-query-slice/report.md`.
  - Added ignored benchmark test `container_query_slice_benchmark_real_db_if_available` and captured real-DB query-slice timings in `scripts/t024-real-bench/t014-query-slice/real-db-report.md`.
  - Added ignored benchmark tests `file_query_slice_benchmark_smoke`, `file_query_slice_tag_filter_benchmark_smoke`, `file_query_slice_benchmark_real_db_if_available`, and `file_query_slice_benchmark_real_db_nonzero_if_available`, and captured synthetic + real-DB file-query timing evidence in `scripts/t024-real-bench/t014-query-slice/file-report.md`.
  - Added ignored benchmark test `file_query_tag_only_strategy_benchmark_smoke` and captured dense/sparse tag-only search comparisons in `scripts/t024-real-bench/t014-query-slice/file-report.md`.
- Verification:
  - `cargo check` passed.
  - `cargo test --lib` passed (20 passed, 0 failed), including:
    - `search_files_applies_created_datetime_bounds_inclusive`
    - `search_containers_applies_created_datetime_bounds_inclusive`
    - `recent_files_query_plan_uses_updated_at_index`
    - `unchanged_file_hint_matches_when_path_size_and_modified_match`
    - `unchanged_file_hint_rejects_mismatch_or_missing_modified_time`
  - After latest query-tuning slice:
    - `cargo check` passed.
    - `cargo test --lib` passed (22 passed, 0 failed), including:
      - `list_containers_for_combining_excludes_archive_virtual_and_counts_children`
      - `search_containers_child_count_subquery_uses_parent_index`
  - After visibility-filter rewrite:
    - `cargo check` passed.
    - `cargo test --lib` passed (23 passed, 0 failed), including:
      - `search_containers_child_count_subquery_uses_parent_index`
      - `search_containers_hidden_child_filter_uses_parent_child_pk_index`
  - After two-phase `search_containers` assembly:
    - `cargo check` passed.
    - `cargo test --lib` passed (23 passed, 0 failed).
  - After query-slice benchmark coverage addition:
    - `cargo check` passed.
    - `cargo test --lib` passed (23 passed, 0 failed, 1 ignored).
    - `cargo test --lib container_query_slice_benchmark_smoke -- --ignored --nocapture` passed, reporting:
      - combine candidate query: `1 ms` (300 rows)
      - container search query: `2 ms` (300 rows)
  - Real DB query-slice evidence:
    - `cargo test --lib container_query_slice_benchmark_real_db_if_available -- --ignored --nocapture` passed, reporting:
      - combine candidate query: `2 ms` (92 rows, unfiltered query)
      - container search query: `1 ms` (33 rows for `path=archive`, `name=zip`)
  - Latest regression check after benchmark refinement:
    - `cargo check` passed.
    - `cargo test --lib` passed (23 passed, 0 failed, 2 ignored).
  - After `search_files` two-phase/conditional-join rewrite:
    - `cargo check` passed.
    - `cargo test --lib` passed (23 passed, 0 failed, 3 ignored).
    - `cargo test --lib file_query_slice_benchmark_smoke -- --ignored --nocapture` passed, reporting:
      - file search query: `12 ms` (300 rows)
  - After `search_files` rating-join tuning and regression/real-db coverage:
    - `cargo check` passed.
    - `cargo test --lib` passed (24 passed, 0 failed, 4 ignored).
    - `cargo test --lib file_query_slice_benchmark_smoke -- --ignored --nocapture` passed, reporting:
      - file search query: `10 ms` (300 rows)
    - `cargo test --lib file_query_slice_benchmark_real_db_if_available -- --ignored --nocapture` passed, reporting:
      - file search query: `1 ms` (0 rows for `path=archive`, `name=zip`, `min_rating=3`)
  - After `search_files` tag-join tuning and expanded file query-slice coverage:
    - `cargo check` passed.
    - `cargo test --lib` passed (25 passed, 0 failed, 5 ignored).
    - `cargo test --lib file_query_slice_benchmark_smoke -- --ignored --nocapture` passed, reporting:
      - file search query: `12 ms` (300 rows)
    - `cargo test --lib file_query_slice_tag_filter_benchmark_smoke -- --ignored --nocapture` passed, reporting:
      - file search query with tag filter: `14 ms` (300 rows)
    - `cargo test --lib file_query_slice_benchmark_real_db_if_available -- --ignored --nocapture` passed, reporting:
      - file search query: `1 ms` (0 rows for `path=archive`, `name=zip`, `min_rating=3`)
  - After composite file-search filter indexing and non-zero real-DB evidence expansion:
    - `cargo check` passed.
    - `cargo test --lib` passed (25 passed, 0 failed, 6 ignored).
    - `cargo test --lib file_query_slice_benchmark_real_db_nonzero_if_available -- --ignored --nocapture` passed, reporting:
      - narrow sample query: `18 ms` (1 row, path+filename filter from latest file record)
      - rating/tag slices were skipped for the current benchmark DB because no ratings and no tagged files were present.
  - After thumbnail data-url cache reuse optimization:
    - `cargo check` passed.
    - `cargo test --lib` passed (26 passed, 0 failed, 6 ignored).
    - Added regression test `thumbnail_data_url_cache_returns_consistent_value`.
  - After two-phase `list_recent_files` rewrite:
    - `cargo check` passed.
    - `cargo test --lib` passed (26 passed, 0 failed, 7 ignored).
    - `cargo test --lib recent_files_query_slice_benchmark_smoke -- --ignored --nocapture` passed, reporting:
      - recent files query: `4 ms` (200 rows, API cap)
  - After two-phase `list_recent_containers` rewrite:
    - `cargo check` passed.
    - `cargo test --lib` passed (27 passed, 0 failed, 8 ignored).
    - Added regression test `recent_containers_query_plan_uses_thumbnail_container_index`.
    - `cargo test --lib recent_containers_query_slice_benchmark_smoke -- --ignored --nocapture` passed, reporting:
      - recent containers query: `32 ms` (250 rows, API cap)
  - After two-phase `list_container_children` rewrite:
    - `cargo check` passed.
    - `cargo test --lib` passed (28 passed, 0 failed, 9 ignored).
    - Added regression test `list_container_children_query_plan_uses_parent_index`.
    - `cargo test --lib container_children_query_slice_benchmark_smoke -- --ignored --nocapture` passed, reporting:
      - container children query: `52 ms` (7,499 rows)
  - After duplicate-groups prepared-statement reuse and benchmark coverage expansion:
    - `cargo check` passed.
    - `cargo test --lib` passed (28 passed, 0 failed, 10 ignored).
    - `cargo test --lib duplicate_groups_query_slice_benchmark_smoke -- --ignored --nocapture` passed, reporting:
      - duplicate groups query (initial capture): `577 ms` (200 groups, first group files = 3)
  - After duplicate-group payload regression coverage and benchmark refresh:
    - `cargo check` passed.
    - `cargo test --lib` passed (29 passed, 0 failed, 10 ignored).
    - `cargo test --lib duplicate_groups_query_slice_benchmark_smoke -- --ignored --nocapture` repeated runs reported:
      - `306 ms`, `365 ms`, `326 ms` (median `326 ms`; 200 groups, first group files = 3)
  - After quarantined-duplicate two-phase listing and active-history index hardening:
    - `cargo check` passed.
    - `cargo test --lib` passed (30 passed, 0 failed, 11 ignored).
    - `cargo test --lib quarantined_duplicates_query_slice_benchmark_smoke -- --ignored --nocapture` passed, reporting:
      - quarantined duplicates query: `2 ms` (600 rows)
    - `cargo test --lib quarantined_duplicates_query_slice_benchmark_real_db_if_available -- --ignored --nocapture` passed, reporting:
      - real DB quarantined duplicates query: `1 ms` (`rows = 0`)
  - After duplicate-overview one-pass aggregation hardening:
    - `cargo check` passed.
    - `cargo test --lib` passed (32 passed, 0 failed, 12 ignored).
    - `cargo test --lib duplicate_overview_query_slice_benchmark_smoke -- --ignored --nocapture` passed, reporting:
      - duplicate overview query: `5 ms` (`total_files = 18,000`, `duplicate_groups = 6,000`, `duplicate_files = 18,000`, `quarantined_files = 1,500`)
  - After bulk quarantine purge connection-reuse hardening:
    - `cargo check` passed.
    - `cargo test --lib` passed (33 passed, 0 failed, 13 ignored).
    - `cargo test --lib purge_quarantined_duplicate_connection_reuse_benchmark_smoke -- --ignored --nocapture` passed, reporting:
      - bulk purge (connection reuse): `1,361 ms` (`1,200` entries)
  - After orphan-cleanup conditional-delete hardening:
    - `cargo check` passed.
    - `cargo test --lib` passed (34 passed, 0 failed, 13 ignored).
    - `cargo test --lib purge_quarantined_duplicate_connection_reuse_benchmark_smoke -- --ignored --nocapture` repeated runs reported:
      - `1,249 ms`, `1,200 ms` (median `1,224.5 ms`; `1,200` entries)
  - After bulk purge batch-read hardening:
    - `cargo check` passed.
    - `cargo test --lib` passed (35 passed, 0 failed, 13 ignored).
    - `cargo test --lib purge_quarantined_duplicate_connection_reuse_benchmark_smoke -- --ignored --nocapture` repeated runs reported:
      - `914 ms`, `969 ms` (median `941.5 ms`; `1,200` entries)
  - After bulk purge container-link prefetch hardening:
    - `cargo check` passed.
    - `cargo test --lib` passed (36 passed, 0 failed, 15 ignored).
    - `cargo test --lib purge_quarantined_duplicate_connection_reuse_benchmark_smoke -- --ignored --nocapture` repeated runs reported:
      - `869 ms`, `871 ms`, `914 ms` (median `871 ms`; `1,200` entries)
  - After bulk purge deferred-directory-cleanup hardening:
    - `cargo check` passed.
    - `cargo test --lib` passed (37 passed, 0 failed, 15 ignored).
    - `cargo test --lib purge_quarantined_duplicate_connection_reuse_benchmark_smoke -- --ignored --nocapture` repeated runs reported:
      - `542 ms`, `560 ms`, `575 ms` (median `560 ms`; `1,200` entries)
  - After bulk purge pre-delete-stat-elision hardening:
    - `cargo check` passed.
    - `cargo test --lib` passed (37 passed, 0 failed, 15 ignored).
    - `cargo test --lib purge_quarantined_duplicate_connection_reuse_benchmark_smoke -- --ignored --nocapture` repeated runs reported:
      - `464 ms`, `402 ms`, `412 ms` (median `412 ms`; `1,200` entries)
  - After tag-only adaptive search hardening:
    - `cargo check` passed.
    - `cargo test --lib` passed (39 passed, 0 failed, 16 ignored).
    - Added correctness coverage for dense/sparse tag results and a query-plan guard for `idx_files_updated_at`.
    - Five-run synthetic benchmark medians for a 50,000-file dataset: 90%-dense tag adaptive query `1.967 ms` vs tag-index join baseline `148.776 ms`; 1%-sparse tag adaptive query `3.764 ms` vs baseline `3.221 ms`. Full details and caveat are recorded in `scripts/t024-real-bench/t014-query-slice/file-report.md`.
    - Common/rare UI verification is deferred: the user's library has few tagged files, and they will not add tags until the Classification UI is polished.
  - After set-based duplicate-group query hardening:
    - `cargo check` passed.
    - `cargo test --lib` passed (36 passed, 0 failed, 15 ignored).
    - `cargo test --lib duplicate_groups_query_slice_benchmark_smoke -- --ignored --nocapture` repeated runs reported:
      - `44 ms`, `37 ms`, `37 ms` (median `37 ms`; 200 groups, first group files = 3)
    - `cargo test --lib duplicate_groups_query_slice_benchmark_real_db_if_available -- --ignored --nocapture` passed, reporting:
      - real DB duplicate-groups query: `2 ms` (`groups = 1`, `first_group_files = 2`)
  - Benchmark harness snapshot on UNC network-share dataset (path intentionally redacted):
    - without preset total: `524,838 ms`
    - with preset total: `515,296 ms`
    - delta: `-9,542 ms` (`-1.818%`), throughput delta `+1.838%`
  - Warm measured snapshot on the same dataset:
    - without preset total: `487,345 ms`
    - with preset total: `479,305 ms`
    - delta: `-8,040 ms` (`-1.650%`), throughput delta `+1.678%`
  - Repeated-sample benchmark snapshot (`Runs = 2`) recorded in `scripts/t024-real-bench/t014-20261031-r2/report.md`:
    - cold median total: without `498.99 s`, with `505.77 s` (delta `+1.36%`)
    - warm median total: without `414.89 s`, with `0.47 s` (delta `-99.89%`)
    - warm run details confirm `with` mode skipped hashing for unchanged files (`hashed_bytes = 0`) and completed processing in `~6 ms` per run.
  - Post hint-preload cold snapshot recorded in `scripts/t024-real-bench/t014-20261031-hintmap/report.md`:
    - without preset total: `481.49 s`
    - with preset total: `440.19 s`
    - delta: `-8.58%`, throughput delta `+9.38%`
  - Repeated-sample hint-preload benchmark snapshot (`Runs = 2`) recorded in `scripts/t024-real-bench/t014-20261031-hintmap-r2/report.md`:
    - cold median total: without `479.52 s`, with `451.17 s` (delta `-5.91%`)
    - cold throughput median: without `8.93 MiB/s`, with `9.48 MiB/s` (delta `+6.16%`)
    - warm median total: without `380.51 s`, with `0.48 s` (delta `-99.87%`)
    - warm run details confirm unchanged-file skip mode retained (`with` warm hashed bytes remain `0`).
  - Postprocess-skip warm snapshot recorded in `scripts/t024-real-bench/t014-20261031-postprocessskip/report.md`:
    - without preset total: `384.76 s`
    - with preset total: `0.08 s`
    - delta: `-99.98%` (with warm path preserved at `hashed_bytes = 0` and `postprocess_elapsed_ms = 0`).
  - User verification on Windows desktop recorded:
    - `npm run check` passed (`svelte-check found 0 errors and 0 warnings`).
    - `npm run tauri dev` launched successfully; registration progress remained smooth; cancellation worked.
    - Search by filename, extension, datetime, tag, and rating worked.
    - Move-detection behavior was validated by renaming a registered file path and re-registering; path updated while assigned tag metadata remained preserved.
- Remaining:
  - Repeat full-hash cold-registration measurements on a current, representative high-file-count Windows library before selecting more registration optimizations.
  - Measure common and rare tag/rating queries against a representative real database when naturally populated data is available; the user's current library has few tagged files, and they will not add tags until Classification UX is polished. Do not treat synthetic measurements as real-library evidence.
  - Extend the benchmark corpus and repeat runs toward the intended TB-scale workload; current large-file registration and synthetic search results do not establish TB-scale behavior.
- Waiting on: user-run Windows measurements from a representative high-file-count library. Real common/rare tag-rating measurements are deferred until the user's existing library naturally has enough tagged/rated files; do not request artificial tag population.
- Notes:
  - T014 is intentionally deprioritized, not complete: prior index/query optimizations have regression and synthetic evidence, but representative workload evidence is incomplete. T028 is now the next priority for broader UI work; resume T014 implementation only when measurement identifies a bottleneck and a worthwhile expected gain.
  - On the 4,481,409,769-byte UNC registration dataset, the repeated hint-map benchmark measured cold `479.52 s` without versus `451.17 s` with the opt-in unchanged-file path (`-5.91%`); warm measured `380.51 s` versus `0.48 s` (`-99.87%`) because unchanged files were not rehashed. A later postprocess-skip warm result of `0.08 s` had only one measured run. These warm gains do not describe the default full-hash behavior, and the cold gain is modest.
  - The 50,000-file synthetic tag-only comparison measured common-tag search at `1.967 ms` adaptive versus `148.776 ms` tag-index baseline (`-98.68%`), but rare-tag search at `3.764 ms` versus `3.221 ms` (`+16.86%`). Results were correct in that test, but real-world tagged/rated latency has not been measured. The user's current library has few tags on few files, so real common/rare comparisons are deferred, not passed; do not ask the user to manufacture tag data. See `scripts/t024-real-bench/t014-query-slice/file-report.md` and `scripts/t024-real-bench/t014-20261031-hintmap-r2/report.md`.
  - Search still uses `%...%` `LIKE` for path/name text matching; future scaling work may require an additional indexed strategy for substring workloads.
  - User feedback for future tasks: classification UX and search/result presentation ergonomics (thumbnail consistency, checkbox layout, long result pagination, benchmark list growth, rating input affordance) should be tracked as separate HMI improvements.

### T015 - Improve testing and release reliability

- Status: pending
- Objective: Establish regression coverage and a repeatable Windows release process.
- Scope:
  - Add backend tests for registration, dedupe candidates, and thumbnail paths.
  - Add frontend smoke or regression tests.
  - Create a Windows packaging, upgrade, and release checklist.
- Acceptance criteria:
  - The objective is implemented without violating project constraints.
  - Relevant configured checks pass, and user verification is recorded where required.
- Implemented:
  - None.
- Verification:
  - Not run.
- Remaining:
  - All implementation and verification remain.
- Notes:
  - None.

### T016 - Explain archive backfill failures in the UI

- Status: completed
- Objective: Return actionable reasons when archive previews cannot be generated.
- Scope:
  - Distinguish missing extractor, extraction failure, no images, and generation failure.
  - Surface skipped reasons without changing successful messaging.
- Acceptance criteria:
  - The objective is implemented without violating project constraints.
  - Relevant configured checks pass, and user verification is recorded where required.
- Implemented:
  - Backend reason reporting and UI skip messaging were implemented.
- Verification:
  - Executable verification confirmed no-preview reason messaging and preserved success messaging.
- Remaining:
  - None.
- Notes:
  - None.

### T017 - Improve archive image candidate detection

- Status: completed
- Objective: Reduce false no-image results for nested files and extension variants.
- Scope:
  - Report extracted file counts and sampled extensions.
  - Recognize additional normalized image extensions.
  - Add regression tests for nested paths and normalization.
- Acceptance criteria:
  - The objective is implemented without violating project constraints.
  - Relevant configured checks pass, and user verification is recorded where required.
- Implemented:
  - Diagnostics, extension support, and backend regression tests were implemented.
- Verification:
  - Executable verification generated 16 preview slots for a previously failing source path.
- Remaining:
  - None.
- Notes:
  - Container ID may vary across runs; behavior is verified by source path outcome.

### T018 - Add creation datetime metadata and search

- Status: completed
- Objective: Persist and query creation datetimes for files and containers.
- Scope:
  - Persist file creation datetime.
  - Define image-folder container datetime.
  - Support after, before, and between criteria.
  - Define timezone and source-of-truth policy.
- Acceptance criteria:
  - The objective is implemented without violating project constraints.
  - Relevant configured checks pass, and user verification is recorded where required.
- Implemented:
  - Added persisted file source-creation fields in the backend schema:
    - `files.source_created_unix_ms` (epoch milliseconds, UTC reference)
    - `files.source_created_source` (`filesystem_created`, `filesystem_modified_fallback`, or `unknown`)
  - Added persisted container source-creation field in the backend schema:
    - `containers.source_created_unix_ms` (epoch milliseconds, UTC reference)
  - Added backward-compatible schema migration checks in `init_database` so existing databases gain the new columns and indexes.
  - Updated registration inserts to persist source creation metadata from filesystem metadata.
  - Updated file-backed container upserts to propagate file source-creation timestamps into linked containers.
  - Implemented image-folder container datetime derivation as the earliest available child image creation timestamp.
  - Extended file and container search with optional created-datetime criteria using inclusive bounds:
    - after: `created >= after`
    - before: `created <= before`
    - between: `created >= after` and `created <= before`
  - Added Search UI controls for created-datetime filtering with modes `Any`, `After`, `Before`, and `Between`.
  - Wired local datetime input parsing in the UI and passed normalized epoch-millisecond values to backend search commands.
  - Added focused backend tests for file/container datetime boundary filters and image-folder datetime derivation.
- Verification:
  - `npm run check` passed (0 errors, 0 warnings).
  - `cargo check` passed.
  - `cargo test --lib` passed (17 passed, 0 failed), including:
    - `search_files_applies_created_datetime_bounds_inclusive`
    - `search_containers_applies_created_datetime_bounds_inclusive`
    - `image_folder_container_uses_earliest_child_creation_datetime`
  - User verification confirmed datetime filter UI and behavior works.
  - User verification confirmed created datetime should represent filesystem file creation time rather than DB row creation, and UI updates now reflect this policy in Search and Recent Files.
- Remaining:
  - None.
- Notes:
  - Timezone policy: UI datetime input is interpreted in local time and converted to epoch milliseconds before invoking backend search; persisted fields are epoch milliseconds and therefore timezone-neutral at rest.
  - Source-of-truth policy for file creation datetime: prefer filesystem `created()`; fallback to filesystem `modified()` when creation time is unavailable; store `unknown` when neither is obtainable.
  - Search filtering uses `source_created_unix_ms` when available and falls back to legacy row `created_at` timestamps for backward compatibility.

### T019 - Preview videos contained in archives

- Status: pending
- Objective: Generate meaningful previews when extracted archive contents include videos.
- Scope:
  - Detect extracted videos.
  - Sample representative video frames.
  - Define image-versus-video fallback priority.
  - Coordinate traversal depth with T012.
- Acceptance criteria:
  - The objective is implemented without violating project constraints.
  - Relevant configured checks pass, and user verification is recorded where required.
- Implemented:
  - None.
- Verification:
  - Not run.
- Remaining:
  - All implementation and verification remain.
- Notes:
  - Deferred from the first operating evaluation checkpoint to reach evaluation quickly, but placed as the first high-priority post-evaluation task (Phase 4) because the target library contains non-ignorable video-in-archive items; builds on T029's single-extraction archive pipeline.

### T020 - Create archive-derived virtual container hierarchies

- Status: completed
- Objective: Persist searchable virtual containers derived from archive paths and media types.
- Scope:
  - Build path and media-type virtual containers during registration.
  - Persist parent-child hierarchy.
  - Apply recursive single-child compression.
  - Expand nested archives to a safe maximum depth.
  - Build virtual-container thumbnail previews.
  - Integrate virtual containers into search with inclusion control.
- Acceptance criteria:
  - The objective is implemented without violating project constraints.
  - Relevant configured checks pass, and user verification is recorded where required.
- Implemented:
  - DB metadata persistence for archive virtual containers was implemented.
  - Registration-time hierarchy construction with media buckets and deterministic replacement on re-registration was implemented.
  - Nested archive expansion with deterministic per-item failure skip was implemented.
  - Schema compatibility handling for archive_virtual_container_meta during initialization was implemented.
  - Virtual-container thumbnail assembly and aggregation were implemented.
  - Search integration with include or exclude control was implemented.
  - Recent Containers top-level exclusion for archive_virtual with child sorting rules was implemented.
- Verification:
  - Live dataset executable verification confirmed searchable hierarchy paths, include or exclude behavior, and nested archive subtree construction.
- Remaining:
  - None for this task scope.
- Notes:
  - Explicit per-archive rebuild, edit, merge, or split controls remain out of scope for this task.

### T021 - Clean up temporary schema migrations

- Status: pending
- Objective: Remove development-stage compatibility migrations once schema stabilizes for release.
- Scope:
  - Identify migration paths that only address active-development DB drift.
  - Define cutover criteria for removing temporary migrations.
  - Simplify init_database schema setup after cutover.
  - Verify clean initialization and registration on fresh DB.
- Acceptance criteria:
  - The objective is implemented without violating project constraints.
  - Relevant configured checks pass, and user verification is recorded where required.
- Implemented:
  - None.
- Verification:
  - Not run.
- Remaining:
  - All implementation and verification remain.
- Notes:
  - None.

### T022 - Migrate project tracking docs to AGENTS and TASKS

- Status: completed
- Objective: Align repository tracking files with the agentic-coding-templates AGENTS and TASKS structure.
- Scope:
  - Replace legacy AGENTS operating notes with template-aligned repository instructions.
  - Move project objective and task ledger authority from project.md to TASKS.md.
  - Keep existing task states and evidence preserved under stable task IDs.
- Acceptance criteria:
  - AGENTS.md and TASKS.md are present and template-aligned for this repository.
  - Existing mainline task statuses are preserved.
  - Legacy project.md no longer acts as the active task ledger.
- Implemented:
  - AGENTS.md was rewritten to a template-aligned, repository-specific operating guide.
  - TASKS.md was created with migrated objective, constraints, active-task metadata, full task ledger, and decisions.
  - project.md was converted to a migration note that points to TASKS.md.
  - AGENTS.md was extended with Project learnings and User handoff and action requests sections.
  - README.md was updated from template boilerplate to repository-specific guidance aligned with AGENTS.md and TASKS.md.
- Verification:
  - Documentation consistency review completed across AGENTS.md, TASKS.md, and project.md.
  - Documentation consistency review completed across AGENTS.md, TASKS.md, project.md, and README.md after the follow-up update.
- Remaining:
  - None.
- Notes:
  - This is a documentation-process migration task.

### T023 - Support configurable app data storage location

- Status: pending
- Objective: Allow users to choose where database and related storage files are placed, including thumbnail cache files.
- Scope:
  - Define a user-configurable storage root for application data.
  - Relocate or initialize database and thumbnail cache under the configured root.
  - Validate configured path accessibility, free-space constraints, and error reporting.
  - Define migration behavior from existing default location to configured location.
  - Keep behavior deterministic across startup, registration, and maintenance workflows.
- Acceptance criteria:
  - The objective is implemented without violating project constraints.
  - Relevant configured checks pass, and user verification is recorded where required.
- Implemented:
  - None.
- Verification:
  - Not run.
- Remaining:
  - All implementation and verification remain.
- Notes:
  - Priority is lower than current main functionality tasks and deferred past the first operating evaluation checkpoint.
  - Per D011, live SQLite DB and thumbnail cache stay on local storage (local storage has sufficient capacity once T029 fixes the archive-extraction leak); future T023 should target alternate local drives, warn against UNC/SMB paths for live SQLite DBs, and consider explicit DB backup/snapshot to NAS if portability is desired.

### T024 - Improve registration performance for network storage

- Status: completed
- Objective: Reduce registration latency and redundant I/O overhead for CIFS or SMB-hosted media without changing correctness guarantees.
- Scope:
  - Remove avoidable multi-pass directory traversal overhead.
  - Improve sequential hashing throughput for high-latency network reads.
  - Identify and document further optimization candidates for phased follow-up.
- Acceptance criteria:
  - The objective is implemented without violating project constraints.
  - Relevant configured checks pass, and user verification is recorded where required.
- Implemented:
  - Registration file discovery was changed from two full directory traversals to a single discovery pass reused for both totals and processing.
  - Hashing read chunk size was increased from 8 KiB to 1 MiB to reduce read-call overhead on network storage paths.
  - Added registration performance telemetry in `register_folder` results: `hashed_bytes` plus phase timing fields (`discovery_elapsed_ms`, `processing_elapsed_ms`, `postprocess_elapsed_ms`, `total_elapsed_ms`) to support repeatable before-versus-after benchmarking without changing registration correctness behavior.
  - Added persistent benchmark-run capture in SQLite (`registration_benchmark_runs`) and a `list_registration_benchmarks` command so registration timing and hashed-byte metrics can be reviewed across multiple runs.
  - Added frontend benchmark visibility for T024: registration results now show hashed-byte and phase-timing metrics, and a `Recent Registration Benchmarks` panel with refresh control reads persisted runs from `list_registration_benchmarks`.
  - Added frontend benchmark comparison workflow for T024: per-folder latest-versus-previous deltas for total time, processing time, and hash throughput are now computed and displayed to support quick before-versus-after assessment.
  - Added runtime-selectable registration performance options for measurement scenarios: discovery mode (`single` or `double` pass) and hash chunk size (`--bench-hash-chunk-kib`).
  - Added benchmark CLI mode to the desktop binary (`--register-benchmark`) with options for registration paths, startup delay, DB path override, preset selection (`with` or `without` T024 improvements), run count, and JSON output file.
  - Added DB-path override support in backend DB opening logic for benchmark runs (`THUMBSCONTAINER_DB_PATH_OVERRIDE`) so benchmark DB state can be isolated per scenario.
  - Reworked benchmark harness script `scripts/t024-benchmark-harness.ps1` into an app-driven wrapper that runs the real registration benchmark mode for both presets and writes pre/post JSON artifacts plus a delta report.
  - Extended `scripts/t024-benchmark-harness.ps1` to execute cold and warm scenarios in one command (`-Modes cold,warm`) with optional warmup runs and per-scenario artifact labeling.
  - Fixed fresh-database schema initialization for archive virtual metadata by inspecting columns after `CREATE TABLE`, preventing duplicate-column migration failures during isolated benchmark DB runs.
  - Documented next-step candidates: metadata-assisted change detection policy, batched DB transactions for registration writes, and configurable hashing or preview strategy for remote shares.
  - Defined and accepted T024 policy guardrails for optional reduced hashing or metadata-fast paths: default registration remains full-hash and correctness-preserving; any future faster path must be explicit opt-in, clearly labeled as non-default evidence mode, and must not replace canonical hash-based identity used by duplicate and move-safety behavior.
- Verification:
  - `npm run check` passed.
  - `npm run build` passed.
  - `cargo check` passed.
  - `cargo test --lib` passed (9 passed, 0 failed).
  - Latest milestone checks passed: `cargo check`; `cargo test --lib` (14 passed, 0 failed).
  - Latest milestone checks passed: `cargo check`; `cargo test --lib` (15 passed, 0 failed).
  - Latest milestone checks passed: `npm run check`; `cargo check`; `cargo test --lib` (15 passed, 0 failed).
  - Latest milestone checks passed: `npm run check` (0 errors, 0 warnings).
  - User verification provided three registration benchmark runs on representative datasets:
    - Run A: scanned 21 files, hashed 3.5 GB, processing 16m 39.4s, total 16m 39.4s, throughput 3.59 MiB/s.
    - Run B: scanned 370 files, hashed 3.3 GB, processing 14m 48.9s, total 14m 52.3s, throughput 3.79 MiB/s.
    - Run C: scanned 602 files, hashed 455.9 GB, processing 777m 59.1s, total 778m 0.2s, throughput 10.00 MiB/s.
  - User verification confirms registration time is processing-dominated; discovery and postprocess durations are negligible in comparison on these runs.
  - Latest milestone checks passed: `cargo check`; `cargo test --lib` (15 passed, 0 failed).
  - App-driven benchmark CLI smoke test passed on a local sample folder for both presets (`without` and `with`) and produced expected JSON artifacts and report output via `scripts/t024-benchmark-harness.ps1`.
  - Cold and warm combined-mode smoke test passed via `scripts/t024-benchmark-harness.ps1 -Runs 1 -Modes cold,warm -WarmupRuns 1`, producing both scenario sections and labeled artifacts in `report.md`.
  - User-run harness results were captured with one benchmark target (`-Runs 3 -Modes cold,warm -WarmupRuns 1`, path intentionally redacted):
    - Cold scenario median improved from `1413.88s` (`without`) to `448.65s` (`with`), delta `-965.23s` (`-68.27%`).
    - Warm scenario median improved from `363.55s` (`without`) to `358.91s` (`with`), delta `-4.65s` (`-1.28%`).
    - Throughput medians increased from `9.26` to `9.86 MiB/s` (`+6.47%`) for cold and from `11.81` to `11.96 MiB/s` (`+1.24%`) for warm.
    - Cold `without` runs showed high variance (`461.85s` to `1413.88s`), while warm runs were tightly clustered for both presets.
  - Attempted strict baseline execution from pre-T024 commit `76d4545` in an isolated worktree. The baseline entrypoint (`src-tauri/src/main.rs`) only calls `tauri_app_lib::run()` and the pre-T024 backend has no `--register-benchmark` CLI options, so the same non-interactive harness command cannot be executed on both revisions without backporting instrumentation.
  - User approved Option A to accept the validated `without` vs `with` preset comparison as the pre/post proxy baseline for T024 performance evidence.
  - User approved policy closure for optional fast-path behavior with explicit correctness guardrails and non-default opt-in constraints.
- Remaining:
  - None.
- Notes:
  - Current improvements are low-risk and preserve existing registration correctness semantics.
  - Throughput variability across datasets is expected because file size distribution, network conditions, and media mix differ significantly between runs.
  - Future fast-path experimentation remains permissible only under explicit opt-in and must preserve canonical full-hash semantics for persisted identity.

### T025 - Expand media and archive extension targeting

- Status: completed
- Objective: Extend file-type targeting for requested video, image, and potential archive extensions while preserving deterministic behavior and clear fallback outcomes.
- Scope:
  - Add requested video extensions to container and thumbnail kind detection.
  - Add requested image extensions to image detection and archive image candidate scanning.
  - Add potential archive extensions to archive container detection for processing attempts.
  - Identify extensions that remain tool-dependent or require deeper implementation.
- Acceptance criteria:
  - The objective is implemented without violating project constraints.
  - Relevant configured checks pass, and user verification is recorded where required.
- Implemented:
  - Added video targeting for `3gp`, `asf`, `divx`, `flv`, `m2t`, `m2ts`, `m4v`, `mov`, `mpeg`, `mpg`, `ogm`, `rm`, `swf`, `ts`, `vg2`, and `wmv`.
  - Added image targeting for `bmp` and `jpe` in general image detection and thumbnailable-kind routing.
  - Added archive-container targeting for `iso` and `pdf` so they can flow through archive container handling paths.
  - Expanded backend regression tests to assert full extension-list coverage for all newly targeted video, image, and archive extensions.
  - Added reproducible capability probe script `scripts/t025-extension-probe.ps1` that reports ffmpeg demuxer support and 7z format support for T025 extensions.
- Verification:
  - `cargo check` passed.
  - `cargo test --lib` passed (14 passed, 0 failed), including `detect_container_type_covers_added_extensions`.
  - `pwsh -NoProfile -File ./scripts/t025-extension-probe.ps1` produced `scripts/t025-extension-probe/report.md` with current environment capability results:
    - ffmpeg demuxer probe reports support for all added video extensions except `vg2` (reported as `unknown` due to no deterministic demuxer mapping).
    - 7z format probe reports `iso` supported and `pdf` tool-dependent.
  - User verification confirmed representative-folder registration succeeds for `vg2` and `pdf`, both are recognized as targeted types, and both currently produce no preview images in this environment.
- Remaining:
  - None.
- Notes:
  - PDF-as-archive and ISO extraction depend on external tool capability and may skip gracefully when extraction or decoding support is unavailable.
  - The capability probe validates tool support signals only; representative-file outcomes are now recorded and should be treated as environment-dependent evidence.
  - Current accepted outcome for T025 is extension targeting plus explicit identification of tool-dependent preview gaps (`vg2` and `pdf`) for future deeper implementation.

### T026 - Repair stale file references and quarantine cleanup in the database

- Status: completed
- Objective: Allow the user to repair DB state after files are deleted outside the app and clean up stale quarantine directory references and orphaned metadata.
- Scope:
  - Scan DB records for file paths that no longer exist on disk.
  - Scan quarantine history for paths that reference quarantine directories no longer on disk.
  - Remove stale file records and orphaned links in a transaction.
  - Remove stale thumbnail and container metadata tied to missing files.
  - Remove stale quarantine history entries whose quarantine directories have been cleaned up externally.
  - Surface the cleanup result to the user as a visible maintenance summary.
  - Keep the operation explicit and non-destructive to the filesystem beyond the DB-state cleanup itself.
- Acceptance criteria:
  - The objective is implemented without violating project constraints.
  - Relevant configured checks pass, and user verification is recorded where required.
- Implemented:
  - Added `repair_stale_file_references_for_connection` to detect missing files and missing quarantine directories, then remove stale DB rows in a single transaction.
  - Added a Tauri command `repair_stale_file_references` for explicit user-triggered maintenance.
  - Removed stale file metadata, orphaned file-container links, stale thumbnail rows, stale file ratings/tags, and orphaned container records caused by stale file deletions.
  - Removed stale `duplicate_quarantine_history` rows when the underlying file or quarantine directory is no longer present.
  - Added a regression test covering stale file references and stale quarantine cleanup.
- Verification:
  - `cargo test --lib repair_stale_file_and_quarantine_records_removes_missing_paths -- --nocapture` passed (1 passed, 0 failed).
  - `cargo test --lib` passed (14 passed, 0 failed).
- Remaining:
  - None.
- Notes:
  - This is a maintenance command, separate from T010 duplicate workflow logic, because stale deletions and external cleanup are rare but should still be repairable without risking silent destructive behavior.
  - The repair is explicit and user-triggered, not silently auto-run on startup or on every duplicate action.
  - Scope includes both stale file references (from external file deletion) and stale quarantine directory references (from external quarantine folder cleanup).
  - The frontend maintenance panel now exposes the same explicit repair action as a visible button and is wired to `repair_stale_file_references`.

### T027 - Scale search indexing and tag-discovery workflows

- Status: completed
- Objective: Keep file and container search responsive and usable with very large libraries and large tag vocabularies.
- Scope:
  - Expand tag search behavior beyond single exact match where needed for practical discovery at scale.
  - Add backend support for tag suggestion or completion flows suitable for large tag sets.
  - Tune or extend indexing for text and tag lookups used by search entry points.
  - Keep query semantics deterministic and migration-safe for existing databases.
- Acceptance criteria:
  - The objective is implemented without violating project constraints.
  - Relevant configured checks pass, and user verification is recorded where required.
- Implemented:
  - Added a bounded, case-insensitive tag-prefix lookup that returns at most 50 names and escapes SQL LIKE wildcard characters in user input.
  - Added a case-insensitive tag-name index to support ordered prefix suggestions without loading file-tag associations.
  - Added a Search panel picker that can transfer a selected tag into the exact Search filter or the selected file's Classification editor; the picker is collapsed by default to keep Search focused.
  - Replaced comma-separated Classification tag editing with removable tag chips and a direct add field; Enter or the Add tag button applies input locally, while the existing Save Classification action persists changes.
  - Added a collapsed, prefix-filtered existing-tag picker directly to Classification and explained when a file must be selected before editing.
  - Deduplicated tags added from comma-separated input and retained existing-tag selection from Search.
  - Tag suggestions refresh after classification saves and report lookup errors in the UI.
- Verification:
  - `cargo test --lib search_tags` passed (2 passed, 0 failed).
  - `cargo test --lib` passed (41 passed, 0 failed, 16 ignored).
  - `cargo check` passed.
  - `fnm env --use-on-cd | Out-String | Invoke-Expression; npm run check` passed (`svelte-check found 0 errors and 0 warnings`).
  - After the Classification editor update, VS Code diagnostics for `src/routes/+page.svelte` reported no errors; this is not a substitute for the configured Svelte check.
  - The user confirmed the updated Classification UI: using the existing-tag picker, adding and removing a tag, saving, reloading, and seeing the persisted tags (2026-11-30).
- Remaining:
  - None.
- Notes:
  - Results are capped at 50; users can narrow the list by typing a tag prefix.
  - This task is intentionally separated from T013 to deliver immediate search usability and latency improvements for large libraries before broader classification-schema expansion.
  - User feedback: the previous Classification UI was painful for ordinary use. The tag-specific polish is user-confirmed; cross-application usability is tracked separately in T028.

### T028 - Restructure UI shell, navigation, and baseline ergonomics

- Status: pending
- Objective: Replace the single-scroll developer prototype layout with a modular, everyday tabbed shell and fix baseline layout/ergonomic defects.
- Scope:
  - Split `src/routes/+page.svelte` into modular components behind clear top-level navigation (`Browse & Search`, `Register`, `Duplicates`, `Maintenance/Diagnostics`).
  - Add a persistent top/bottom status and background-job progress bar visible across all views, and lazy-load data for inactive tabs.
  - Fix global CSS (`input { width: 100%; }` breaking checkboxes), format byte sizes with `formatBytes()`, update app title and default window dimensions in `tauri.conf.json`, and relocate registration benchmark telemetry into Diagnostics.
- Acceptance criteria:
  - Core workflows are organized into focused views without cluttering everyday browsing/classification, and responsive accessibility/error reporting are preserved.
  - Configured frontend checks and build pass, and Windows UI verification confirms the updated shell.
- Implemented:
  - None; the tag editor improvements remain tracked under T027.
- Verification:
  - Not run.
- Remaining:
  - Implement modular tabbed shell, persistent status/job bar, lazy tab loading, CSS/formatting/window-default fixes, and Diagnostics relocation.
- Notes:
  - Re-scoped from the original broad UI umbrella into the shell/ergonomics slice (Phase 2); integrated preview, external open, and classification triage UI are tracked in T031, and container-first classification backend/search work is tracked in T032.

### T029 - Restore background thumbnail and archive job pipeline and fix archive extraction leak

- Status: completed
- Objective: Decouple heavy thumbnail generation and archive extraction from registration while eliminating unbounded `%AppData%` disk leaks and enabling safe concurrent DB access.
- Scope:
  - Restore a serialized background worker queue (`D002`) for video/image/archive thumbnails and archive virtual hierarchy construction so `register_folder` completes after hashing and core DB metadata persistence.
  - Enable SQLite `PRAGMA journal_mode = WAL` and `PRAGMA busy_timeout` in `open_db` for safe concurrent UI and background job access on local storage (`D011`).
  - Consolidate archive thumbnail generation and archive virtual-hierarchy construction into a single `7z` extraction pass per archive and delete temporary `archive_extract*` directories immediately on completion or failure.
  - Add maintenance cleanup (and inspect reporting) for previously leaked `archive_extract` and `archive_extract_virtual` directories under `%AppData%`.
- Acceptance criteria:
  - Registration returns after metadata persistence while background thumbnail/archive jobs report progress, final counts, and last-error details without blocking UI reads/edits.
  - Temporary archive extraction directories do not accumulate after registration/backfill, and Maintenance can detect and clean previously leaked extraction directories.
  - Relevant Rust and frontend checks pass, and Windows verification confirms responsiveness, progress reporting, and `%AppData%` disk hygiene.
- Implemented:
  - Added `configure_db_connection` in `open_db` enabling `busy_timeout` (`5,000 ms`), `PRAGMA foreign_keys = ON`, and `PRAGMA journal_mode = WAL`.
  - Added RAII `TempExtractDir` with active extraction directory tracking (`active_archive_extract_dirs`) so temporary extraction folders delete automatically on completion or error.
  - Consolidated archive thumbnail generation (`generate_archive_thumbnail_set_from_extracted_dir`) and archive virtual hierarchy construction (`rebuild_archive_virtual_hierarchy_from_extracted_dir`) into a single `7z` extraction pass (`extract_archive_to_temp_dir` + `process_archive_thumbnails_and_virtual_hierarchy`), while preserving cleanup on `generate_archive_thumbnail_set` (backfill) and `rebuild_archive_virtual_hierarchy` (archive moves).
  - Extended `ThumbnailMaintenanceResult`, `inspect_thumbnail_cache`, `cleanup_thumbnail_cache`, and frontend maintenance reporting (`stale_archive_extract_dirs`, `removed_archive_extract_dirs`) to detect and remove previously leaked `archive_extract` and `archive_extract_virtual` directories without touching active extractions.
  - Restored `ThumbnailJobQueue` (`enqueue_job`, `pop_job`, `ensure_worker`), `thumbnail-job-progress` event emission, `process_thumbnail_job`, `process_thumbnail_file_task`, `enqueue_thumbnail_task`, and debug failure marker injection (`THUMBS_BG_FAIL_MARKER` / `__fail_bg__`), decoupling heavy thumbnail and archive hierarchy work from `register_folder_blocking` into `register_folder` background jobs.
  - Hardened the frontend `thumbnail-job-progress` listener in `src/routes/+page.svelte` to ignore only stale out-of-order job IDs without dropping updates if `folderPath` changes while a job runs.
  - Added 5 unit tests covering WAL/busy_timeout/FK configuration, RAII temp-dir cleanup, active-safe stale extract cleanup, FIFO job queue/task kind mapping, and debug failure-marker matching.
- Verification:
  - `cargo check` (in `src-tauri`): passed (0 errors, 0 warnings).
  - `cargo test --lib` (in `src-tauri`): passed (`46 passed; 0 failed; 16 ignored`).
  - `npm run check`: passed (`svelte-check found 0 errors and 0 warnings`).
  - `npm run build`: passed (production static build written to `build`).
  - User verification on Windows desktop (`2026-12-01`):
    - `Inspect thumbnails` reported `14570` referenced files, `1172` orphaned cache files, and `271` stale extract dirs (`141` in `archive_extract`, `130` in `archive_extract_virtual`), matching disk state.
    - `Cleanup thumbnails` removed `1172` orphan files and `271` stale extract dirs (`archive_extract_virtual` removed, `archive_extract` emptied; remaining stale/orphan counts `0`).
    - Registering a 3-file folder (image, archive, video; `13.9 MB` hashed in `1.47 s`) queued `4` tasks and background job finished `4/4 succeeded, 0 failed` with previews shown.
    - Adding a `1.7 GB` video and re-registering queued `2` tasks and background job finished `2/2 succeeded, 0 failed` with previews shown (background progress status appeared briefly before completion; long in-flight UI interaction was not tested due to short thumbnail duration).
    - Post-run `archive_extract` contained no subdirs, `Inspect thumbnails` reported `14634` referenced files with `0` orphan cache files and `0` stale extract dirs, and no console errors occurred.
- Remaining:
  - None.
- Notes:
  - Addresses the silent regression of T009/D002 introduced in commit `7192b34`.

### T030 - Add UI registration performance controls, media-only filtering, and folder-container identity preservation

- Status: pending
- Objective: Expose incremental-scan controls in the UI, restrict scanning to target media/archive files, and preserve `image_folder`/`virtual_group`/`archive_virtual` container identities across moves and rebuilds.
- Scope:
  - Expose an opt-in `Skip unchanged (path + size + modified)` toggle in the Register UI while keeping full-hash registration as the default correctness path (`D007`).
  - Filter folder scans to recognized media and archive extensions (`D010`) and skip `.thumbscontainer_quarantine` directories.
  - Cache `find_archive_extractor()` lookup instead of probing `7z -h` per archive, and keep hashing timing separate from background thumbnail timing in registration telemetry.
  - Fix `image_folder` vs `virtual_group` detection (real subdir check and ignoring non-media files), preserve `image_folder`/`virtual_group` `container_id` across folder moves/renames (matching via moved child image containers) and in-place type flips, and stabilize `archive_virtual` container IDs by `(archive_container_id, virtual_path)` on rebuild.
- Acceptance criteria:
  - Opt-in unchanged-file skip accelerates warm UI re-registration without altering default full-hash semantics.
  - Non-media files and `.thumbscontainer_quarantine` are excluded from registration, and `image_folder` containers retain identity across folder moves/renames.
  - Relevant Rust tests, frontend checks, and real-folder cold/warm Windows measurements pass.
- Implemented:
  - None.
- Verification:
  - Not run.
- Remaining:
  - All implementation and verification remain.
- Notes:
  - Prerequisite for preserving container-level tags/ratings (`T032`/`D009`) when image folders move on disk.

### T031 - Build integrated container preview, external-open, and classification triage UI

- Status: pending
- Objective: Make browsing, previewing, opening, and classifying containers practical for everyday real-library use.
- Scope:
  - Build a master–detail container Browse/Search inspector showing display name, source path, formatted size, created datetime, full thumbnail or 16-slot preview grid, and `Open File` / `Open Folder` actions via existing `tauri-plugin-opener` (`opener:default`).
  - Display tags and rating directly in result rows; provide 1-click rating buttons with clear control, tag chips with prefix picker, and keyboard-friendly Save + Next/Previous item stepping.
  - Add pagination (or load-more) with total match counts and sorting, `Untagged` / `Unrated` filters, and multi-select bulk tag/rating assignment.
- Acceptance criteria:
  - Users can inspect previews, open media externally or reveal containing folders, filter untagged/unrated items, step through results, and bulk-assign tags/ratings cleanly.
  - Configured frontend checks/build pass and Windows UI verification confirms the triage workflow.
- Implemented:
  - None.
- Verification:
  - Not run.
- Remaining:
  - All implementation and verification remain.
- Notes:
  - Uses already-permitted `tauri-plugin-opener` (`opener:default`) without requiring new dependencies or capabilities (`D004`).

### T032 - Move classification to container-first model with migration and container search filters

- Status: pending
- Objective: Unify classification (`tags` and `ratings`) on containers (`video`, `archive`, `image_folder`, `virtual_group`, `combined`, `archive_virtual`, and individual `image` containers) with migration-safe persistence and search support.
- Scope:
  - Add `container_tags` and `container_ratings` tables (with appropriate indexes) and migrate existing `file_tags`/`file_ratings` via `file_containers` in a backward-compatible, migration-safe way (`D009`).
  - Support classifying containers individually and in bulk across all container types, including individual `image` containers on drill-down.
  - Extend container search and listing to filter by tags, minimum rating, and untagged/unrated state, defaulting Browse/Search to top-level work containers (hiding child `image` containers inside `image_folder`/`virtual_group` unless expanded or explicitly included), while keeping `T010` duplicate comparison linked to file-container tags/ratings.
- Acceptance criteria:
  - Existing `file_tags` and `file_ratings` migrate cleanly to container classification without data loss.
  - Container search supports tag, rating, and untagged/unrated filters across `image_folder`, `archive`, `video`, `virtual_group`, and `combined` containers, and duplicate comparison continues displaying file tags/ratings.
  - Backend migration/search tests and frontend checks pass, and Windows verification confirms `image_folder` and archive classification parity.
- Implemented:
  - None.
- Verification:
  - Not run.
- Remaining:
  - All implementation and verification remain.
- Notes:
  - See `D009` for container-first semantics and individual `image` container behavior.

### T033 - Optimize cold-registration and thumbnail-generation throughput if measurements warrant it

- Status: pending
- Objective: Improve cold-registration and background thumbnail-generation throughput only if post-`T029`/`T030` real-folder measurements identify a clear bottleneck.
- Scope:
  - Measure real-folder cold hashing and background thumbnail generation after `T029` and `T030` are in place.
  - If warranted by measurements, implement targeted throughput gains (for example, bounded concurrency, fewer `ffmpeg` process spawns per video, or faster static-image thumbnailing) while keeping registration correctness and UI responsiveness intact.
- Acceptance criteria:
  - Any optimization is preceded by a measured baseline from `T029`/`T030` and demonstrates worthwhile improvement on representative real folders without breaking correctness or cancellation.
- Implemented:
  - None.
- Verification:
  - Not run.
- Remaining:
  - Contingent on post-`T029`/`T030` measurement results.
- Notes:
  - Conditional Phase 1 follow-up; skip if `T029` + `T030` throughput is already sufficient to reach Phase 2 and evaluation.

## Decisions

### D001 - Require user-driven duplicate removal

- Date: 2026-08-02
- Status: accepted
- Decision: Duplicate detection may propose candidates, but the application must not automatically remove them.
- Rationale: Hash or metadata matches can be ambiguous, and removal is destructive.
- Consequences:
  - T010 must provide comparison and explicit confirmation.
  - Initial removal should use Recycle Bin or a similarly recoverable mechanism.
- Related tasks: T010

### D002 - Use background jobs for heavy thumbnail work

- Date: 2026-08-02
- Status: accepted
- Decision: Complete registration after metadata persistence and run heavy thumbnail work through serialized background jobs with progress and error reporting.
- Rationale: Interactive registration must remain responsive while expensive media processing continues.
- Consequences:
  - Frontend state must distinguish registration completion from thumbnail-job completion.
  - Final job events must preserve meaningful failure information.
- Related tasks: T005, T006, T007, T008, T009

### D003 - Compress single-child virtual archive paths

- Date: 2026-08-02
- Status: accepted
- Decision: Apply recursive single-child compression unconditionally to archive-derived virtual container hierarchies.
- Rationale: Linear path-only levels add navigation depth without meaningful grouping value.
- Consequences:
  - The behavior is not configurable in initial T020 implementation.
  - Display identity must still retain the full relative archive path.
- Related tasks: T012, T020

### D004 - Require approval for dependency and capability changes

- Date: 2026-08-02
- Status: accepted
- Decision: Prior user approval is required for npm packages, Rust crates, Tauri plugins, dependency upgrades, feature changes, capabilities, and permissions.
- Rationale: These changes affect maintenance, binary footprint, security scope, and reproducibility.
- Consequences:
  - Agents may inspect and propose changes but may not mutate manifests or lockfiles before approval.
- Related tasks: all future tasks

### D005 - TASKS.md is the authoritative task ledger

- Date: 2026-09-01
- Status: accepted
- Decision: Replace project.md task tracking with TASKS.md as the canonical objective and task-state record.
- Rationale: Align repository workflow with the AGENTS and TASKS template model and avoid split sources of truth.
- Consequences:
  - Agents must update TASKS.md in the same work cycle as implementation changes.
  - project.md remains a compatibility pointer and must not be used for active task updates.
- Related tasks: T022

### D006 - Use quarantine move as initial duplicate delete behavior

- Date: 2026-09-01
- Status: accepted
- Decision: Implement duplicate delete as a two-step explicit lifecycle: first move to quarantine (recoverable), then optional explicit purge (permanent deletion).
- Rationale: Large media files can make cross-drive quarantine costly, and the workflow needs clear recoverability plus explicit final deletion control.
- Consequences:
  - Quarantine should use a same-location directory when possible to avoid avoidable copy cost.
  - Undo and Purge actions must remain explicit and user-confirmed.
  - Automatic purge on app exit is not enabled by default; it requires a separate explicit policy decision.
- Related tasks: T010

### D007 - Keep full-hash registration as default correctness path

- Date: 2026-09-30
- Status: accepted
- Decision: Default registration behavior remains full-hash and correctness-preserving. Any reduced-hashing or metadata-fast path may be added only as explicit opt-in and must be clearly labeled as non-default evidence or experiment mode.
- Rationale: Network-share performance pressure exists, but canonical identity and duplicate or move safety must not regress through probabilistic or partial-identification defaults.
- Consequences:
  - Canonical persisted identity continues to rely on full hashing in default registration workflows.
  - Future faster paths must be isolated behind explicit user or operator choice and must not silently replace default semantics.
  - Benchmark or experiment output for faster paths must remain distinguishable from default correctness-mode evidence.
- Related tasks: T024

### D008 - Retain unassigned tag definitions until explicit removal

- Date: 2026-11-30
- Status: accepted
- Decision: Removing a tag assignment from a file must not automatically delete the tag definition. Support for removing an unused tag definition may be added as an explicit user-initiated action.
- Rationale: A tag with no current file assignments is not necessarily unwanted; automatic cleanup could remove vocabulary the user intends to reuse.
- Consequences:
  - Preserve unassigned tag definitions by default.
  - Any future deletion UI must target the explicitly selected unused tag and clearly confirm the action; do not implement automatic pruning.
- Related tasks: T013

### D009 - Adopt container-first classification while keeping individual image containers classifiable

- Date: 2026-11-30
- Status: accepted
- Decision: Attach classification (`tags` and `ratings`) to `containers` rather than directly to `files`, unifying `video`, `archive`, `image_folder`, `virtual_group`, `combined`, `archive_virtual`, and individual `image` containers under one classification model.
- Rationale: `image_folder` behaves conceptually as an image archive and must support folder-level tags and ratings alongside `archive` and `video` containers; splitting classification only on `files` forces users to tag individual images instead of logical works.
- Consequences:
  - Individual `image` containers remain classifiable when expanded or targeted directly (because each registered image has a 1:1 `image` container), while default Browse/Search shows top-level work containers and hides child `image` containers inside `image_folder`/`virtual_group` unless expanded or explicitly included.
  - Tags and ratings assigned to an `image_folder` belong to the folder container (preserved across folder moves via `T030`) and are not automatically duplicated onto child `image` files.
  - Physical duplicate detection and quarantine (`T010`) remain file-level (`files`), reading classification through `file_containers` for duplicate comparison.
  - Existing `file_tags` and `file_ratings` migrate cleanly to container classification under `T032`.
- Related tasks: T013, T028, T030, T031, T032

### D010 - Register only recognized media and archive extensions

- Date: 2026-11-30
- Status: accepted
- Decision: Limit folder registration to recognized media and archive extensions (video, image, archive) and skip `.thumbscontainer_quarantine` directories.
- Rationale: Scanning and hashing non-media files (`Thumbs.db`, `desktop.ini`, `.txt`, `.nfo`, etc.) and quarantined folders wastes I/O, clutters the database, and causes pure image folders to be misclassified as `virtual_group` instead of `image_folder`.
- Consequences:
  - Non-media files are excluded during registration discovery and are neither hashed nor persisted.
  - `image_folder` detection evaluates recognized media/archive contents and real subdirectories without OS/metadata clutter demoting image folders.
  - Additional extensions can be added explicitly when concrete media formats are needed (aligned with `T025`).
- Related tasks: T025, T030

### D011 - Keep live SQLite database and thumbnail cache on local storage

- Date: 2026-11-30
- Status: accepted
- Decision: Keep the live SQLite database (especially with `WAL` mode for concurrent background jobs) and thumbnail cache on local storage rather than network shares (SMB/CIFS).
- Rationale: SQLite locking and `WAL` shared-memory semantics are unsafe over SMB/CIFS and vulnerable to transient network drops, while thumbnail/page I/O suffers severe network latency compared to local storage (local storage comfortably covers DB and PNG/thumbnail cache sizes once `T029` eliminates the archive extraction leak).
- Consequences:
  - Default storage remains local `%AppData%`; `open_db` can safely enable `WAL` and `busy_timeout` for concurrent background thumbnail/archive work (`T029`).
  - Future configurable storage (`T023`) should target alternate *local* drives, warn against UNC/SMB paths for live databases, and treat any NAS copy as an explicit backup/snapshot (for example, `VACUUM INTO`) rather than a live mount.
- Related tasks: T023, T029

## Blocked items

- None.

## Cancelled items

- None.

## Backlog

- Additional supported media formats may be proposed when concrete use cases and extractor or decoder behavior are known.

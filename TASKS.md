# TASKS.md

## Project objective

Develop a Windows desktop application for registering, organizing, previewing, classifying, searching, grouping, and safely deduplicating media files represented as image-oriented containers, including images, videos, folders, and archives.

## Scope and constraints

- In scope: registration, metadata persistence, thumbnails, search, classification, container hierarchy, maintenance, and user-driven duplicate management.
- Out of scope: automatic duplicate deletion and unconfirmed destructive cleanup.
- Deployment target: Windows desktop using Tauri v2, SvelteKit, TypeScript, Rust, and SQLite.
- Important constraints: ffmpeg.exe and ffprobe.exe are available in PATH; archive extraction depends on 7z or 7za; long-running operations must preserve UI responsiveness; executable and UI milestones require user verification when not fully testable by the agent.

## Current status

The project has a buildable desktop baseline with completed registration, persistence, classification search, container modeling, registration progress controls, image/video/archive previews, thumbnail maintenance, background thumbnail jobs, archive diagnostics, archive-derived virtual container hierarchy, combined-container UX and search semantics, and a persisted nested-archive traversal policy. Dedupe flow, creation-datetime persistence/search criteria, network-storage registration baseline tuning, extension targeting, and stale-reference repair are completed. Remaining priorities are TB-scale performance hardening, large-library search and tag-discovery ergonomics, classification schema evolution, release reliability, archive video previews, and migration cleanup.

## Active task

- Task: T014
- Current step: Registration write-path batching fix and low-risk search/index optimization slice implemented; backend and user verification for this slice recorded.
- Next step: Capture representative benchmark/query-plan artifacts and continue the next measured registration-throughput optimization slice.
- Waiting on: none
- Required action: none

## Current plan

This ordered list expresses the agreed execution order. Task IDs provide stable identity only; their numbering does not imply priority or sequence. Continue actionable active work first. Otherwise, select the first actionable item here, skipping work that is blocked or waiting on the user without silently reordering the plan.

Planning date: 2026-10-30

1. Phase 1 - T014 scale hardening (registration and search first)
  - Why now: target datasets are extremely large (TB order and high file counts), and current bottlenecks are most impactful in registration and search paths.
  - Deliverables:
    - Profile and optimize registration write path for large runs (including transaction strategy and DB write batching while preserving cancellation and correctness behavior).
    - Profile and tune high-frequency search/list queries with representative large-library datasets.
    - Add or adjust indexes based on measured query plans and benchmarks.
    - Record repeatable baseline and post-change benchmark evidence in repository scripts and TASKS verification logs.
  - Verification target: repeatable cold/warm benchmark deltas, query-plan evidence, and green `cargo check`, `cargo test --lib`, `npm run check`.
2. Phase 2 - T027 large-library search indexing and tag-discovery UX
  - Why next: with large libraries, discoverability speed and precision (especially by tags) is a core workflow, not an optional enhancement.
  - Deliverables:
    - Improve tag search from single exact-match only into scalable workflows (exact/prefix/contains modes or equivalent indexed strategy).
    - Add backend tag suggestion endpoint(s) and UI-assisted tag query input for large tag sets.
    - Define and implement indexing strategy for file/container text search and tag lookup that remains deterministic and migration-safe.
  - Verification target: regression tests for search semantics, benchmark snapshots on large datasets, and user validation of tag-search usability.
3. Phase 3 - T013 classification schema evolution
  - Why next: richer metadata editing should follow search/index groundwork so schema changes align with scalable query behavior.
  - Deliverables: multi-dimension ratings, tag normalization and suggestion support, migration-safe classification versioning.
  - Verification target: migration and backward-compatibility tests; UI checks for edit and bulk operations.
4. Phase 4 - T019 archive video previews
  - Why now-later: improves mixed-media archive usability, but lower urgency than scale and search constraints.
  - Deliverables: extracted-video detection, sampled representative frames, deterministic image-versus-video fallback rules aligned with traversal policy from T012.
  - Verification target: backend tests for fallback ordering and skip reasons; user validation on mixed archive datasets.
5. Phase 5 - T015 testing and release reliability
  - Why paired-later: reliability work should codify and protect the scale/search behavior added in Phases 1-4.
  - Deliverables: expanded backend/frontend regression coverage, Windows packaging/upgrade checklist, release readiness verification matrix.
  - Verification target: green automated checks and reproducible release checklist execution.
6. Phase 6 - T021 migration cleanup and T023 configurable storage
  - Why later: both remain important but are lower priority than core TB-scale performance and search correctness.
  - Deliverables: temporary-migration cutover and cleanup, configurable app-data root with deterministic initialization or relocation behavior.
  - Verification target: fresh-database initialization checks, migration-path checks, and user validation of custom storage-root behavior on Windows.

Cross-phase execution rules:
- Preserve D001 and never perform automatic destructive duplicate cleanup.
- Avoid dependency, plugin, capability, or permission changes without explicit user approval per D004.
- Keep long-running file, archive, hash, and media processing off the interactive path.
- Keep TASKS.md synchronized with each implementation milestone and verification run.
- Record verification succinctly per milestone and avoid repeating unchanged command-pass entries.
- Keep full-hash registration as the default correctness path per D007; faster optional modes must remain explicit opt-in and separately labeled.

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
  - None.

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
  - None.

### T014 - Harden performance at scale

- Status: in progress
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
- Verification:
  - `cargo check` passed.
  - `cargo test --lib` passed (17 passed, 0 failed), including:
    - `search_files_applies_created_datetime_bounds_inclusive`
    - `search_containers_applies_created_datetime_bounds_inclusive`
  - User verification on Windows desktop recorded:
    - `npm run check` passed (`svelte-check found 0 errors and 0 warnings`).
    - `npm run tauri dev` launched successfully; registration progress remained smooth; cancellation worked.
    - Search by filename, extension, datetime, tag, and rating worked.
    - Move-detection behavior was validated by renaming a registered file path and re-registering; path updated while assigned tag metadata remained preserved.
- Remaining:
  - Capture benchmark and query-plan evidence on representative large datasets to quantify this slice and identify the next bottleneck.
  - Evaluate optional registration fast path for unchanged files (path + size + modified timestamp match) with explicit opt-in rehash behavior, while keeping full-hash as default correctness path.
  - Continue with follow-up index and query tuning based on measured hotspots.
- Notes:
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
  - None.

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
  - Priority is lower than current main functionality tasks.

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

- Status: pending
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
  - None.
- Verification:
  - Not run.
- Remaining:
  - All implementation and verification remain.
- Notes:
  - This task is intentionally separated from T013 to deliver immediate search usability and latency improvements for large libraries before broader classification-schema expansion.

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

## Blocked items

- None.

## Cancelled items

- None.

## Backlog

- Additional supported media formats may be proposed when concrete use cases and extractor or decoder behavior are known.

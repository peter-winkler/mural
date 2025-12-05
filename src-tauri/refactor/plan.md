# Refactoring Plan - 2025-11-23

## Initial State Analysis

**Current Architecture:**
- Rust backend with Tauri framework
- HTTP bridge mode for development
- Steam integration for workshop downloads
- Download progress tracking system (newly added)
- Library database with collections
- Wallpaper manager with playlist support
- System service integration

**Problem Areas Identified:**
1. **27 compiler warnings** - unused imports, variables, and dead code
2. **Unreachable code** in lib.rs:610-732 (Tauri builder after return statement)
3. **Unused parameters** in steamcmd.rs (`password`, `two_factor_code`)
4. **Dead features** - playlist functionality entirely unused
5. **Dead features** - collection item management unused
6. **Inconsistent error handling** - some methods unused

**Dependencies:**
- External: tauri, axum, tokio, serde, reqwest, rusqlite
- Internal: steam, library, wallpaper, system modules

**Test Coverage:**
- Limited test coverage
- No integration tests found
- Some unit tests in steamcmd.rs

## Refactoring Tasks

### Priority 1: Quick Wins (Low Risk)
- [x] ~~Remove unused imports~~ (9 suggestions from cargo fix)
  - CollectionItem (2 locations)
  - Path, Command from steamcmd.rs
  - VoteData, WorkshopTag from steam/mod.rs
  - DownloadStatus from steam/mod.rs
  - DateTime from playlist.rs
  - PerformancePreset, Playlist, PlaylistItem, RotationMode

- [ ] Fix unused variables
  - `_password` and `_two_factor_code` in steamcmd.rs:143-144

- [ ] Remove unreachable code
  - lib.rs:610-732 (Tauri builder after early return)

### Priority 2: Dead Code Removal (Medium Risk)
- [ ] Remove unused playlist functionality
  - `wallpaper/playlist.rs` (entire file)
  - `Playlist`, `PlaylistItem`, `RotationMode`, `TimeRule` structs
  - `PlaylistManager` and all methods

- [ ] Remove unused collection functionality
  - `CollectionItem` struct in library/models.rs
  - `get_wallpaper_by_workshop_id` method
  - `update_last_used` method
  - `remove_from_collection` method
  - `get_collection_wallpapers` method

- [ ] Remove unused Steam methods
  - `get_popular_items` in steam/api.rs
  - `download_item` (anonymous) in steamcmd.rs
  - `delete_item` in steamcmd.rs
  - `ProgressCallback` type alias

- [ ] Remove unused service methods
  - `uninstall_service`
  - `start_service`
  - `stop_service`

- [ ] Remove unused wallpaper methods
  - `switch_wallpaper`
  - `monitor_health`

### Priority 3: Code Cleanup (Medium Risk)
- [ ] Consolidate error handling patterns
- [ ] Review and remove commented code
- [ ] Standardize logging approach
- [ ] Review module exports (steam/mod.rs has unused exports)

### Priority 4: Architecture Improvements (Higher Risk)
- [ ] Extract common HTTP error handling
- [ ] Consider separating Tauri and HTTP bridge modes better
- [ ] Review async task spawning patterns in steamcmd.rs

## Validation Checklist
- [ ] All unused imports removed
- [ ] No broken imports
- [ ] All tests passing (cargo test)
- [ ] Build successful (cargo build)
- [ ] Type checking clean (no warnings)
- [ ] No orphaned code
- [ ] Documentation updated (module docs)
- [ ] HTTP bridge mode still works
- [ ] Download progress tracking still works

## De-Para Mapping

| Before | After | Status | Risk |
|--------|-------|--------|------|
| Unused imports (9 items) | Removed | Pending | Low |
| `password` param | `_password` | Pending | Low |
| `two_factor_code` param | `_two_factor_code` | Pending | Low |
| lib.rs unreachable code | Removed | Pending | Low |
| playlist.rs | Deleted | Pending | Medium |
| CollectionItem | Removed | Pending | Medium |
| Unused DB methods (4) | Removed | Pending | Medium |
| Unused Steam methods (3) | Removed | Pending | Medium |
| Unused service methods (3) | Removed | Pending | Medium |
| Unused wallpaper methods (2) | Removed | Pending | Medium |

## Execution Strategy

1. **Phase 1: Auto-fixable warnings** (cargo fix)
2. **Phase 2: Manual unused variable fixes**
3. **Phase 3: Remove unreachable code**
4. **Phase 4: Remove dead features (playlist, collections)**
5. **Phase 5: Remove dead methods**
6. **Phase 6: Final validation and build**

## Risk Assessment

**Low Risk:**
- Removing unused imports (compiler-verified)
- Fixing unused variables
- Removing unreachable code

**Medium Risk:**
- Removing dead features (playlist, collection items)
- Removing unused methods (need to verify no hidden usage)

**High Risk:**
- None identified - all changes are removing unused code

## Rollback Strategy

- Git checkpoint before each phase
- Can revert individual commits if needed
- All code being removed is unused, so rollback is straightforward

## Notes

- The download progress tracking feature just added is working and will be preserved
- HTTP bridge mode must continue working for development
- Focus on removing truly dead code, not refactoring working code

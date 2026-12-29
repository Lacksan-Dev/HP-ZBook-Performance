# Lacksan desktop prototype

Run desktop.exe as a standard user in a test session. The default folder is the user's profile. A single directory argument selects another initial view. Desktop combines the per-user and Public Desktop known folders. The profile Desktop directory is the personal fallback. Programs lists local Start Menu shortcuts. Windows enumerates visible titled windows. Double-click or press Enter on a selected row to open it or request foreground focus. Up navigates to the parent. Refresh reloads the current view. Close the window to exit. No installation or shell registration.

The first build is a companion window. Future work includes packaged apps, desktop hosting, virtual folders, notifications, keyboard access, Explorer recovery and crash tests. Keep the stock shell running throughout development.

## Resizing and display scaling

The Windows 10 version 1607+ preview requests per-monitor DPI awareness for the UI thread and falls back to the inherited context if Windows declines both requests. Resize or maximize the window to reflow the toolbar, address and search fields, file views and taskbar. The initial frame and Windows DPI suggestions fit within the nearest monitor work area. The grid distributes spare horizontal space across columns. It scales private copies of four generic icons and keeps the previous image list if rescaling fails. Changes stay inside the preview process.

The Windows navigation test resizes a disposable probe and checks control bounds, keyboard selection and activation. Synthetic DPI inputs at 96, 120, 144 and 192 exercise the layout, font and image path. Only the probe accepts those inputs. These checks are separate from the timed grid trials. Physical mixed-DPI monitor transitions, display removal, icon sharpness and text clipping still need interactive verification.

## Monitor placement and recovery

With focus on the grid, list or toolbar in a restored window, press F8 to move to the next monitor or Shift+F8 to move back. The shortcut stays local to the preview and leaves address and search input alone. Work areas are ordered by left edge, then top edge. On a single display both commands bring the frame into bounds. When cycling, the preview remembers its last rectangle per work area in memory. A changed set of rectangles resets the saved positions on the next cycle. By default the preview uses one shell window.

Windows display-change and work-area notifications fit the restored frame to the nearest usable work area. This can bring a spanning window onto one screen. A minimized or maximized frame waits until restoration. Closing the preview discards the placement state.

On a disposable Windows runner, the test moves only its own probe off screen and sends simulated WM_DISPLAYCHANGE and SPI_SETWORKAREA notifications directly to it. `monitor.csv` records the synchronous message round trip through the window procedure. Verification of bounds and selection follows each sample. Trial zero warms up both cases. Ten trials alternate order and report the median and nearest-rank p95. These timings exclude physical disconnection, OS detection, painting and Explorer. Synthetic multi-monitor geometry tests cover negative coordinates, wraparound, resizing, duplicates and stale snapshots.

## Independent monitor previews

Run `desktop.exe --per-monitor` in a disposable Windows desktop session to open one preview for each distinct work area at startup. Use `desktop.exe --per-monitor "C:\Lab\Personal" "C:\Lab\Public"` for isolated test roots. The second directory is optional. Each frame has its own navigation history, focus, selection, launcher, watchers and message loop. Close frames individually to end the session. An unavailable monitor enumeration falls back to one ordinary preview.

Each bottom row shows up to four tasks on the frame's current monitor in discovery order. Buttons and Ctrl+1 through Ctrl+4 address those same tasks. All and Ctrl+0 still cover every monitor. Moving a window updates local slots from the cached global list. Title and lifecycle events take priority and trigger full enumeration. Frame movement also refreshes local slots. Window identity and display assignment are checked again before slot activation. The shell excludes its own process before reading titles.

In per-monitor mode the supervisor groups display and work-area changes over 100 ms, then enumerates again. Empty snapshots leave the session intact. Exact work rectangles keep their frames first, followed by matching origins and then nearest origins. Changed slots refit normal windows. Windows controls minimized and maximized bounds. New slots start at the desktop, and a removed slot closes its own preview and discards that frame’s history. Manual closes leave a vacant slot until removal or relaunch. Closing every preview exits.

Slots track geometry, without persistent monitor identifiers. Swapping physical panels or moving a preview manually can separate its assigned slot from its current screen. Each frame still has its own folder subscriptions and task tracking.

The event probe also records simulated disconnect and reconnect rows in `task-scopes.csv`. Each change sends duplicate notifications. Timing includes the grouping interval and observation overhead through disappearance or a visible replacement grid with correct task buttons. One warm-up precedes ten cycles. The test checks a surviving global selection, an empty scan and manual close separately. These measurements exclude hardware detection and display link negotiation.

The Windows job checks native frame count against Windows Forms screen enumeration. Two additional probe builds simulate display membership by window position, using two real frames per build and the same moving fixture. `task-scopes.csv` records time from moving the fixture until both local taskbars agree, including polling by the observer. Trial zero warms up both variants. Twenty paired moves alternate observation order, with median and nearest-rank p95. This compares Rust event handling with 500 ms polling. It excludes first paint, physical monitor transitions and Explorer. The simulated split and fixture-only task filter are absent from desktop.exe.

## Desktop icon preview

Use `desktop.exe "C:\Lab\Fixture" --desktop` to designate a test folder as this window's Desktop for one process. This leaves Windows folder mappings and the running shell untouched. The native list view uses large system images for folders, shortcuts, executables and other files. It avoids loading individual target icons. Arrow keys, Home, End, Enter, double-click, Back and live changes share the folder navigation model. The worker supplies directory hints. At 513 entries or on image/control failure the regular file view takes over. The grid returns at 512 entries. Virtual objects and drag placement remain open.

For an isolated two-folder preview, use `desktop.exe "C:\Lab\Personal" --desktop "C:\Lab\Public"`. The one-folder preview stays isolated. The optional second root must be absolute. The worker watches both roots, compares full filenames including extensions with Windows ordinal case-insensitive matching, and gives personal items priority over public matches. This is an experimental collision policy. The view sorts by filename and keeps full paths for activation. When a selected item disappears, a newly revealed namesake requires fresh selection. Back returns from a public subfolder to the combined view. Up and relative address entry still follow physical paths.

An unavailable public source leaves the personal view usable with a caption warning and a two-second retry. A failed personal read uses the existing folder error handling. Closing the test window discards the merge state.

`grid.csv` records fresh process launch through a visible, populated icon view on the same local tree of 126 files and two folders. RustMerged splits the same visible set across two roots (64 each). Rust and ExplorerControl use a single flat folder. This compares equal visible contents across different source layouts. The reference is an embedded Microsoft Explorer Browser with folder identity, icon mode and item count checks. The Rust probe checks the title, visibility and count, then verifies image list, style and accessible names outside timing. Trial zero warms each variant and checks all Rust row names. Ten trials per variant in rotating, reversed order report median and nearest-rank p95 (the maximum here). This measures view readiness, excluding proof of final icon painting or standalone Explorer desktop startup.

## Windows evidence

Use the Architecture lab GitHub workflow on a disposable Windows host. The CSV includes trial zero for warm-up. Compare matched complete pairs and retain failures.

* WindowsShellCOM and RustCatalog enumerate 128 ordinary files. PowerShell consumes Shell.Application COM objects individually and receives the native catalog in a single buffer. Both must produce the same sorted names. The timing includes interop and data conversion. This measures API paths, separate from Explorer UI.
* ExplorerWindow and RustWindow measure the request to open a fresh folder until a visible window and 128 entries are observable by automation. Alternate the order. The Explorer probe checks Shell automation and the Rust probe checks the list box. These probes have unequal overhead. Polling, process startup, caching and view complexity influence results. Neither probe establishes first paint or input readiness. Mark missing Explorer windows as needs-evidence.
* Keep timing artifacts separate from the synthetic launcher and switcher results. Measure equivalent functionality on an interactive machine before drawing conclusions about the full shell.

ExplorerControl is a fresh native test host for Microsoft's in-process IExplorerBrowser control. RustWindow and ExplorerControl signal readiness via window titles after their respective list reports 128 entries. RustStandalone separately pairs with ExplorerWindow when explorer.exe exposes its automation window. An embedded Explorer view does not include the entire Explorer process.

## Experimental live taskbar

The bottom row shows up to four visible titled windows in discovery order. Ctrl+1 through Ctrl+4 select them. All or Ctrl+0 opens the full list, including overflow. Use arrows and Enter to activate a window. Show, hide, destroy and title-change events trigger a refresh. A 20 ms timer groups bursts starting with the first event. Focus changes preserve slots. The shell checks process identity before requesting activation. Foreground policy remains under Windows control. Exit the app to discard all task state.

The UI thread subscribes to out-of-context WinEvents, skipping this process. A ten-second rescan repairs missed events. If registration fails the shell removes any partial subscription and resumes 500 ms polling. The original polling path can also be selected at build time with --cfg poll_only. This first iteration follows EnumWindows visibility, so tool windows and virtual desktop behavior can differ from Explorer. On a disposable desktop the Windows workflow exercises real window creation, title changes, selection persistence, restore and close. No window titles are logged.

The benchmark allocates 820 by 424 pixels to each file view. Trial zero warms up the probes. Only complete matching pairs contribute to median and nearest-rank p95. Failed UI probes are retained with a status and an empty duration in comparison.csv. A timeout remains missing evidence even when the rest of CI succeeds.


## Taskbar A/B evidence

The disposable Windows workflow runs two instrumented builds of the same source. Both observe one real WinForms window. The control forces 500 ms polling. The candidate uses WinEvents with recovery. The scan counter is a test-only window property. No window names or identifiers enter the CSV.

task-comparison.csv measures 20 matching title changes from assignment to list-box discovery, alternating probe order and varying the change phase. Trial 0 warms up and trial -1 checks convergence after 50 intermediate titles. Probing adds scheduler delay. This measures list content, separate from first paint and foreground activation. The idle section records ten roughly one-second deltas of process cycles, scheduled CPU milliseconds and scan counts. CPU time has coarse resolution and cycles vary with runner load. Compare totals on the same runner. Retain timeouts and errors, and treat incomplete pairs as inconclusive. This comparison is internal to the Rust shell. The Windows Shell API and Explorer UI benchmarks remain separate.

## Indexed application search

Click Programs or press Ctrl+F in the shell. Type the start of a shortcut name, then use Up or Down and Enter to launch the highlighted entry. Tab moves between the search box and results. Escape clears a query and a second Escape returns to the folder. Refresh rebuilds the index and reapplies the current query. The index lives in memory until exit. A missing link is rejected at launch.

The first request reads the two conventional Programs folders. A sorted array of lowercase stems supports binary prefix bounds without a disk scan per key. Equal names display their folders. Matching uses Unicode lowercase without locale-specific collation, accent folding or transliteration. Packaged apps without shortcuts are outside this catalog. Live IME composition still needs interactive testing.

Windows CI uses a child process with temporary menu roots. It checks native controls, Unicode, removal, keyboard selection and launching a local marker program through a real shortcut. search.csv records a warm-up and 20 full-query changes on 516 fixture entries from WM_SETTEXT to an observable single matching list item. This includes automation overhead. Treat it separately from synthetic launcher.rs timings, the Shell API, embedded Explorer views and full Explorer tests.

### Automatic shortcut updates

The first Programs request starts one background worker. It watches both conventional Start Menu Programs trees for file and directory name changes. Windows notifications cover nested folders. After an 80 ms burst window the worker arms new handles before reading the folders, builds a sorted snapshot and posts a wake-up to the UI. The UI keeps the latest snapshot, the current query and the selected shortcut path. When a selected shortcut disappears, selection clears. This avoids launching its neighbor. A previously empty list can select the first new match.

The worker rechecks after 60 seconds of quiet, or five seconds when a watch is unavailable. Refresh requests an immediate rebuild. If worker creation fails, opening Programs or using Refresh falls back to a foreground scan. Closing the shell ends the session without writing an index to disk. This covers shortcut discovery only. Packaged apps without links and alternate Start Menu locations remain outside this experiment.

index-updates.csv records the duration from copying or deleting a real shortcut in temporary Programs trees until the list exposes the change. Each direction has a warm-up and 20 measured samples alternating a nested user folder and the common Programs folder. This includes file I/O, batching, rebuilding and automation overhead. It measures this shell's live updates independently of the search query, Shell API and Explorer probes. Separate checks exercise rename, selection identity, launching after reordering and a 32-link burst.

## Folder history

Use Back (Alt+Left), Forward (Alt+Right), Up (Alt+Up) or F5 in the folder view. Each window retains up to 64 visits in memory. The history records selected paths and re-reads directories before moving. Unavailable intermediate entries are skipped. If no reachable destination remains, the current view stays open. Entering a new folder after Back discards the old forward branch. Programs and Windows remain separate views.

Windows CI uses two already-running windows. Each navigates between the same 128-item parent and 64-item child. The reference host calls the native IExplorerBrowser travel log. The Rust app handles the equivalent posted Alt command. navigation.csv stores warm-up trial zero, ten alternating pairs per direction and failures. Timing includes input posting and automation polling. Readiness requires visibility, expected folder and item count. The reference verifies the folder PIDL and the Rust probe reads the folder caption and list count. Different probe costs, partial UI functionality and caching limit comparisons. These are warm folder transitions, separate from first paint, standalone Explorer and Shell API timings.

### Live folder updates

The file manager watches names in the current directory on a worker thread. Each visit, F5 or departure invalidates pending results. The worker arms a nonrecursive Windows notification before reading, batches changes for 35 ms and checks again after 30 quiet seconds. Failed reads or unsupported notifications retry after two seconds. F5 remains available if worker startup fails. The UI defers redraw during mouse capture and restores surviving selection and top row by path. Renaming a selected path clears selection. Large folders retain a full sorted path snapshot.

On the disposable Windows runner both windows stay in the same 64-file child after the history test. Each create or delete starts one clock before file I/O. The probe polls for the new list count in Rust and IFolderView item count in the live Microsoft Explorer Browser control, without requesting a refresh. The Rust check also verifies the changed name and selection outside timing. The probes differ in message delivery and include polling delay. These are observed count changes, separate from frame presentation and standalone Explorer. folder-updates.csv includes warm-up round zero, ten measured rounds and failure status. A six-second reference timeout ends reference sampling while Rust checks continue. Median and nearest-rank p95 require ten successful measured samples. Additional checks cover same-count rename and bursts.

### Address field

In folder view, Ctrl+L, Alt+D or Tab from the list selects the address. Enter opens a folder. Escape or Tab restores the current path and returns focus to the list. Draft text survives background updates. A failed visit leaves the draft, selection and history available. The native edit control handles composition keys while an IME has active composition text.

Enter a drive-qualified path or a path relative to the displayed folder, including .. and quoted names with spaces. The field excludes UNC and device prefixes, drive-relative addresses and shell commands. Text goes only to folder enumeration. Mapped drives and junctions can still lead to remote storage. Closing the experimental window discards all state.

On the disposable Windows runner, address.csv records direct navigation between the same 128-item parent and 64-item child in both warm windows. The timer starts at command posting with the path already supplied. Rust receives Enter in the edit control. The reference receives a fixture selector, resolves the destination PIDL and calls IExplorerBrowser with SBSP_ABSOLUTE. Completion uses the history test's visibility, path and count checks. Typing, standalone Explorer's address bar and screen presentation fall outside this measurement. Round zero warms both windows. Ten rounds alternate order, retaining failures and reporting median and nearest-rank p95 per direction.

### Cancellable folder navigation

Opening a folder, entering an address, Back, Forward, Up and F5 use a pair of background readers. The current listing stays visible during the read. Escape cancels the pending visit in folder view. Submitting a replacement drops queued work and invalidates any previous result. A worker navigates a private copy of the bounded history. Only a current successful result can replace the visible listing and history. Switching views cancels pending visits. The worker checks for cancellation between entries and before sorting. A blocked filesystem call or an ongoing sort may continue. If both readers stall, only the newest request waits. If neither reader starts, navigation uses the foreground path.

Checking a selected item's type and populating the native list can still delay input. Closing the window discards the workers and history. The separate probe.exe CI build holds a read open while the test drives Escape or a newer visit. It checks the view and Back history before cleanup. The gate is absent from the release executable.

The Large and Return operations in address.csv use the same direct-navigation protocol with a 2,048-file directory and the original 64-file child. The release builds run one warm-up and ten alternating pairs. The Rust probe also checks three names outside timing. This measures command to observable list readiness. The synthetic blocked-reader checks run separately. These comparisons cover the entire navigation path.

### Virtual folder rows

At 1,024 items the file manager switches to a single-column Windows owner-data list view. The shell shares its immutable, sorted path vector with the UI thread's notification handler. Windows requests UTF-16 names for painting and accessibility on demand. The regular list box handles smaller folders, Programs, Windows and fallback if virtual control initialization fails. Selection and the scroll anchor follow surviving paths across live refreshes. Enumeration, sorting and dropping old snapshots still scale with folder size. Type-ahead uses a case-insensitive linear prefix scan.

Windows CI also builds eager.exe with --cfg eager_rows to force the original per-row insertion path. For Large (2,048) and Huge (16,384), address.csv compares this build, the optimized experimental desktop and the native Explorer Browser control on identical temporary folders. Each round returns to the 64-file child. One warm-up precedes ten measured rounds in rotating and reversed order. Median and nearest-rank p95 include command delivery and polling for folder identity and count. The first, middle and last Rust names are checked outside timing through MSAA on the virtual view and exact list-box lookup on the eager build. Keyboard navigation, live insertion, activation and Back are separate checks. These timings describe list readiness, with polling granularity and host variation. Standalone Explorer, Shell COM enumeration and synthetic results remain separate.
### Initial folder loading

At startup and when returning from Programs, the shell shows a loading caption and consumes the live monitor's first directory snapshot. This removes a duplicate foreground enumeration. Empty results complete loading, and failed reads show an unavailable status while the monitor retries. Pending views preserve the address draft and the saved selection. Address navigation and F5 still use independent reader threads. If monitor startup fails the original foreground scan remains available. An OS read can still hold the monitor thread and delay live updates until it returns. Exit discards the in-memory state.

Windows CI runs a held-read test separately from startup.csv. It verifies typing, returning from Programs, selection restoration, navigating away while the monitor waits, an empty destination and subsequent live changes. The startup comparison starts fresh processes against the same warm 16,384-file fixture. Async and Sync use equivalent optimized builds with a CI message handler. Sync also performs the old foreground enumeration. ExplorerControl hosts the native Microsoft Explorer Browser view. From process launch, pump_ms measures the first observed acknowledgment of repeated idempotent pings by the main loop and listing_ms measures observation of a matching folder and item count. Both include launch, scheduling and polling overhead. Neither measures frame presentation. The control checks the folder PIDL. Rust also checks three accessible names outside timing. One warm-up precedes ten measured rounds with rotated and reversed ordering. The logs report medians and nearest-rank p95. Standalone Explorer and Shell COM checks remain in comparison.csv.

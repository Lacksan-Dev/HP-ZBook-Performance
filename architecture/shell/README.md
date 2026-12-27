# Lacksan desktop prototype

Run desktop.exe as a standard user in a test session. The default folder is the user's profile. A single directory argument selects another initial view. Desktop browses the conventional Desktop directory. Programs lists local Start Menu shortcuts. Windows enumerates visible titled windows. Double-click or press Enter on a selected row to open it or request foreground focus. Up navigates to the parent. Refresh reloads the current view. Close the window to exit. No installation or shell registration.

The first build is a companion window. Future work includes taskbar tracking, packaged apps, desktop hosting, virtual folders, notifications, focus and keyboard access, multiple monitors, high DPI, Explorer recovery and crash tests. Keep the stock shell running throughout development.

## Windows evidence

Use the Architecture lab GitHub workflow on a disposable Windows host. The CSV includes trial zero for warm-up. Compare matched complete pairs and retain failures.

* WindowsShellCOM and RustCatalog enumerate 128 ordinary files. PowerShell consumes Shell.Application COM objects individually and receives the native catalog in a single buffer. Both must produce the same sorted names. The timing includes interop and data conversion. This measures API paths, separate from Explorer UI.
* ExplorerWindow and RustWindow measure the request to open a fresh folder until a visible window and 128 entries are observable by automation. Alternate the order. The Explorer probe checks Shell automation and the Rust probe checks the list box. These probes have unequal overhead. Polling, process startup, caching and view complexity influence results. Neither probe establishes first paint or input readiness. Mark missing Explorer windows as needs-evidence.
* Keep timing artifacts separate from the synthetic launcher and switcher results. Measure equivalent functionality on an interactive machine before drawing conclusions about the full shell.

ExplorerControl is a fresh native test host for Microsoft's in-process IExplorerBrowser control. RustWindow and ExplorerControl signal readiness via window titles after their respective list reports 128 entries. RustStandalone separately pairs with ExplorerWindow when explorer.exe exposes its automation window. An embedded Explorer view does not include the entire Explorer process.

## Experimental live taskbar

The bottom row shows up to four visible titled windows in discovery order. Ctrl+1 through Ctrl+4 select them. All or Ctrl+0 opens the full list, including overflow. Use arrows and Enter to activate a window. Window creation, changes of title and closure refresh at 500 ms intervals. Focus changes preserve slots. The shell checks process identity before requesting activation. Foreground policy remains under Windows control. Exit the app to discard all task state.

The timer reuses the existing message loop. A future event-driven alternative should compare idle CPU and update latency before replacing it. This first iteration follows EnumWindows visibility, so tool windows and virtual desktop behavior can differ from Explorer. On a disposable desktop the Windows workflow exercises real window creation, title changes, selection persistence, restore and close. No window titles are logged.

The benchmark allocates 820 by 424 pixels to each file view. Trial zero warms up the probes. Only complete matching pairs contribute to median and nearest-rank p95. Failed UI probes are retained with a status and an empty duration in comparison.csv. A timeout remains missing evidence even when the rest of CI succeeds.

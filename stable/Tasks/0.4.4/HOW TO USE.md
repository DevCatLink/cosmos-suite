# Cosmos Tasks — how to use

Cosmos Tasks is a light task manager for your Galaxy Book and your desktop PC. It is part of Cosmos Suite.

## Install

Copy the `GalaxyTasks` folder (with `GalaxyTasks.exe` and `libunwind.dll`) into
`C:\Cosmos Suite\`, so it sits next to the other Cosmos apps. Start `GalaxyTasks.exe`.
The first start creates a Start menu shortcut (Cosmos Suite folder). Its shortcut key **Ctrl+Alt+T** opens Cosmos Tasks.

## Layout

Cosmos Tasks is laid out like Windows Task Manager: pages in the menu on the left, search at the top, and the buttons for the page at the top right.
The **menu button** (top left) folds the menu to icons. In a narrow window it folds by itself.

- **Processes**: open apps, background processes and Windows processes, with CPU, memory, disk, connections, GPU and power usage. Darker blue means more use.
  - Click a column title to sort. Click it again to turn the order around.
  - Click a row, then **End task** or **Efficiency mode**. Right-click for priority, affinity (which cores the app may use), end process tree, file location and properties.
  - **View** turns grouping on or off and opens or closes all groups.
  - **Run new task** starts a program, folder, document or website.
  - "Connections" replaces Task Manager's Network column, because Windows doesn't tell normal apps the network speed of each process.
- **Performance**: graphs of the last 60 seconds for CPU, memory, disk, Wi-Fi or Ethernet, GPU, NPU (the AI chip, on PCs that have one) and battery (on a laptop). Pick one on the left.
- **Startup apps**: turn apps off so they don't start when you sign in. Nothing is deleted. A shield means Windows asks for admin.
- **Details**: every process on its own line, with PID, threads, handles and priority.
- **Services**: start, stop and restart, with an admin prompt each time. Essential services can't be stopped.

Two pages are extra:

- **Speed up**: what slowed the PC down in the last minute. **Speed up now** offers the one or two fixes that help most.
- **Cosmos apps**: the Cosmos Suite apps with their memory, CPU and last performance-test numbers, plus Restart / Start. Restart never ends an app that still has a window open, for example because it asks about unsaved work.

**Settings** (bottom left) holds the Task Manager replacement, the shortcut key, the look (Solid / Mica / Acrylic, shared with all Cosmos apps), always on top and restart as admin.

## Replacing Windows Task Manager (optional)

Turn on Settings → **Replace Windows Task Manager** and say Yes to Windows' admin prompt.
After that, Ctrl+Shift+Esc and Ctrl+Alt+Del → Task Manager open Cosmos Tasks. Cosmos Tasks then usually runs as admin, because Task Manager always does.

- **To open the real Windows Task Manager anyway**: Settings → Open Windows Task Manager.
- **To turn it off**: switch it off in Settings. You can also run `GalaxyTasks.exe --restore-taskmgr`.

### You can't get locked out

- If Cosmos Tasks fails to open twice in a row, the next Ctrl+Shift+Esc opens Windows Task Manager instead. Open Cosmos Tasks once from its shortcut to arm it again.
- If you delete Cosmos Tasks, Cosmos Settings removes the switch the next time it starts.
- If you still need a manual fix, run this in an admin terminal:
  ```
  reg delete "HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe" /v Debugger /f
  ```

## Battery and heat

- Cosmos Tasks only measures while its window is open. When it's minimised, it does no work at all.
- When you switch to another window, Cosmos Tasks runs in Windows' efficiency mode: at low clocks, and on the efficiency cores if the chip has them.

## Performance test

Start `GalaxyTasks.exe --perf`, or set `GALAXY_PERF=1`. Cosmos Tasks then writes one line per second to
`%LOCALAPPDATA%\GalaxyStudio\Tasks\perf.jsonl`:

- start time (ms)
- frame times
- RAM
- its own CPU
- `process_list_tick_ms`: the process list update, target under 2 ms
- `sample_ms`: all readings
- `gpu_counters_ms`

## Files

`%LOCALAPPDATA%\GalaxyStudio\Tasks\` contains:
- `settings.json`
- `window.json`, `view.json`: window place, last page and sort order
- `started.json`: start marker for the lock-out protection
- `perf.jsonl`

---

### For Cosmos Settings (start-up check contract)

Cosmos Settings does this at every start (its `sys/taskmgr.rs`):
1. Read `HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe` → `Debugger`.
2. If the value contains `GalaxyTasks.exe`, check two things:
   - Does the quoted exe path in the value still exist?
   - Does `%LOCALAPPDATA%\GalaxyStudio\Tasks\started.json` have `"fails" >= 3`?
3. If the exe is missing, or fails is 3 or more:
   - When the exe exists, run `GalaxyTasks.exe --restore-taskmgr`.
   - Otherwise, delete the value with its own elevated helper. If `GalaxyTasksPreviousDebugger` exists, put that value back instead and delete `GalaxyTasksPreviousDebugger`.

Cosmos Tasks opens Cosmos Settings with `GalaxySettings.exe --page diet` for Process diet.

## What's new in 0.4.4

- **Cosmos Camera** and **Cosmos Trade** are counted among the Cosmos apps.

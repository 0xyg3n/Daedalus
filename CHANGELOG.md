# Changelog

## 0.2.0-beta.77

- Show the unique pane ID in Desk titles. Fork review separately shows the source conversation ID and the observed model when available.
- Cross-check process registrations and session reports before using a live conversation. Reject changed fork sources and avoid mistaking a fork parent for its child.
- Manage Herdr labels with the opt-in Armonia names command. On Linux, accept model changes from process-verified Claude status observations.
- Preserve the observed Claude model for live forks and support model routing through a matching private launcher. Stop before opening a pane if a detected custom provider has no matching launcher or gateway.
- Wait for a newly created Herdr shell to become ready before sending a command once. Distinguish an unsent command from uncertain delivery and set the child pane identity for Unix launches.
- Avoid redundant Herdr process queries during inventory refresh.

## 0.2.0-beta.76

- Quick fork opens a reviewed split below the selected agent in its own tab. Choose a pane and preview a split below or to its right for a custom fork, handoff, checkpoint or new terminal.
- Desk replaces Tetris for F4, Tree navigation, popups and saved views. Show available terminal output while the fitted stream starts and refresh cached screens sooner.
- Restore Cube to the view switcher and Desk header. Desk stays the default.
- Allow a private instance to explicitly select full access for Claude-based pane launches, including forks and resumes. Existing installations retain their own permission settings.

## 0.2.0-beta.75

- Select a pinned agent identity and a local Claude or Codex launcher before starting a new pane or handoff. Recheck the selected files before use.
- Run Herdr pane commands and query its API schema or snapshot through Daedalus without opening the dashboard.

- Find native session IDs automatically for live forks and checkpoints. On Linux, Desk checks the active Codex rollout or the Claude process registration. If the ID is unavailable, recheck the pane or choose a context handoff.
- Show agent and harness profiles and model information in place of generated placeholders. Preserve custom labels and distinguish a configured default from a launch model.
- Add **Switch harness…** for confirmed handoffs into a new pane. Keep the source running and offer the clicked terminal first as a destination.
- Recheck pane identities before menu actions, including both swap targets. Fix project review and orchestration from the full terminal menu, plus copy and navigation shortcuts.

## 0.2.0-beta.74

- Keep Desk and expanded-pane highlights on the selected text as it scrolls. A completed selection keeps the original text for subsequent copies.
- Extend a drag with the mouse wheel and copy across screen boundaries, including lines that have scrolled out of view.

## 0.2.0-beta.73

- Keep recent Desk panes visible while switching workspaces or tabs. Wait briefly for Herdr applications to repaint at the fitted size.
- Skip intermediate connections when cycling quickly through previously viewed workspaces. Hidden panes release their terminal slots.
- Keep sidebar tooltips off the terminal text and group Desk screen updates on supported Unix terminals.

## 0.2.0-beta.72

- Click controls inside mouse-enabled Herdr applications in Desk and expanded panes. A click on a fitted live preview reaches the same terminal once Desk confirms control.
- Forward mouse input to native terminal applications while they request it. Restore normal shell selection when the application exits.
- Keep drag-to-copy and the right-click menu available in Desk.

## 0.2.0-beta.71

- Fix a false launch warning when opening a shell from Desk’s **+** button. Herdr workspaces and tabs keep the shell Herdr started, even while its startup scripts are running.
- Start new Herdr tabs in the selected pane’s directory.

## 0.2.0-beta.70

- Keep the entire live screen visible when leaving a scrolled pane in Desk. Entering a pane clears its old preview position. Switching away from a local Herdr terminal returns its viewport to the live bottom.
- Reuse the fitted Herdr connection when switching between typing, watching and previewing. Other panes keep their own scroll positions.

## 0.2.0-beta.69

- Open Desk with a workspace list, tabs, pane previews and separate add buttons. Press F10 to return or use `tui --restore-view` for the saved layout.
- Show numbered workspaces and agents with activity circles. Expand the sidebar, dock it on either side, or drag the dividers to resize it.
- Place the sidebar **+** below the workspace numbers. One click opens a shell at home, while **n** keeps the setup dialog.
- Switch between Desk and Tree with brackets. F11 expands the selected pane and returns to the same layout.
- Fit every visible local Herdr pane before the first click. Keep background input disabled, respect existing controllers and recheck access rules while watching.
- Reuse the fitted stream when switching between watching and typing. Refresh every pane when returning from Tree.
- Wrap wide output in every visible Desk pane before selection. Show a temporary split when native geometry is missing.
- Keep live previews connected across brief database locks and failed history reads. Stop recapturing live screens and limit automatic Herdr reconnects.
- Copy terminal text on drag release or double-click. Dragging over a background Desk pane keeps typing in the active pane. Prefer the local Wayland or X11 clipboard on Linux.
- Skip unchanged terminal frames and free previews when switching tabs in Desk.

## 0.2.0-beta.68

- On Windows, install Herdr shortcuts in the standard profile directory with inherited SYSTEM and Administrators permissions. Keep the backup private.
- Use the absolute Daedalus executable path for Windows popups. Reapply the binding to upgrade the old PATH-based command.
- Show usage for `daedalus herdr configure --help` and `-h`.

## 0.2.0-beta.66

- Give the boxed Hermes Model Picker at least 96 columns and 32 rows in a controlled native pane. Restore normal sizing when it closes. Use Ctrl+] then F to toggle the larger canvas manually, including before opening /model. Observers do not request the larger canvas.

## 0.2.0-beta.65
- Repair missing Windows install receipts for verified beta.63, beta.64 or identical current binaries left behind after uninstall. Keep rejecting unknown binaries and conflicting receipts.

- Keep the selected row of boxed menus such as Hermes /model visible in short and wrapped terminal views. Native launches ignore stale inherited COLUMNS and LINES.
- Windows: use the per-user LocalAppData folder for setup and check the installed executable before creating shortcuts. Reinstalling identical verified bytes no longer replaces the executable or stops managed services.
- Restore previously running managed Telegram services when an in-use executable prevents replacement.

## 0.2.0-beta.64

- Watch Herdr or tmux connections and blocked Daedalus reads with native Unix notifications. No Python helper required.
- Retry workspace restoration after failed startup or native discovery deadlines. Limit Windows discovery delays caused by stale terminal entries.
- Recreate interrupted Windows native panes as clean shells on next configured launch, without replaying commands or duplicating live panes.

- Open a native Bash terminal from an empty Linux workspace. The project dialog accepts Enter for the configured workspace, relative folders, and home-relative paths, and retains the dialog on invalid input.
- Start Bash, Claude, Grok or Codex directly from the CLI using the selected instance. Inspect or change the instance name and harness profiles with `daedalus identity`.
- Enable local pane access history, inspect recent reads in the dashboard or tmux, and deny reviewed pane generations. A portable tmux profile includes navigation, copy mode, nested-session controls and the access badge.

## 0.2.0-beta.63

Changes since the public 0.2.0-beta.51 prerelease.

### Workspaces and checkpoints

- Open **Tetris** with **F4** to see panes in their Herdr tab layout. The view was previously called Map. Pane titles show their IDs, and numbered activity indicators identify working, waiting and stale panes. Compare two workspaces, resize their views, or use **F11** to expand a pane and return to the same arrangement.
- Tetris follows changes to the native Herdr layout, including pane swaps and new splits. A separate swap action lets you rearrange the dashboard view. On Unix, leave an external native viewer with **F11** or **Ctrl+]**, then **D**, while the source terminal keeps running.
- Open the searchable action menu with **F2** or a right-click. Wide terminals show descriptions beside each action. **F5** saves a quick checkpoint. Named checkpoints can open beside the selected pane. Resume and fork use a saved session identity. A context-only checkpoint supports handoff.
- Choose from five color palettes and use the clickable shortcuts in the footer. Herdr users can preview and install a popup shortcut that opens Tetris from the current pane.

### Projects and agents

- **F6** opens Git review for the selected pane's repository. Inspect working and staged diffs, stage or unstage a path, commit the reviewed index locally, or create a branch in a separate worktree. A changed file, index or HEAD requires a fresh review.
- Git review preserves spaces in checkout paths and enforces file size limits while reading previews and preparing a stage action.
- **F7** creates a persistent task plan for identified agent conversations. Set dependencies and a parallel limit, then follow each task through submission and observed activity. After an interrupted or uncertain send, the worker holds the task for inspection.
- Connect the TUI to a configured remote POSIX instance over SSH. The header identifies the remote environment, host-key verification is required, and project operations and embedded terminals run on the selected host.
- Guided launches for new Codex and Claude panes now offer provider-native permission profiles while preserving the chosen account and model.

### Telegram

- Claude reply correlation recognizes the verified message envelope inside a pasted-content wrapper.

See the [TUI guide](docs/TUI.md) and [project controls guide](docs/TUI.md#project-workflows) for shortcuts, supported backends and recovery behavior.

# ZDiff-GUI

![zdiff-gui](img/showcase.png)

GUI for the zdiff and zdiff-folder crates: file diff, folder diff and 3-way merge in one window

# Features
* Myers diffing (Options > Myers Algo)
    - Linear version (default)
    - Linear MT version
    - Trace version
* Keybindings
    - Customizable (Ctrl+O), every toolbar toggle has an action; the middle, back and forward mouse buttons can be bound too
    - P4 integrated commands and quick diffs (F1-F4)
* Undo (Ctrl+Z, mouse back) and redo (Ctrl+Y, Ctrl+Shift+Z, mouse forward) of the latest action: a side's file or revision (path bar, Source control dropdown, browser, drop, quick diff, clear paths), swap sides and hunk reverts, in one history of up to 100 steps. Reverts made on the shown pair step first; going back to another pair drops their history (the files keep the reverted contents). Option toggles, viewer modes and scrolling are not undone. In the merge view the same keys undo and redo merge picks; a focused text field keeps its own Ctrl+Z
* Text diff view
    - Side by side, Unified, or a single side at full width with its changed lines tinted
    - Patch: the diff as the unified patch Export Diff writes (3 context lines, current ignore options), with a Copy patch button; find, goto line and hunk revert work only in the row views
    - Next/previous conflict (Ctrl+1/2, Alt+Up/Down), goto line (Ctrl+G)
    - Jumps (goto line, next/previous conflict, find, hex goto, merge chunks) put the target in the middle of the view; a block taller than the view starts at the top. Options > Center Jumps, on by default; off puts the target at the top
    - Find (Ctrl+F) with whole word and regex
    - Toolbar `< X >` steppers (context rows, conflict, find match): drag the value sideways to pick one, double-click it to reset
    - Line pins: align chosen line pairs; in Hex Strings, string pairs (cleared when the extracted strings change, e.g. a new minimum length; text and Strings keep their own pins across a switch)
    - Overview ruler beside the scrollbar; click or drag to scroll there
    - Collapsed context blocks: each pane's band has Scope and All buttons (plus Collapse once part of the block is shown); Scope reveals from the signature of the scope the next change is in (attributes, doc lines and multi-line parameter lists included), and each further press goes out one scope, all lines once none is left. Clicking the band expands all; right-click adds Expand 10 Lines Down/Up, plus Collapse All Expanded while any block shows hidden lines. File > Collapse All Expanded does the same; it has no default shortcut (bind one under Keyboard Shortcuts). Revealing lines is not on the Undo stack
    - Scope bar over the top of each side's text, side-by-side view only: the first lines of the scopes the top visible line is in, up to the innermost 5 (Options > Scope Bar as Breadcrumb shows them as one row of names instead). Scopes come from `{}` when a file's braces balance and span lines, else from indentation (Python, YAML). Clicking one scrolls to it; in diff only, a first line hidden in a collapsed block is revealed from there down. Options > Scope Header per Collapsed Block also names, on each collapsed row, the scopes its next change is in (`fn outer  >  fn inner`), clickable the same way
    - Word wrap with aligned rows, horizontal scrolling with optional linked sides (Options > Link Horizontal Scrolling, Alt+L; on by default, not part of the toolbar's All)
    - Syntax highlighting for ~190 languages (bat's syntax set), auto-detected per pane by file name, extension or first line, or picked from a filterable list (Options > Syntax Highlighting); secondary syntaxes such as HTML (Rails) or Git Config are left out until the filter has text, and unticking "Show variants when filtering" (persisted) keeps them out of filter results too
    - Diff status with -/+ counts and compute time per stage
    - Likeness bar at the right end of the toolbar (the same bar as the folder diff's), followed by its metric: a dropdown where the viewer offers a choice (Text: Lines or Tokens; Image: the pixel metric), otherwise the measure's name as plain text, explained on hover (Hex: Bytes; Audio: RMS; Video: Frames). Hover the bar for the formula and where the pair differs (a strip of changed lines per side, unequal bytes or the sample difference's peak, or for images a thumbnail of the difference map under the current metric). Formulas: Text: matching lines, or tokens with the Token phase on, both honoring the ignore options (persisted); Hex: equal bytes at the same offset; Image: pixels within the tolerance under the image metric (the same setting as the image toolbar's Metric); Audio: 1 - RMS(left - right) / (RMS(left) + RMS(right)); Video: 1 - the timeline's mean frame difference / 255
    - Revert a hunk on disk, with undo/redo (refused after an external change); read-only Perforce files are offered a `p4 edit`. A revert, and an undo or redo that would rewrite a reverted file (Ctrl+Z, Ctrl+Y, the mouse buttons; navigation steps never ask), first asks "Action modifies file" with Yes (Enter) and No (Esc); the rest of the window is dimmed and takes no clicks or shortcuts until answered, and the request is dropped if the diff switches to other files meanwhile. No leaves the step to undo or redo later. Don't ask again plus Yes turns off Options > Confirm File Changes (on by default, persisted)
    - Occurrence highlight: selecting text in a row highlights its other occurrences in the visible rows, on both sides
    - Diff options (toolbar; icon or short text toggles with tooltips, the same toolbar look as the folder diff). A right-click resets a toggle to its default, and the viewer, text mode, hex mode and likeness metric dropdowns to Auto, Side by side, Bytes and the default metric (Lines, Exact); All, .* and the ⏷ and PDB menus ignore a right-click
        + Ignore whitespace (␣), comments (//), and regex patterns (.*, with Clear, presets and Whole lines); ignored regex matches are dimmed. Patterns match per line and never a line break; Whole lines (off by default) also ignores the indentation and line break of a line holding nothing but matches and blanks, so such lines compare as gone while whitespace counts
        + Ignore line endings (EOL, Alt+E): CRLF, LF and CR compare equal. EOL and BOM are drawn as bordered tags: they name markers, not text
        + Ignore file markers (BOM, Alt+M): a UTF-8 BOM at the start and the presence of a final line break
        + Highlight rows that differ (▤): switches the diff marks on/off; its dropdown picks changed scopes, lines, tokens and/or characters (lines and tokens by default)
        + Diff phases (Options): Scope, Line and Token (both default), Character. Each runs only where the coarser one found a change; with none on, the lines just sit side by side
        + Inline ghost tokens (👻)
        + Diff only (±), with a context row count; greyed out for a file shown alone, which has no changes to keep
        + Word wrap (↩)
        + Toggle all options (All, Alt+A)
    - In-memory results cache: each diff stage keeps its last 16 results (up to 1.5 GB in all; a 4.6 MB pair keeps 12 option states, pairs up to about 3 MB all 16) and each side its last 6 file loads (32 MB), keyed by the file contents and the options that stage uses, so toggling an option back or returning to an earlier pair shows at once, in one frame. The pane remembers its row measurements, unified rows and patches for those results too. While an option change of the same files computes, the pane keeps showing the last diff with "Updating..." in the toolbar; a new file shows "Comparing files...". The worker counts each row's chars, so a first visit sizes rows without building their text (a few ms on a 4.6 MB pair). What still runs on the UI thread on a first visit: laying out the rows that wrap with word wrap on (about 10 ms per 25k lines, 35 ms at 4.6 MB) and building the Unified and single-side views (about 6 ms per 25k lines, 40 ms at 4.6 MB). The Patch view builds on a worker thread and shows the last patch until it is done. Unchanged local files (same size and modification time) and fixed revisions (`#rev`, `@change`, full commit SHA) are not read again; head, branch and index sides always are. Refresh and Recompute Diff compute from scratch
* Sides, named Left and Right in menus and shortcuts
    - Breadcrumb path bar per side under a breadcrumb root bar, and a folder browser over that side to pick another file
        + The browser lists Name, Size and Date modified under a column header; right-click the header to show or hide Size, Date modified and Date created (remembered across starts). A narrow side drops the rightmost columns first, keeping the name at least 150 px wide. Folders show dates but no size; a depot folder shows each file's head revision time as Date modified and leaves Size and Date created blank
        + Optional columns, off by default, offered in that menu only where they apply: Permissions (`-rwxr-xr-x`, local folders on Linux/macOS), Depot path (a depot folder, or a local folder inside a p4 workspace: one `p4 where` per folder in the background, blank until it answers, its children's paths derived from the folder's mapping) and Hash (blake3 of each shown file, hashed in the background while the column is shown, blank until done, the full hash on hover; local folders only). Leaving a folder drops its pending lookups and hashes
        + A click opens a row at once, so Ctrl+C copies the row under the pointer (`..` is the parent folder; with a row's menu open, that row), or the browsed folder with the pointer elsewhere over the browser, and wins over the view behind it; right-click a row for Copy Path. A local file or folder is copied as Windows Explorer does, so pasting into an Explorer folder copies it, and also as its full path text for a path bar; a depot one as its depot path text only (on Linux and macOS, text only). With the browser's path bar in edit, Ctrl+C copies the edit's text
    - Each path bar ends with the loaded file's size and, for a local file, its modification time (local time; UTC off Windows); the right one adds the size difference and newer/older. Both drop it when a path bar would get narrower than 200 px
    - The path bars stay shown with no files loaded ("No file", "No root folder"), so a path can be typed before any diff
    - An empty pane shows both sides under their path bars, each outlined as a drop target, with the welcome and Open Left / Open Right over them. It takes a dropped file anywhere in either side's column, path bars included, split at the divider, for the side whose header that column shows (also with the sides swapped); files that fail to load show their errors there instead
    - A start without paths on the command line reopens the files or folders open at the last exit, depot and git revisions included (Options > Reopen Last Files and Folders, on by default); a local path that is gone, or a temp copy an external diff was handed, stays empty, and a session with no other side open (a merge, an external diff of two temp copies) keeps the earlier ones to reopen. Command line paths always win
    - Open Left / Open Right start in the folder that held the last pick (for a picked folder, the folder above it), remembered across starts and shared by both sides
    - The toolbar wraps onto more rows in a narrow window instead of clipping; the diff status moves to its own row when it doesn't fit
    - Local paths, Perforce depot paths, changelists and shelves, git revisions, picked from a "Source control" dropdown per side; its "Back to ..." entry returns to the side's previous revision of the same file, with the header label it had (a quick diff's, for one), as undo does
    - Diff a depot file against its local file (Ctrl+L), a shelved file against its base revision (Ctrl+B)
    - Switch Header/Source (Alt+O, File menu, the h/c button between the two file paths; at the toolbar's right end in the Unified and single-file views or without the revert buttons) moves both sides to their counterparts at once (a.cpp vs b.cpp to a.h vs b.h; C family, CUDA, HLSL, ml/mli, fs/fsi, py/pyi), looking in the file's folder first, then in a swapped sibling folder (Public/Private, Classes/Private, include/src, Inc/Src). If either side has none, nothing changes and the log says why; the h/c button is greyed out for such a local pair. A depot `#rev` side opens its counterpart at head, `@change` and `@=shelf` sides at the same change or shelf. Undo goes back to the previous pair
* Viewers, picked from the file kind (override per diff); mismatched types show each side in its own viewer
    - Hex: Bytes or Strings mode (line pins but no hunk revert in Strings; no pins in Bytes), overview strip, next/previous difference, goto offset, value inspector (ints, floats, string, endian toggle), byte selection in Bytes mode (click, Shift+click or Shift+arrows to extend, Ctrl+click to add or remove a byte, drag to select across rows; a jump selects its bytes; Esc clears) and copy (Ctrl+C as hex like `DE AD BE EF`, right-click for Copy Hex / ASCII / Offset; one line per range, from the side last clicked), and Recognize (Bytes mode, on by default): a thin bar over a BOM or file signature at offset 0 (PNG, GIF, JPEG, ZIP, ELF, PDF, gzip, Unreal package, DDS, RIFF, Ogg, FLAC; an MZ header only with the PE signature it points at, marked too) and over every CR LF pair, named on hover
    - Image: side by side, A/B, difference, heatmap, histogram, swipe and overlay; channel filter, tolerance, Nearest/Linear sampling, linked zoom and pan
    - Image metric (Exact, Neighborhood 3x3/5x5/7x7 listed as 3x3, 5x5 and 7x7, SSIM; hover an option for what it measures, likewise the channel, alignment and sampling options) for the difference, heatmap and changed count, with the tolerance on its 0 to 255 scale; hover the count for the mean difference (mean SSIM). Alignment of differently sized images: top left, center or scale to fit, for drawing and comparing. Both are saved; the video difference timeline uses the same metric, but always scales both videos to one small size (from the left video's aspect) whatever the Alignment, so its bars and the video likeness can read alike where the Frames view with Top left shows a size mismatch as changed. Every metric computed for an image, per channel and alignment, is kept until the files (or the video frame) change, up to 256 MB, and one left while it computes keeps computing, so switching back to one shows its difference, heatmap, count and likeness at once; while a metric computes, the count tooltip and the likeness thumbnail keep showing the previous one. The timeline likewise keeps each metric's run for the video pair, finished or still computing in the background; Cancel stops them all
    - Audio: waveform lanes, overlay, spectrograms with their dB difference, sample difference lanes, metadata table with loudness
    - Video: frame compare with timestamp matching, scrubber and frame steps, a difference timeline, Audio and Metadata tabs (the audio decodes when the Audio tab first opens and is kept until the pair changes)
    - Video seeking: dragging the scrubber or the timeline shows low-res previews (about 320 px wide, decoded for the whole video in the background) at once, and the exact frames land when the drag pauses or ends. The frames around the cursor are decoded ahead into a cache (256 MB per side), so frame steps and going back and forth show at once.
    - Zooming out stops at fit: the whole image (or 1:1 for an image smaller than the view), the whole audio length
    - Double-clicking an image or audio mode button resets that mode's own settings (A/B interval, swipe divider, overlay opacity, spectrogram window and ranges)
    - Audio and video need ffmpeg: `cargo xtask fetch-ffmpeg` on Windows (see [ffmpeg/README.md](../../ffmpeg/README.md)), the package manager's ffmpeg on PATH on Linux and macOS
    - PDB (MSF 7.00): diffed as a sorted text dump: header (version, machine, stripped, optionally GUID/age/timestamp), modules, public symbols, global symbols (procedures with signatures and sizes, data, typedefs, constants; no locals), and one line per class/struct/union/enum with its fields. The toolbar's PDB menu (persisted) has Public only (as stripped), so a full PDB compares clean against its stripped copy, Ignore addresses/RVAs and Ignore GUID/age/timestamp (on by default); a change reloads the dumps. Capped at 1,000,000 lines with a truncation marker that holds the count and a hash of the lines left out, so two dumps that differ only there still show a changed line. A PDB that doesn't parse is shown in Hex; Hex and Strings on a PDB show its real bytes. Dumps can't be reverted into or merged. The folder diff still compares PDBs by bytes, so a rebuild always differs there
* 3-way merge view: picks, chunk editing, undo/redo, conflict navigation, save (Ctrl+S). Save (the button or Ctrl+S) first asks "Action modifies file" like a revert does (Options > Confirm File Changes); with unresolved conflicts, Yes is followed by the conflict markers question. Save in the close prompt does not ask again
* Style window: text, syntax, hex and image colors, presets, and the look of empty and collapsed rows
* Difference colors (Style window, or the Colors dropdown beside the video difference timeline): Heat (the default, green to yellow to red), Viridis, Inferno, Grayscale, Solid or Rainbow (blue to red), one choice for both themes, shared with the folder diff. It colors the timeline bars by height, the image heatmap and its legend, the likeness bar (low end for alike, high end for unlike) and its hover maps
* Frame rate counter at the right end of the menu bar, `N fps (M)`: N is 1 / average CPU time per frame over the last 120 frames (vsync wait excluded), so it shows what a frame costs; M is the frames actually started in the last second, which follows input and the vsync cap; marked idle once frames stop, and M is hidden then; clicking it (or Options > Frame Time Breakdown) opens the Frame Time window: Total CPU per frame (average, max, the fps and the input-driven repaint rate) on top, then the breakdown over the last 120 frames: the app's update sections, each split into indented sub-sections plus a "(rest of section)" row, and "egui + OpenGL (outside app code)" split into egui's pass start, pass end, and tessellation plus OpenGL paint. A V-sync checkbox at the bottom is saved per app and applies on the next start, as eframe sets the swap interval only when it creates the window

## Folder diff

![folder diff](img/showcase-folder.png)

Two folders, or a folder and an empty side, show the folder diff. It is chosen from the two sides like the other viewers, so there is no mode to switch: put a folder on a side by typing it into the path bar, dropping it, File > Open Left / Right Folder, or `zdiff-gui LEFT [RIGHT]`. With one side empty, the arrow button between the two path bars (pointing at the empty side) opens the other side's folder there too, revision included. A folder against a file stays a file diff, and the folder side says so in its path bar. `--folder` only marks depot paths as folders (a depot path can't be told from a file without asking p4); local folders need no flag. A start without paths reopens the last folders, depot folders included.

* Shared with the file viewers: the path bars, the "Source control" dropdown per side (a git revision, or a Perforce depot folder, changelist or shelf, with its "Back to ..." entry), Swap Sides, Clear Paths, Undo / Redo (Back / Forward, mouse buttons included) over one history of files and folders, Options > Link Horizontal Scrolling, the Style window and its Difference colors, the frame rate counter, and the one Keyboard Shortcuts window (Ctrl+O), which lists the folder diff's own actions in a "Folder diff" section. Esc closes nothing
* A row opens in the same window with the bundled tool (zdiff-gui), for disk, git and depot rows; Back returns to the folder diff with its views, folding, cursor, scroll and filters as they were. A tool set to an explicit exe path, or any other tool, opens a separate process. While a file pair shows, scans and compares keep running and their results are applied on return
* Enter, Ctrl+D, a double-click in the center column or on the name of a file on both sides and the row menu's Open Diff open the selected file pair. With a Source picked for diff (below), Ctrl+D, a double-click on the Source or the Target and their row menu's Open Diff diff the Source against the Target instead, or merge them with a Base picked. Ctrl+Enter (the left side, else the right), a double-click on the name of a file on one side only (− or +) and the row menu's Open File open that one file, as Options > Open Files With says: ZDiff (the default: the file alone on its side, the other side empty, Back returns), the system's default app, or a custom command with a `{path}` argument. The last two need a file on disk, so git and depot rows open in ZDiff only. Options > Double-click Opens One-Sided Files (on by default) off makes that double-click do nothing. Options > Open Files With > New Window, next to ZDiff (off by default; diffs too, whichever app opens files), opens what would open in this window in a new zdiff-gui process instead, git and depot revisions as revisions; that window never saves its state (`--no-save`), so this window's session is the one that comes back. F5 refreshes like Ctrl+R
* Two-folder tree diff
    - Background scan and compare, rows show Pending until compared; counts and timings in the status line under the tree
    - A side that can't be scanned (a missing folder, a cancelled scan) shows its error on that side; Refresh or a new path scans again
    - Compare and likeness results survive rescans (a root change, the duplicates pane after a delete) in memory-bounded caches (256 MiB each, least recently used pairs dropped first); Refresh drops them and compares every pair again. A likeness is only reused when measured with the same file kinds and pixel tolerance
    - Rebuilt rows (compare finished, sort, filters) keep the top row of the view in place, or its nearest shown folder
    - Compared rows are cached in memory per path filter and tolerance (last 6), so sort, the state filter, flat and switching a filter or tolerance back skip the rebuild (about 130 ms down to 20 ms for 52,000 rows); a rescan or new compare results drop them
    - Right-click menu on rows (Open Diff, Open File, Open Folder Pair, Open as Left/Right Folder, Show in Explorer, Copy Path), with shortcut hints; an unavailable entry is greyed and its tooltip says why
    - Ctrl+C copies the selected row's file or folder as Windows Explorer does, so pasting into an Explorer folder copies it, and also its full path as text for a path bar (text only for a depot or git revision, and on Linux and macOS; a depot folder is its depot path at the root's `@change` or `@=shelf`). It copies the clicked side's file, else Folder 1's file or folder, else the only side's (with a Source picked, the Target's side); the row menu's Copy Path copies the menu's side the same way. Names in the tree can't be selected as text
    - Manual file pairs: a file on one side only pairs with a differently named one on the other side, in any folder: pick one as the Source and the other as the Target (below), then Pair Source With Target in either one's row menu (only offered for one-sided files on opposite sides; it clears the picks). The pair is shown and compared as one row with a link mark until Unpair. Refresh keeps pairings, opening other folders clears them unless Options > Keep File Pairings Until the App Closes is on; they are never saved
    - Picking files for diff: click a file, then Ctrl+Click (Cmd+Click on macOS) another: the first becomes the diff's Source (left pane, dashed outline), the Ctrl+Clicked file the selection and the Target (right pane), each tagged; another Ctrl+Click makes the Target the Source and the new file the Target. A pick is the file of the clicked side, else the row's only file, so files in one folder, with other names or on the same row diff too; the tag (and the Source's outline, Style window: Picked for diff outline) shows on every side of the row that has the file. Double-click the Source or the Target, Ctrl+D, or the top Open Diff of their row menu to diff them; the Target's row menu also offers Diff Left With Right (the row's own diff) when the file is on both sides. A click on the Source or the Target keeps the picks and the selection; a click or right-click on any other row selects it and clears them, and the arrow keys move the Target with the selection (a folder, or the Source's own one-sided row, has none, and Ctrl+D then opens the selected row as usual). Ctrl+Click on the Source or the Base unpicks it (also the row menu's Unpick); Ctrl+Click with no file selected only selects; Ctrl+Shift+Click does nothing. The status line names the roles. Esc or the row menu's Clear Picks clears them, opening other folders clears them, Refresh keeps those still there
    - Picking a Base for a merge: Ctrl+Alt+Click (Cmd+Option+Click on macOS) a file to make it the Base (dashed outline, Base tag), before or after the Ctrl+Click on the Target; it never moves the selection, another Ctrl+Alt+Click moves the Base, and Ctrl+Alt+Click on the Base unpicks it (on the Source, the Target or the selected file it does nothing). With a Source and a Target, a double-click on any picked row, Ctrl+D or the row menu's top entry, Open Merge in place of Open Diff, opens the three-way merge view in this window (Theirs = Source, Yours = Target), saved into the Target on Save, so the Target must be a file on disk; further Ctrl+Clicks keep the Base. A Base without a Source opens nothing itself: Ctrl+D and a double-click open the row as without picks. A click on any row that is not picked clears the Base with the other picks
    - Tree guide lines, folder tint, dimmed equal rows; the tree background follows the light or dark style (Style window: Table background)
    - File type tag column per side (`img`, `bin`, `BP` for Blueprint `.uasset`, ...)
    - Sort by Name or State, cursor with keyboard navigation, next/previous differing file
    - Hovering a name shows each side's size and modification time, the right side with the size difference and newer/older; a folder shows its file count and total size
    - Find with highlighted names
    - Blacklist and whitelist filters with presets
    - PDBs are compared by bytes here, so a rebuild always differs; open the row for the PDB viewer
* Toolbar, in the file toolbar's place: Tree | Map | Duplicates, Collapse All (Expand All once anything is folded) / Expand Diffs Only and the option toggles in one row, the filters below. In a narrow window its groups wrap onto more rows instead of clipping. A right-click resets an option toggle to its default and the state filter to All (≈ only turns off; its criteria stay)
    - ☰: flat list by depth instead of a tree; no effect (greyed) while a state filter lists only the matching files
    - 🗀: show parent folders (with a state filter); off lists only the matching files
    - State filter, labelled with its preset: a click cycles All, Δ (Diff: hides the equal entries), =≠ (hides entries on one side only), = (same or similar); its ⏷ ticks Equal, Changed (also not compared yet), Left only, Right only (Custom when no preset matches; the last ticked box stays). A folder on both sides shows only for the entries kept below it
    - %: likeness bar, how alike each pair is (lines, pixels or bytes), measured in the background (on by default); hovering a file's bar shows where it differs, computed on the first hover: text a strip of changed lines per side, binary a strip of unequal bytes, images a thumbnail of the per-pixel difference
    - 🕒: details, each side's size and modification time right-aligned in its column (off by default); a folder shows the total size of the files the tree shows below it (filters and find apply, as in the map)
    - ≈: tolerance, differing files that pass the size, modification time or likeness criteria count as Similar
* Map view (Ctrl+M toggles Tree and Map)
    - Squarified treemap of the rows the tree shows (filters and find apply): a box per file sized by its larger side, colored by its diff state, equal files muted, with a legend of the state colors in the breadcrumb row
    - With % (likeness) on, a box present on both sides, files and folders alike, is colored by how alike its sides are, in the likeness bar's colors (Style: Difference colors), with a legend in the breadcrumb row in place of the state legend; boxes on one side only or not compared or measured yet keep their state color
    - A thin bar on a differing file shows the smaller side's share of the larger one
    - Hover shows the path, both sizes (a file's with its modification time), the state and the likeness, and for a differing file on disk where the pair differs (the likeness tooltip's map: changed lines per side, changed bytes or the image difference; Similar pairs once compared); click selects (the tree follows), double-click opens the diff, or a file on one side only alone (Options > Double-click Opens One-Sided Files), and Ctrl+D and Ctrl+Enter open the selected box as in the tree
    - Click a folder to zoom in (the pointer turns into a magnifier where a click zooms); the breadcrumb, Backspace or the mouse back button zoom out (over a zoomed-in map the back button zooms out instead of going back)
    - Right-click a box for the tree's row menu (Open Diff, Open File, the folder items, Show in Explorer, Copy Path, pairing and picks), for its left side or its only side; the right-click selects it without zooming. Picks work as in the tree, a box standing for its left side or its only side: click a file box, then Ctrl+Click another to make the first the Source (the tree's dashed outline) and the second the selected Target; double-click either, Ctrl+D or the row menu's Open Diff diff them. A click on a picked box keeps the picks, a click on any other box (a folder's zoom click too) clears them, and Ctrl+Click on an outlined box unpicks it, whichever sides the tree picked. Ctrl+C copies the selected box's file or folder as in the tree
    - Scroll (or Ctrl+scroll, pinch) zooms about the pointer, so boxes merged into `+N` and closed folders open up into named boxes; drag pans a zoomed map; middle-click, the Fit button, Backspace or the mouse back button show the whole folder again, and every folder change starts fitted
* Duplicates view (Ctrl+Shift+D toggles it with the folder diff): finds duplicate files in the left folder
    - Size collisions hashed in the background, with progress and Cancel
    - Duplicate groups shown inline in the tree; Flat (☰), Show parent folders (🗀), Duplicates only (🗐) and Hash column (#) toggles, Flat greyed while only the files with a duplicate are listed; a right-click resets a toggle to its default
    - Keep this, next/previous group, then Resolve recycles the non-keepers
    - Ctrl+C copies the selected row's file or folder as Windows Explorer does, so pasting into an Explorer folder copies it, and also its full path as text for a path bar (text only for a depot or git revision, and on Linux and macOS; a depot folder is its depot path at the root's `@change` or `@=shelf`); the row menu's Copy Path copies the same. A row's text can't be selected for copying here
* External diff tools (Options > External Diff Tools, on a folder pair)
    - Tools window with presets (zdiff-gui, TortoiseMerge, WinMerge, Beyond Compare, p4merge, VS Code, ...; on Linux and macOS Meld, KDiff3, VS Code, Beyond Compare, p4merge, and FileMerge on macOS), argument templates, rules and a Test button
    - Executables are found next to the app, at the build path or on PATH
    - Rows a tool can't diff are marked

## Occurrence highlighting
Selecting text within one row (drag, double-click a word, triple-click the line) highlights every other occurrence of that exact text in the visible rows on both sides, in purple. Matching is case-sensitive. Selections shorter than 2 characters, whitespace-only selections and selections spanning rows highlight nothing. The highlight clears with the selection (Escape, or a click elsewhere).

egui keeps its label selection private, so the pane mirrors it for one row at a time through egui's own cursor logic (`ui_egui/occurrence.rs`). Changing the selection with Shift+arrow keys isn't followed. The highlight follows the selection one frame later.

Budget: 1 ms per frame for the search, else the trigger would have become double-click only. Measured with the release build (`cargo test --release`, the `[profile.release]` settings) on `generated/scattered_20k` (the zdiff bench fixture, 20,437 rows), searching both sides of every window of 60, 100 and 200 visible rows across the whole file, with the needles `value`, `e_`, ` =`, `va` and `compute_index(`:

| visible rows | median | worst window |
|---|---|---|
| 60 | 6-8 µs | 35 µs |
| 100 | 8-12 µs | 25 µs |
| 200 | 17-24 µs | 44 µs |

**Decision: live selection.** The worst window is under 5% of the budget.

A degenerate row such as 2000 times `a`, searched for `aa`, has a match at every character. Each row therefore highlights at most 128 matches (`MAX_OCCURRENCES_PER_ROW`). With the cap, 100 such rows cost 0.46 ms median and 0.64 ms worst; 200 rows cost 0.85 ms median and 1.1 ms worst. Without it, 100 rows cost 9 ms. Highlights past the cap in a row aren't drawn.

## Use as a diff and merge tool
zdiff-gui takes p4merge-style, git-style, GNU-style and Tortoise-style arguments (`zdiff-gui --help` lists them). Each launch opens its own window, and the process exits when you close it. The examples use `C:\Tools\zdiff-gui.exe`. Replace it with your path (for example `target\release\zdiff-gui.exe`).

No console window opens. Add `-log` anywhere in the arguments to write the log to the terminal zdiff-gui was started from, or to a new console window when there is none (from cmd or PowerShell the prompt returns right away and the log interleaves with it).

Every window saves its state (options, window position, folder session) to the same place, so the last one closed wins. Add `--no-save` and that window saves nothing.

A crash (panic) appends its message, source location and backtrace to `crash.log` next to the saved state (see [Configuration](#configuration)) before the process exits.

A merge launch opens the merge view with the left file as theirs and the right file as yours. The process exits 0 only when the output was saved with no unresolved conflicts and not changed since; otherwise 1, including when the launch arguments are invalid. zdiff-gui is a GUI program, so cmd.exe and batch files don't wait for it or set `%ERRORLEVEL%`: a wrapper that reads the exit code starts it with `start "" /wait C:\Tools\zdiff-gui.exe ...`. p4, P4V, git and Tortoise wait for it.

### p4
```
p4 set P4DIFF=C:\Tools\zdiff-gui.exe
p4 set P4MERGE=C:\Tools\zdiff-gui.exe
```
`p4 diff` passes two files (a diff). `p4 resolve` (`m`) passes `base theirs yours merged`. zdiff-gui reads four files as a merge.

### P4V
Edit > Preferences.
- Diff: Other application. Location `C:\Tools\zdiff-gui.exe`, Arguments:
  ```
  %1 %2
  ```
- Merge: Other application. Location `C:\Tools\zdiff-gui.exe`, Arguments:
  ```
  -nb Base -nl Theirs -nr Yours -nm Result %b %1 %2 %r
  ```
  P4V has no placeholders for file names, so the labels are fixed role names.

### git
In `~/.gitconfig` (inside the quotes, use forward slashes in the path):
```
[diff]
    tool = zdiff
[difftool "zdiff"]
    cmd = \"C:/Tools/zdiff-gui.exe\" \"$LOCAL\" \"$REMOTE\"
[merge]
    tool = zdiff
[mergetool "zdiff"]
    cmd = \"C:/Tools/zdiff-gui.exe\" \"$BASE\" \"$LOCAL\" \"$REMOTE\" \"$MERGED\"
    trustExitCode = true
```
`git difftool -d` passes two folders, which open in the folder diff (see [Folder diff](#folder-diff)).

### TortoiseSVN / TortoiseGit
Settings > External Programs (TortoiseSVN) or Settings > Diff Viewer / Merge Tool (TortoiseGit), choose External.
- Diff Viewer:
  ```
  C:\Tools\zdiff-gui.exe /base:%base /mine:%mine /basename:%bname /minename:%yname
  ```
  Base is shown on the left, mine on the right.
- Merge Tool:
  ```
  C:\Tools\zdiff-gui.exe /base:%base /theirs:%theirs /mine:%mine /merged:%merged /basename:%bname /theirsname:%tname /minename:%yname /mergedname:%mname
  ```
  Theirs is shown on the left, mine on the right.

## Configuration

zdiff-gui reads a `.env` file only from the folder of its executable (`target/<profile>/` for `cargo run`). The working directory and its parents are not searched. Real environment variables win over `.env` values. The log (`-log`) shows which file was loaded, or that none was found.

`style.json`, `keymap.json` and `kinds.json` are in `%APPDATA%\ZDiff` on Windows and `$XDG_CONFIG_HOME/ZDiff` (default `~/.config/ZDiff`) on Linux and macOS. The saved app state and `crash.log` are in eframe's storage folder: `%APPDATA%\ZDiff\data` on Windows, `$XDG_DATA_HOME/zdiff` (default `~/.local/share/zdiff`) on Linux, `~/Library/Application Support/ZDiff` on macOS (untested).

## Known bugs
* lost_focus not called correctly on paths when holding down mouse: https://github.com/emilk/egui/issues/2142

## Todo
* Batch DiffRow performance optimzation
* user defined comparison per file format
* Maybe fixed?? ____ Some PCs egui becomes white after first launch ____

### Duplicate file diff
* Allow restoring of resolved files (maybe mark file names as red?)

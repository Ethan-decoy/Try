# Try user guide

[简体中文](user_guide.md) · [Home](../readme_en.md)

See [Download](../readme_en.md#download) for the current packages and platform support.

## Practice

Place the Windows executable in a writable folder and open `try.exe`. The main window’s bottom-right controls are **Back to tray**, **Maximize** or **Restore window**, and **Quit Try**, from left to right. Choose **Back to tray** to keep reminders running. The power button or **Quit** in the tray menu exits the app. When a card or pack has unsaved edits, you can keep editing, save and continue, or discard changes before going to the tray, quitting, or starting practice.

On Windows, the main window and image preview have a thin frame that follows Try’s appearance. Drag the title bar to move the window, double-click it to maximize or restore, or drag an edge or corner to resize. Esc also closes the image preview.

Click the tray icon on Windows or Linux to start a card. On macOS, choose **Practice** from the Try menu in the menu bar. The tray and menu-bar menus also let you open Try, Settings or About, pause or resume practice, or quit.

A correct answer turns the card green. A missed answer turns it red.

- **Fill-in** — Press Enter to check your answer. If the field is blank, you can keep typing. After a miss, the expected answer appears where you typed, with your attempt underneath.
- **Multiple choice** — Click an option or press 1, 2, or 3. The options disappear, leaving the question and the correct answer. The corner shows **Correct** or **Incorrect** without repeating a wrong choice.
- **True/false** — Click ✓ or press 1 for true. Click ✕ or press 2 for false. The corner shows whether you answered correctly. Below the question, you’ll see **The statement is true** or **The statement is false**.

Number shortcuts ignore modifier keys and repeated keystrokes from holding down a key. Long cards scroll to the correction. Scroll up to reread the question. Press Enter or click the close icon in the lower-right corner to close a missed card. Esc closes unanswered or correct cards, and Enter can also dismiss correct feedback early. Closing without submitting leaves the question ungraded.

Right-click a practice card to open its menu, or press the Menu key or Shift+F10 while the card has focus. **Stop practicing this question** unchecks the current question and closes the card, keeping its content and learning records; re-enable it in the knowledge pack. **Pause for** offers 1, 2 or 3 hours, or a custom duration. **Record this problem** saves the question, expected answer, current input and formula, result and build information as JSON in `bug_reports/` within the current data folder. The menu confirms **Recorded locally**. No network connection or written explanation is needed. The same version and reproduction case reuse one file; a failed save can be retried. Recording does not change the question or grade, and also supports incomplete or unsubmitted formulas. The menu works for answering and fact viewing. It suspends automatic closing and resumes the remaining time when closed; Esc closes only the menu.

Before submitting an answer, right-click the card and hover over **Answer mode** to see the three types. With the keyboard, highlight **Answer mode** and press the right arrow. A ✓ marks the current type. Options that need distractors or a true-or-false statement are dimmed. A selection changes the card in place and saves the type for this question. If you have started typing, confirm that you want to clear the current answer. After seeing choices or a true-or-false statement, switching back to fill-in shows a reminder that this answer is for feedback only. The next unaided fill-in answer updates your review progress.

Choose a corner of the screen work area under Settings > Card > Card position. Drag the prompt or an empty area of the card to save a **Custom position**. Choose any corner in the same menu to return to a preset. Turn on **Lock card** to disable moving and resizing gestures. You can also lock or unlock the current card just below **Pause for** in its context menu. Try saves the same preference from either entry point.

On Windows, drag an edge or corner of an unlocked card to resize it. The minimum size is 320 × 288 logical pixels. Try saves the size for both answering and fact viewing, including after restarting. **Restore automatic size** returns to a height that follows the question content.

When content overflows the card, use Page Up or Page Down to scroll a page. In View, choice, true/false, and feedback states, you can also scroll with the up and down arrows or jump to either end with Home or End.

Scheduled answer cards request keyboard focus by default, so you can type or use the number keys immediately. When gaming or avoiding interruptions, turn off **Automatically focus new cards** under Settings > Card. The complete card stays visible without activating on appearance or hover. Release the mouse and click the card to answer, or start practice from the system tray. On Windows, the card lets mouse input pass through while another window hides the cursor or captures the mouse; releasing it restores click interaction. Returning to the game keeps the card visible. Presentation recording begins when you activate the card. The preference persists through restarting; fact viewing does not take keyboard focus automatically.

Before each scheduled reminder, Windows checks the system notification state. With automatic focus off, the card may appear over busy applications such as borderless fullscreen windows. System-reported exclusive Direct3D fullscreen, presentation and lock-screen states still defer reminders without accumulating missed cards. Automatic focus also defers during system busy states; explicit manual practice remains available. Try uses the system cursor and capture state rather than detecting a game's Esc key or pause menu. Games with custom cursors or other input methods still need testing. macOS/Linux retain click-to-answer interaction but do not yet implement this game mouse protection or fullscreen query; desktop validation remains necessary.

Correct feedback and knowledge display each use their own duration, starting after a correct answer or when the answer is shown. Incorrect answers do not use the timer; unanswered cards also stay open. Automatic cards pause while the main window is open; the full interval restarts after returning to the tray and finishing practice.

At the bottom of the main window, click **Answer** or **View** to choose a practice mode. You can also Tab to the switch and use the left and right arrow keys. The footer shows the reminder status and how to start a card manually. Scheduled reminders use the selected mode. Facts close after the Knowledge display duration or with Enter/Esc.

You can also switch directly from the system tray or menu-bar menu. Open **Practice mode · Current mode** and choose **Answer** or **Knowledge**; ✓ marks the selected option. Changes save automatically and synchronize with the main window. An open card keeps its current mode; the next card uses the new selection.

Answer practice first covers participating questions without a recorded answer in their selected question type. One valid answer completes the first pass for that question, whether correct or incorrect; viewing or closing an unanswered card does not. Unanswered questions rotate, with unseen questions shown first. Added questions, newly enabled unanswered questions and question types without an answer record receive the same priority.

Once all participating questions have answer records, correct/incorrect results and actual elapsed time guide weighted reviews. Missed items get more revisits with other questions in between, and older items retain rotation opportunities. Familiar items still get maintenance within your chosen reminder interval. Typed, multiple-choice and true/false records remain separate. Fact viewing uses ordinary selection without reading or updating learning records; returning to answering retains the previous records.

## Packs and questions

Configured tags also appear before sidebar pack names. The sidebar and practice card share the Show pack tags setting. Long tags are shortened; hover to read the full text.

Use the ⋯ menu beside a pack's title to edit a short tag, such as Formulas or English. Choose a tag and name that work together, such as Formulas · Calculus or English · Words, without repeating the same information. Enter saves and Esc cancels; a blank tag stays hidden. Tags are included in pack exports. A card on the left uses its upper-right corner; a card on the right uses its upper-left corner, updating as the card moves. Settings > Card > Show pack tags hides all tags and preserves your preference after restarting. Existing packs without a tag remain unchanged; add one if desired.

Choose knowledge you want to recall at a glance, then break it into brief cues with clear answers that need little on-the-spot reasoning.

Expand **Description** below the title to read the full text. When the expanded description has focus, use the up and down arrows to scroll or Page Up and Page Down to move a page at a time. Choose **Edit** to change the description or **Add** to write one. Saving or canceling keeps the panel expanded. Switching packs displays the new pack's first-line summary.

When editing the pack name, tag or description, press Ctrl+S (⌘S on macOS) to save or Esc to cancel.

- Click a sidebar name to browse a pack. With a pack name focused, use Up and Down to browse adjacent packs, or Home and End to jump to the first or last pack. Each pack has its own participation switch. You can enable multiple packs while viewing another. Disabling and re-enabling a pack preserves its selected questions. The sidebar shows the total active packs and cards. Returning to the same pack from Settings keeps your place in the list.
- Row checkboxes control individual questions. The checkbox at the left of the table header controls the whole pack. Each row has an answer-mode menu, and **Set all types** applies a mode in bulk. A mode with missing content is unavailable until the question is edited.
- Use the sidebar plus to create a pack. Type the name and press Enter to start the first question. The down arrow imports JSON. Use **New card** at the upper right of a pack or inside an empty pack to add a question. The ⋯ menu beside the pack name provides name, tag, description, export and delete commands. When renaming a pack, type over the selected name. Enter saves and Esc cancels.
- Click a question to edit it. For fill-in, enter a prompt and an answer, with one alternative answer per line. For multiple choice, enter three options and mark the correct one. For true/false, enter a statement and choose ✓ or ✕. Click **Save** or press Ctrl+S (⌘S on macOS) to save the card. Finish using the formula keyboard first if it is open. Try focuses missing fields so you can complete them. **Cancel** keeps the original card.
- In **Answer** mode, edit a fill-in answer directly in the list. Enter saves it and Esc cancels. In **View** mode, answers are read-only, type menus are hidden and complete equations use the full row.
- To delete one question, choose Delete from its row menu or use the upper-right trash icon in its editor and confirm. Canceling deletion retains the draft. The last deletion leaves an empty pack for new questions or imports.
- To delete a pack, choose Delete from the ⋯ menu beside its title and confirm. Export first if you need a backup. Deleting the last pack leaves an empty library; restarting does not restore deleted content.

Deletion confirmation appears in the center of the window with **Cancel** focused by default. Esc also cancels. It identifies the affected pack or question. For long text, use Page Up and Page Down to scroll, or Home and End to jump to the top or bottom. Deleting a card also clears its progress. To keep it, uncheck the card or disable the pack. When an update is available, a red dot appears on the bottom-left About icon. Open About to view the update.

Import copies the complete pack into Try's local data. Moving, renaming or deleting the source JSON does not affect it. External edits require re-importing; replacing the same id asks for confirmation. In-app edits and deletions do not change the source file. Export contains pack content; reminder settings, participation and per-question modes are local preferences.

The bottom of the main window shows import and export status. If a transfer fails, it shows the reason and offers a retry. Before replacing a pack, compare both names and card counts. Replacement overwrites local changes and clears progress for removed cards. If saving a replacement fails, the confirmation stays open so you can try again. Retrying an export uses the original snapshot of the pack. If the destination already exists, start a new export and confirm the filename. Try protects the active profile files and managed folders from pack exports.

Adding to a partially selected pack leaves new questions unselected. Adding to a fully selected pack includes them. An empty pack does not produce cards; adding questions retains its enabled state. Authoring resources: [format](knowledge_pack_format.md), [AI instructions](knowledge_pack_ai_template.md). Three advanced templates contain 12 questions each, with a complementary tag and name: [Formulas · Calculus](../knowledge_packs/authoring_template.json), [English · Advanced words](../knowledge_packs/vocabulary_template.json) and [Rust · Common patterns](../knowledge_packs/rust_template.json). Their tags and names use Chinese except for Rust, preserving the authored content when you change the UI language.

### Starter examples

A fresh profile includes five small packs with four questions each. Edit or delete them, or enable only the topics you want to practice. These examples currently use Chinese prompts; changing the UI language preserves authored content.

| Topic and importable JSON | Example cue | Answer |
| --- | --- | --- |
| [Math](../knowledge_packs/math_recall.json) | `(sin x)′ = ?` | `cos(x)` |
| [English](../knowledge_packs/english_recall.json) | `hesitate` | 犹豫 |
| [Programming](../knowledge_packs/programming_recall.json) | Rust: mutable reference | `&mut T` |
| [Chemistry](../knowledge_packs/chemistry_recall.json) | Benzene: π electrons | `6` |
| [Everyday facts](../knowledge_packs/general_recall.json) | `1 nautical mile (metres)` | `1852` |

Updating retains existing packs and preferences without adding starter content or restoring deletions. Import the JSON files above if desired.

## Picture prompts

Each question can include one static PNG or JPEG. In the question editor, choose **Add image** to select a file, or drop an image file onto the main window while editing a question. You can replace or remove an existing picture, and click the preview to enlarge it. Save commits the complete question; cancel preserves its original picture.

Practice uses the compact card: short prompt, picture, then the answer controls. A picture can serve as the entire prompt. Input, multiple-choice and knowledge cards then omit the caption and its spacing. A numbered “Picture question” entry remains in the main list for editing. Picture questions that need a text prompt keep it; true/false still shows the judgment statement. A prompt is required when there is no picture.

Pictures keep their colors and aspect ratio, and work with input, multiple choice, true/false and knowledge display. Click a picture to open a larger window; Esc closes that window. Automatic dismissal pauses while viewing the enlarged picture; continue answering or dismiss the card manually afterwards. Press Enter or use the close icon to dismiss a missed card.

Try copies images into its own `media/` data folder, so moving or deleting the original file does not affect the question. Source files are limited to 8 MiB, 12 million pixels and 8192 pixels per dimension. Background processing resizes the display image to at most 524288 pixels. Each pack can use up to 128 distinct images totaling 16 MiB after processing. Shared pictures are removed only when no question or active draft references them.

Export still produces one JSON file, with the pictures included. Importing it on another computer restores them. Text, formulas and images share the same pack format. Preserve the complete Windows portable `data/` folder, including `media/`, when moving the app. Missing or damaged pictures produce an error instead of a wrong-answer result.

## Formulas

In the question editor, select a prompt, answer, or choice, then choose **Text** or **Formula** to the right of its heading. New fields start as text. For code, paths, and vocabulary, Try compares the typed answer with the expected spelling or aliases after trimming leading and trailing whitespace. Switching to Formula and back to Text preserves the original spelling and spaces when you make no edits in between.

Fill-in cards use the format saved for the answer. You can set the prompt to **Formula** and keep an answer such as `m/s` in **Text**. Older answers without `answer_latex` use text matching. To enable formula entry and matching for an older card, switch its answer to **Formula** and save.

Formula answers use the formula editor from the first keystroke. Type expressions such as `sin(pi/3)` or `sqrt(3)/2`, or paste supported LaTeX. Press `/` after the numerator to build a stacked fraction and move the caret into the denominator. Use ƒ to show or hide the keypad. If you submit an unfinished fraction or root, the card brings the message below the answer field into view.

In math questions, paste compact forms such as `lnx` and `sinx`, or enter coefficient expressions such as `yln(x)` and `ysqrt(x)` using the math editor's recognition. Answer matching accepts implicit multiplication and redundant scalar parentheses, for example `2x`, `2*x` and `2*(x)`, while retaining function-argument and exponent boundaries.

Click a numerator, denominator or exponent to position the caret. Arrow keys move through layout; hold Shift with arrows or click in the formula to extend selection, or drag to select. Formula clipboard operations exchange supported LaTeX; ordinary text keeps its source. Ctrl+Z / Ctrl+Y undo and redo. Normalization supports written forms without arbitrary algebraic simplification or approximate numeric comparison.

Operators such as `+` and `-` stay in the current exponent or subscript. To continue outside it, press the right arrow at the end of that row or use Space to move out.

ƒ opens the keypad below the field, with functions, symbols, fractions, roots, powers, integrals, sums, limits, matrices and cases. Practice uses the same input control with the keypad open or closed, retaining unfinished formulas, the caret, selection and undo history. Enter checks the answer directly; unfinished formulas show a completion hint. Esc collapses an open keypad; with it closed, Esc dismisses an unanswered card.

The math keypad has Structures and Symbols pages. Use your physical keyboard for numbers, letters and ordinary operators. Structures provides fractions, scripts, base logarithms, roots, derivatives, integrals, sums, products and limits; Symbols has nine categories. In math input, type `log` to fill its base, then Tab to the argument, using the same structure as the logarithm tool. Existing `log_2(x)` input remains valid; `log(x)` omits an explicit base. Commands including `sqrt`, `frac`, `sum`, `int` and `lim` create editable structures directly. Ordinary text answers retain text input.

Tab moves to the next field and Shift+Tab returns to the previous one. In `log²(x)`, press Shift+Tab from `x` to edit the exponent, then Tab to return to the argument. Space exits the current structure. Arrow keys move through its typeset positions. Operators stay inside an exponent or subscript until you move out. Typing `sqrt(3)/2` closes the root at the right parenthesis before entering the outer denominator. Immediately after automatic expansion, Ctrl+Z restores the literal command and Ctrl+Y reapplies the expansion.

Hover for a tool's description. Undo and redo are enabled when their history is available. Collapsing the tools retains the selected range. In practice, use ƒ or Esc to collapse the keypad; the question editor retains Apply formula and Cancel.

In the question editor, ƒ edits the selected formula content. Apply formula or Enter writes it back to that field; Esc cancels that edit. Ordinary text and mixed text/math remain available in the content editor.

Expanding and collapsing follows the selected screen corner or your manually placed position. Temporary movement to fit the screen does not overwrite the remembered position.

The content editor's move-out and unwrap controls adjust scope while retaining contents. The keypad's Clear button (C in older versions) clears the current field; undo restores the previous draft and position. Clearing does not submit. Structural tools use the caret and selection. Empty templates can be revisited.

## Settings and pauses

Settings → Card → Show card hints is on by default. Turn it off to hide the reminders to press Enter, select an option by number, or click to activate a card. The card keeps its original height and spacing when the text is hidden. Keyboard shortcuts still work. Incomplete formulas and missed answers still show their feedback. Try remembers your choice after restarting.

Settings → General → Interface animations is on by default and remembers your choice. On Windows, menus, precise time controls, and About fade in place when opened with the mouse. Clicking the gear fades Settings content in place. Clicking another section brings its content in from the side of the selected tab with a short fade. The selection slides into place when you switch practice modes. Practice cards gently grow into view and shrink as they close. When you answer correctly, a thin green outline expands around the answer or the true/false conclusion. A fainter line follows the card’s rounded edge and fades as it spreads outward. After a miss, a thin red line draws inward and fades at the card’s edge as the correction settles into place. Turning animations off shows the result immediately, with the same colors and Enter shortcut. Try also follows the Windows animation setting.

Select the gear icon in the lower-left corner to open Settings. The About icon beside it shows the version and available updates. Practice, Card and General organize the settings. Changes save automatically; a save failure retains valid data. General > Appearance offers Light, Dark and System, with System as the default. The main window, native title bar and practice card update together, and System follows changes to the operating system's appearance. Your choice persists through restarting; existing saved Light or Dark choices remain valid. Choose system language, Simplified Chinese or English under General > Language. Pack content keeps its authored language.

Under Practice, set Correct answer duration and Knowledge display duration independently. Missed cards stay open until you press Enter or click the close icon. Interval presets are 15, 25, 30 and 45 minutes. Correct-answer presets are 1, 2 and 3 seconds, and knowledge-display presets are 5, 8, 15 and 30 seconds. Open the adjacent time control and type over the selected value. Intervals accept 1–1440 minutes and both display durations accept 1–60 seconds. Enter applies and Esc cancels. Existing profiles initially use their previous display duration for both settings, then save each independently.

A temporary pause lasts for its selected duration; Pause lasts until Resume. Pauses survive restarting. Resume starts the full interval without catching up missed cards. Manual practice works during pauses and quiet hours and does not resume automatic reminders.

Try saves your practice mode and restores it on normal startup, launch at login and after an in-app update.

Daily quiet hours and launch at login are off by default. Quiet hours can span midnight, with 22:00–08:00 as the initial range. Launch at login starts in the tray. On Windows, choose a work-area corner or drag the card's prompt/empty area to position it.

If a quiet-hours time is incomplete or fails to save, Try keeps your input and shows the schedule still in effect. In either time field, press Enter to retry or Esc to restore the saved times. You can also click **Revert**. You can continue editing, save or discard the draft before returning to the tray, starting practice or quitting. An update waits for the draft to be resolved. Other edits that already saved remain in place.

## Data, updates and feedback

Windows distribution builds create `data/` beside the executable, with settings and packs in `state.json` and personal practice state in `learning_state.json`. Existing profiles without history start as unassessed; fact viewing does not create learning records. Pack exports contain no personal history. Mac/Linux use system application data folders. Development profiles and custom directory arguments are in the [development guide](development.md).

Quit Try before backing up or moving the entire data directory. If Try cannot save learning records after deleting or replacing cards, it keeps `pending_history.json`. Close any program using the file and restart Try so it can finish cleaning up. Reusing the affected card IDs may have to wait. If you moved the learning file, keep the pending file in place, quit Try and return the original `learning_state.json` to the data directory. If `state.json` is missing, back up the remaining files before restoring the matching library.

Try checks the stable release marked Latest on GitHub. Choose **Update & restart** to download it. You can view progress or cancel. After downloading and verification, Try installs the update and restarts automatically without another confirmation. Save or cancel open edits before starting. New edits or a pending import opened during the download defer restarting; saving or cancelling them resumes the update automatically. You can still cancel the update while it waits. Failed downloads or verification do not restart the application. Try replaces the program at its original location and restarts with the same data directory, preserving settings, packs, pictures and learning records. The previous program is kept until the updated application loads its profile and starts successfully. A failed replacement or startup attempts to restore the previous program and profile backups; if recovery is blocked, Try shows where the backups were preserved.

If recovery was interrupted, versions that recognize `.try_recovery_pending.json` check local files at startup. If the files do not match, copy the current data directory first. Follow the instructions to restore the listed files from the same backup and restart Try. Leave the marker in place. Try clears it when the files match.

Choosing the download action first checks the latest public release again, independently of the daily automatic-check interval, then downloads that version. You can cancel during checking or downloading and retry after a failure. A failed check does not continue installing an older cached version.

Compatibility starts with 1.0.0. Back up your entire data folder before upgrading from a 0.x preview. Try reuses data it can read, but migration from previews is not guaranteed. Move the executable and data together when moving the portable app. If launch at login was enabled, turn it off and on at the new location to update the startup entry.

The lower-left ⓘ opens About for version, manual update checks, homepage and notices. Esc or clicking outside closes it. Complete license information is in [licensing](licensing.md).

By default, Try checks in the background every 24 hours, starting at least 30 seconds after launch. If a scheduled check encounters a temporary network error, Try retries once after an hour. The schedule carries over when you restart. A red dot on the About icon in the lower-left corner indicates an available update. You can turn off **Check for updates automatically** under Settings > General and still check manually.

Report problems or suggest improvements through [Issues](https://github.com/Ethan-decoy/Try/issues).

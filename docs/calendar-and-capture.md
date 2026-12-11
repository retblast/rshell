# Calendar and capture

Open the system menu from the clock. Select the date to open the calendar.
Use Previous month, Today, and Next month to move through the calendar.
Page Up, Home, and Page Down perform the same actions. The calendar reads
the first day of the week and names from the locale.

The agenda uses `khal` when it is installed and configured. It shows up
to 12 events from the next seven days, using khal's timezone and repeat
rules. Set up calendar accounts and synchronization outside rshell.

Select Screen Capture in the system menu to take a screenshot. Choose all
displays, one display, a window, or a region. A region selection can be
canceled with Escape. Screenshots are copied to the clipboard and saved to
the Screenshots folder in your Pictures directory. Turn off saving to
keep only the clipboard copy.

Display screenshots need `grim`. Region selection needs `slurp`. Window
screenshots use Hyprland's window capture interface. The cursor option
applies to display and region screenshots.
Clipboard copies need `wl-copy` from `wl-clipboard`.

Screen recording needs `wf-recorder`. Choose an output or a region.
Reopen the system menu and select Screen Recording to see the timer or
stop. Recordings are saved to the Recordings folder in your Videos
directory.

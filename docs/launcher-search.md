# Launcher search

Open the launcher with `rshell launcher` or your existing shortcut.

- Type an app name to launch an installed app. Right-click an app result to pin or unpin it.
- Type `windows:` to switch to an open window. Add words from its title, app ID, or workspace number to filter the list.
- Type at least two characters to include indexed files. Prefix the query with `files:` to see only files. Select one to open it with the default app.
- Type an expression such as `12 * (3 + 4)` to calculate it. Use `=` for a number by itself. Select the result to copy it. The calculator supports decimals, parentheses, the four basic operators, remainder with `%`, and powers with `^`.

File search uses [LocalSearch](https://gnome.pages.gitlab.gnome.org/localsearch/) through its CLI. Install the `localsearch` command and make the `org.freedesktop.LocalSearch3` user service available. LocalSearch controls what locations are indexed. File activation uses GIO. App search and calculator results work when the indexer is unavailable.

## Keyboard switching

Bind `rshell windows` to open the launcher in window mode. The last window you
used is selected first, with the current window at the end. Use Up and Down to
move in either direction and Enter to focus the selected window. Type the app ID
to narrow the list to windows from one app. Escape closes the launcher.

Bind `rshell overview` to open or close the workspace overview. From the
overview, Tab moves between controls and Enter activates them.

## External search providers

rshell accepts optional D-Bus plugins that implement
[GNOME SearchProvider2](https://developer.gnome.org/documentation/tutorials/search-provider.html).
Put the provider's bus name and object path in `RSHELL_SEARCH_PROVIDERS` in
the rshell process environment. Separate providers with commas. For example:

```sh
export RSHELL_SEARCH_PROVIDERS=org.example.Search@/org/example/Search
```

Use the `BusName` and `ObjectPath` from the provider's registration file if
it already registers with GNOME. rshell uses `GetInitialResultSet`,
`GetResultMetas`, and `ActivateResult`. It supports up to four enabled
providers and shows up to four results from each. Providers run outside
rshell and receive search terms when enabled. File-only and calculator
queries stay with their respective built-in providers.

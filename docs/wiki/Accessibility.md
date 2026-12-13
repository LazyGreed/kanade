# Accessibility

Kanade draws its own windows, so no toolkit registers an accessibility tree for
it. The `ui` Module builds one from the controls the views already draw
([ADR 0095](../adr/0095-semantic-tree-from-input-targets.md)), and an AT-SPI
bridge can serve it to screen readers.

## Turning the AT-SPI bridge on

The bridge is opt-in. Start the shell with `KANADE_ATSPI=1`:

```sh
KANADE_ATSPI=1 kanade
```

It needs a running accessibility bus (`at-spi-bus-launcher`, started by most
desktops when an assistive technology asks for it). If the bus or its registry
is not up yet the bridge retries for a few seconds; after that it gives up and
`kanade status` says `at-spi: unavailable` until the shell restarts. `kanade
status` says `at-spi: serving`, `off` or `unavailable`.

## What a screen reader sees

Kanade registers as one application on the accessibility bus. Each window is a
frame, and every control the views describe is a node under it, with:

- a name: its public label (an app name, "Wi-Fi"), or the end of its id;
- an AT-SPI role: panel, push button, toggle button, slider, entry, password
  text, list, list item, menu, menu item, page tab, frame, application;
- states: enabled, sensitive, showing, visible, focused, focusable, editable,
  checked/checkable, selected/selectable, pressed;
- its bounds, in the window's logical pixels;
- its children, and a stable object reference a client can hold, with an
  accessible id that is window-qualified (`window/node`).

A node that takes a click also offers the `click` action, which presses it
through the same input path a real pointer uses. A text input's `GrabFocus`
presses it too.

The tree is the same one `kanade ui describe` prints, under the same mode: the
default `structure` mode says roles, names, states and bounds, and any content a
user or the world wrote is redacted. `ui.describe = content` shows it as it is
(this is for debugging on your own machine; the socket and the bus are for your
user only). A password field's text is never exposed in any mode.

## Lock

While the session is locked, Kanade's application on the accessibility bus has
no children. This is checked before the short-lived cache and again after a
fetch returns, so a tree read before the lock is not served during it, and the
lock screen's contents are never in the tree.

## Limitations

- Read-only text and values: the `Text`, `EditableText` and `Value` interfaces
  are not served, so an entry's text and a slider's level are not readable
  through them. Names, roles, states and children are.
- No object events: a change is seen the next time a client reads (within a
  second), not announced.
- Coordinates are window-relative: Kanade does not know where its layer
  surfaces sit on screen, so screen-coordinate requests are answered in window
  coordinates.
- Only what the views describe is in the tree. Controls with no
  `.semantics` annotation are missing, as they are from `kanade ui`.
- Content names in the default mode are static ids, not user text.

## Checking it

With the accessibility bus running:

```sh
KANADE_ATSPI=1 kanade
busctl --address="$(gdbus call --session --dest org.a11y.Bus \
  --object-path /org/a11y/bus --method org.a11y.Bus.GetAddress | tr -d "'()")" list
```

`accerciser` or `orca` show Kanade in the application list. `kanade ui
describe` shows the same tree as JSON.

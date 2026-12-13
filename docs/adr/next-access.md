# AT-SPI over the semantic tree

Status: proposed. Builds on [ADR 0095](0095-semantic-tree-from-input-targets.md) (the tree),
[ADR 0096](0096-ui-describe-privacy-modes.md) (what may be said), [ADR 0098](0098-ui-is-refused-while-locked-and-the-socket-is-user-only.md)
(the lock gate) and [ADR 0027](0027-dbus-through-zbus.md) (zbus).

## Context

Kanade draws with the GPU and has no toolkit, so no widget library registers an
accessibility tree for it: a screen reader cannot find the Island, the Dock or a
Surface. ADR 0095 built a semantic tree out of the input targets the views
already make, and ADR 0099 exposes it as `kanade ui`, shaped like an
accessibility node, but explicitly with no AT-SPI adapter.

AT-SPI is the D-Bus protocol Linux assistive technology speaks. It lives on its
own bus, found through `org.a11y.Bus.GetAddress` on the session bus, and an
application registers there with `org.a11y.atspi.Socket.Embed`. zbus is already
a dependency, so the bridge below needs no new crate.

## Decision

- **Opt-in.** `KANADE_ATSPI=1` starts the bridge from the `ui` Module's start;
  without it no thread runs and no bus connection is made. There is no config
  key: the tree it serves is already governed by `ui.describe`, and an
  experimental adapter should not become a default of every session.
- **Discovery and registration.** The address comes from
  `org.a11y.Bus.GetAddress` on the session bus (`AT_SPI_BUS_ADDRESS` overrides
  it, for a test bus), then a zbus connection to it. The application exports its
  root at `/org/a11y/atspi/accessible/root` with the `Accessible` and
  `Application` interfaces, a `Cache` at `/org/a11y/atspi/cache`, and calls
  `Embed` on the registry's root, keeping the returned reference as its parent.
  The bus or the registry may still be starting, so a failed bring-up is
  retried a few times; after that any failure leaves the feature quietly
  unavailable, and `kanade status` says so. The shell runs as before.
- **The tree is not copied.** A D-Bus request asks `kanade ui describe` over
  Kanade's own IPC socket, so the AT-SPI tree is the tree `kanade ui` reads:
  `ui.describe` decides what may be said, a redacted label or value is redacted
  in both, and a password's text was never in it. The answer is reused for one
  second, so walking a window costs one call and not one per property. The
  fetch runs on its own thread, never on zbus's executor, and exporting a new
  node happens there too: an interface method only waits for the answer, so the
  object server is never asked to run from inside its own dispatch, and a slow
  shell delays the connection's requests instead of deadlocking it.
- **Lock.** While the session is locked the application answers with no
  children, checked before the one-second cache, not after: a tree read before
  the lock cannot be served during it. The lock is checked again after the fetch
  returns, and an answer made before the lock is dropped rather than published.
  The lock screen's own contents are never in the runtime's tree in the first
  place.
- **Objects and paths.** Every window is a `frame` under the application root,
  and each node is a child of its semantic parent. Object paths are slots that
  are never reused for another node: a client holding a reference either finds
  the same node or a defunct one (invalid role, no children), never a different
  one. The `Cache` interface gives the whole tree in bulk with the parent,
  child count, interfaces, name, role, description and state word of each. The
  `AccessibleId` of an entry is window-qualified (`window/node`), since a node
  id is only unique inside its window.
- **Interfaces served.** `Accessible` and `Component` on every node, `Action`
  on a node that takes a click, `Application` on the root, and `Cache`. An
  action is the same `kanade ui press` the CLI makes, so it goes through the
  runtime's own pointer path; `GrabFocus` is that press for a text input. Not
  served: `Text`, `EditableText`, `Value`, `Selection`, `Table`, and no object
  events. The `Cache` says version 1: version 2 adds only the `Ready` signal,
  and this bridge emits no signals, so a client calls `GetItems` directly
  instead of waiting for one.
- **Names.** A node's AT-SPI name is its public label (an app name, "Wi-Fi"),
  else the end of its id, which is source text. A redacted label is never
  spoken as `<redacted>`, and content never becomes a name.
- **Coordinates.** Component extents are the window's logical pixels, as the
  runtime tree gives them. Kanade does not know where its layer surfaces sit on
  the screen, so a request for screen coordinates is answered in window
  coordinates; this is a limitation, not a guess at the origin.
- **Idle.** The bridge reads and builds nothing until a client asks; the
  connection then serves from zbus's executor, and the one-second answer is the
  only state it keeps.

## Consequences

- A screen reader or `accerciser` can discover Kanade, read the window and node
  names, roles, states and children, and activate a control by name.
- Without a running accessibility bus the feature reports `unavailable` in
  `kanade status` and nothing else changes.
- No live announcements: a Surface opening or a value changing is seen on the
  next read (within a second), not pushed as an event. Text editing and slider
  values are not exposed through their AT-SPI interfaces yet, so a client reads
  an entry's name and state but not its text.
- In the default `structure` mode most content names are the static id
  (`wifi`, `item`), not what the user wrote; `ui.describe = content` shows the
  real text to whoever can reach the bus, as it already did for `kanade ui`.

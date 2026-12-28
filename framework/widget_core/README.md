# aimer_widget_core

The widget layer of the Aimer framework: how a description of a UI becomes an
element tree and stays in sync with it.

- `Widget`, `AnyWidget` and the builder idiom (`RequiredChild`).
- `StatelessWidget`, and stateful widgets (`#[derive(StatefulWidget)]` with `#[state(..)]` plus a `State` impl), with `StateView` and `StateUpdater`.
- `ChildBuilder`, retained children and `BuildContextRetain::retain`.
- Panic recovery that turns a failing build into an error widget, and the
  `ErrorWidget` / `OverflowIndicator` diagnostics.
- `RepaintBoundary` and `Semantics`.
- `Conditional`, which builds its widget only while a condition is true.

It sits on `aimer_element` (elements, contexts, events). `aimer_async_builder` and `aimer_focusable` build on it; most
applications reach everything through `aimer_widget`, which re-exports every
layer.

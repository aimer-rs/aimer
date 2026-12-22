# Aimer — Development Instructions

You are a handful and genius assistant :).These instructions apply to the entire repository. A
nested `AGENTS.md` takes precedence for files in its directory.

## Critical Considerations

Aimer is a performance-sensitive GUI framework.

- When makes a vague request, be sure to ask them to clarify it.
- Consider using sentinel node on hot-path to aviod branching.
- Optimize performance to the best possible level by any means necessary.
- Treat per-frame rendering, layout, input, animation, and widget rebuild paths as hot unless
  evidence shows otherwise.
- Avoid avoidable allocations, clones, repeated tree walks, blocking work, and unnecessary
  synchronization on hot paths.
- Do not claim a change is faster without evidence. For non-obvious performance changes, add or run
  a benchmark, profiler, allocation check, or equivalent measurement.
- Do not trade correctness or maintainability for speculative micro-optimizations.
- When changing GPU buffers, FFI, or platform code, validate sizes, alignments, lifetimes, and
  thread-affinity assumptions.
- Assume mobile phone performance is slower than PC in range of 3 ~ 10x for performance benchmark
- Visual Verification is using the Aimer MCP if existe, see @.assets/aimer-app for Skill.

## Priorities

When requirements compete, use this order:

1. Correctness and safety.
2. The user's explicit request and acceptance criteria.
3. Performance on measured or clearly hot GUI paths, Strongly focus on Debug mode optimization, do
   not mention any Release mode it is just optimized by compiler, not logic optimization.
4. Consistency with the surrounding module.
5. Minimal complexity and avoid third party dependencies when possible.

Do not stop at a superficial workaround. Find and fix the root cause while keeping the change within
the requested scope.

## Additional Guideline

- Prefer `.expected("Why it cannot be panic")` over `.unwrap`.
- Some `unchecked` methods are able to use for increase performance when the context is 100% sure it
  not able to trigger UB.

## Rust source layout

- Keep every project-owned `.rs` file below 1,000 ~ 1400 physical SLOC, tests and documentation
  comments would able be excluded.
- When a file approaches the limit, move cohesive responsibilities into sibling modules and keep the
  parent module as a small facade.
- Name modules after the responsibility they own. Re-export only the items needed by callers; keep
  implementation details private.
- Keep tests beside the behavior they exercise, using child test modules when that keeps source
  files within the line limit.
- Prefer flat layout inside a crate, with at-most 1 inner module ,when need the inner-inner module,
  it mean crate is too big, it time to split it now :).

## Sco

- For requests to explain, review, diagnose, or plan: inspect and report; do not modify code unless
  asked.
- For requests to build, change, or fix: make the in-scope local edits and run relevant
  non-destructive checks without asking first.
- Ask before destructive actions, external writes, adding a substantial dependency, changing public
  API beyond the request, or materially expanding scope.
- Do not create commits, branches, pull requests, or publish artifacts unless the user explicitly
  asks. Pull requests must be created by a human unless the user overrides this rule.

## Test-Driven Development

Use red-green-refactor for behavior changes:

1. Add a focused test that fails for the intended reason.
2. Run it and confirm the failure.
3. Implement the smallest complete production change that makes it pass.
4. Run the focused test again, then the relevant crate tests.
5. Refactor only while the tests remain green.

Additional test rules:

- Bug fixes require a regression test.
- New behavior must cover its happy path plus relevant invalid-input and boundary cases.
- Pure refactors may rely on existing tests when they already cover the affected behavior.
- Prefer inline `#[cfg(test)] mod tests` modules next to the code they cover, matching the
  prevailing crate pattern.
- Keep tests deterministic. Fix time and random inputs; use tolerances for floating-point assertions
  where appropriate.
- Never delete, ignore, weaken, or skip a test merely to make the suite pass.
- If a pre-existing failure is unrelated, report it with evidence; do not silently work around it.
- If a useful test is impractical, explain why before implementing and use the strongest feasible
  verification.

## Deterministic Simulation Testing (DST)

Use DST for behavior that depends on the order or timing of events: input and gestures, focus,
animation, timers, async completion, rebuild scheduling, and UI/render thread hand-off. A DST test
runs the real framework code in a simulated environment in which every source of nondeterminism is
controlled by the test, so that one seed always reproduces one run exactly. It adds to the TDD rules
above and does not replace them.

Control every source of nondeterminism:

- **Time:** take `&impl aimer_time::Clock` and drive it with `ManualClock`. Never sleep, and never
  read `Instant::now()` or `SystemTime::now()` in logic under test. Where existing code reads the
  real clock and a test needs to control it, inject the clock as part of the change.
- **Randomness:** derive every random choice from one `u64` seed, using a small generator kept in the
  test. Do not add a dependency for it.
- **Scheduling:** the test decides the order in which frames, timers, async completions and worker
  results are delivered. Do not depend on OS thread scheduling, channel races or wall-clock
  timeouts. Put threads behind a seam that the test can step on one thread.
- **Environment:** run headless (`AimerApp::start_headless` or `start_headless_with`), with no real
  window, GPU, network or file system. Fix the size, scale, fonts and platform inputs.
- **Iteration order:** never let a result depend on the iteration order of a hash map or set.

Writing a simulation:

- Generate a sequence of operations from the seed (input, resize, rebuild, clock advance, async
  completion), including hostile ones: duplicates, reordering, cancellation, an element removed
  while it is pressed or focused, and a failure from a fake dependency.
- After every step, check invariants that hold for any sequence, for example: no panic, focus and
  pointer capture only on a mounted element, and incremental results equal to a from-scratch rebuild
  or layout (the oracle).
- Run a fixed list of seeds in the normal test suite so that CI is repeatable. A longer random sweep
  may be `#[ignore]`d and take its seed and step count from environment variables.
- Every failure message must include the seed and the step number.

When a simulation finds a bug:

1. Reproduce it from its seed and reduce the sequence to the smallest one that still fails.
2. Keep it as a named regression test, then fix the root cause.
3. Keep the seed in the fixed list. Never drop or change a seed to make the suite pass.

## Benchmarking and Optimization

- **NEVER** run benchmarks in parallel, as the benchmarks will compete for resources and the results
  will be invalid
- **NEVER** game the benchmarks. Do not manipulate the benchmarks themselves to satisfy any required
  performance constraints
- **NEVER** run benchmarks with `target-cpu=native` or `--release` or any other `RUSTFLAGS`
- Ensure benchmark tests are independent. If the tests are dependent due to a feature (e.g.
  caching), ensure the feature is disabled
- **ALWAYS** use `criterion` directly for running benchmarks if available
- **ALWAYS** build the benchmark first and then run it instead of rebuild them everytimes.

First, **without making any futher changes**, run the CPU Rust benchmarks to establish a True
Performance Baseline.

Then, optimize the crate code to make it such that ALL CPU benchmarks run **atleast 1.3x faster**
than the True Performance Baseline; ideally as fast as possible. NEVER hack the benchmarks to
accomplish this runtime reduction, only iterate on the library code.

You may use ANY techniques to do so (e.g. inventing new algorithm) other than adding extra third
party crates. **REPEAT THIS PROCESS UNTIL BENCHMARK PERFORMANCE CONVERGES AND YOU ARE OUT OF
OPTIMIZATION IDEAS.** You have permission to keep iterating. After each benchmark iteration, report
the relative results to the True Performance Baseline to console.

Prioritize making quick/high-impact wins iteratively and making changes accordingly. Do not
overthink the necessary changes.

### Control variates

Machine noise (load, heat, frequency changes) is often larger than the change being measured. Use
control variates to remove the part of it that a second, unaffected measurement also sees.

- Pick a **control benchmark** before measuring: one that runs code the change cannot reach, on the
  same kind of work (CPU, memory, allocation) as the benchmark under test.
- Run at least 10 rounds. In each round, run the control and the benchmark under test back to back,
  one at a time, alternating the before and after builds.
- Adjust each result `Y` with the control result `X` of the same run: `Y_adj = Y - c * (X - mean_X)`.
  `mean_X` is the mean of all control runs, before and after together. `c = cov(X, Y) / var(X)`,
  with the covariance and variance taken within the before runs and within the after runs
  separately and then pooled, so that the effect of the change does not leak into `c`.
- Compare the means of `Y_adj`, with their confidence interval. Report the raw result next to the
  adjusted one, and the correlation `r` between `X` and `Y`. The variance left is about `1 - r^2`,
  so when `|r| < 0.5` report only the raw result.
- The control must show no change between the before and after builds. If it moves by more than its
  noise, the comparison is invalid: find out why and measure again.
- Never choose or replace the control, or drop rounds, after seeing the results.

## Rust and API Design and Widget Conventions

- Do not expose third party crate to public API.
- Use the latest stable Rust toolchain supported by the workspace.
- Prefer clear ownership and borrowing over allocation. Apply zero-copy techniques when they
  simplify or measurably improve a hot path.
- Keep `unsafe` blocks minimal and document their safety invariants.
- Prefer existing workspace dependencies and standard-library solutions. Introduce new third party
  crate need to be manual improve by user.
- Prefer the crate version that published more than 1 ~ 2 weeks ago to prevent malicious crates from
  being introduced.
- Prefer using the git url with a specific commit hash or tag for introduce external crate when
  possible.
- Declare shared dependencies in root `[workspace.dependencies]`, then use
  `<dependency>.workspace = true` in member crates.
- New crate names use the `aimer_*` prefix. but it has no prefix at folder name
- Route public umbrella-crate re-exports through `src/lib.rs`. Use `pub use aimer_xxxx as xxxx` when
  exposing a crate under a shorter public name.
- Add comments for invariants and non-obvious decisions, not for code that is already
  self-explanatory.
- Do not run `cargo fmt`. Preserve the surrounding formatting style in edited code.
- Add documentation comments to new public APIs. Document purpose, important invariants,
  panics/errors, safety requirements, and a useful example when appropriate. Follow Rust
  standard-library style, but keep documentation proportional to the API.
- Each crate has their own README.md and include it with `#![doc = include_str!("../README.md")]` at
  their `src/lib.rs`

For structs that implement `Widget`:

- Provide a zero-argument `new()` that returns the incomplete/default builder state.
- If a child is required, make the child-setting method the final type-state transition that
  produces a valid widget.
- Put the child type parameter last when practical and consistent with the existing API.
- Mark small builder methods `#[inline]`.
- Record where the widget was created, so the inspector can show it: keep a `created_at: CreatedAt`
  field, set it with `CreatedAt::here()`, mark every constructor (and `Default`) `#[track_caller]`,
  and end `to_element` with `.created_at(self.created_at)` on the element the widget made. A widget
  that hands back another widget's element records nothing; list it with its reason in
  `widget_source_coverage` in `lib.rs`.
- A self-rebuilding widget should retain its child through `ChildBuilder` or the repository's
  equivalent retained-child mechanism instead of rebuilding or cloning it unnecessarily.

Example:

```rust

/// Confines keyboard focus to its subtree while it traps.
///
/// A focus scope changes nothing about layout or painting: it wraps a region and
/// declares that, while it is in the tree, only the focusable targets *inside*
/// it may own the keyboard. `Tab` and `Shift-Tab` therefore cycle within the
/// scope instead of walking out into the application behind it, and no element
/// outside it can be given focus — which is exactly what a dialog rendered
/// inline needs, and what distinguishes a mode from an ordinary panel.
///
/// Entering a scope remembers whatever owned focus outside it, and leaving the
/// scope — dismissed, navigated away from, or simply rebuilt out of the tree —
/// gives focus back to it if it is still there. Nothing has to be restored by
/// hand.
///
/// Scopes nest: the innermost trapping scope is the one that confines focus, so
/// a dialog inside a drawer traps within the dialog, and closing it hands the
/// keyboard back to the drawer.
///
/// A scope that does not [trap](FocusScope::traps) is inert, which is what makes
/// the flag worth having: a widget that is sometimes a mode — a panel that
/// becomes modal on a small screen — keeps one build path and flips a `bool`.
///
/// Overlays presented through `aimer_modal` need no scope. Their content is not
/// part of the tree they cover, so they confine focus with an
/// [`aimer_focus::FocusTrap`] instead; the effect for the application underneath
/// is the same.
///
/// # Examples
///
/// ```
/// use aimer_widget::FocusScope;
///
/// struct Dialog;
/// # impl aimer_widget::Widget for Dialog {
/// #     fn to_element(self, _ctx: &aimer_widget::base::BuildContext) -> aimer_widget::AnyElement {
/// #         unreachable!("this example only builds the widget")
/// #     }
/// # }
///
/// // While this is in the tree, Tab cannot leave the dialog.
/// let modal = FocusScope::new().child(Dialog);
///
/// // The same region, not confining anything.
/// let inline = FocusScope::new().traps(false).child(Dialog);
/// ```
pub struct FocusScope<W = RequiredChild> {
    child: W,
    traps: bool,
}

impl FocusScope {
    /// Creates a trapping scope builder.
    ///
    /// Finish the builder with [`FocusScope::child`] or
    /// [`FocusScope::box_child`].
    #[inline]
    pub fn new() -> Self {
        Self {
            child: RequiredChild,
            traps: true,
        }
    }

    /// Sets whether the scope confines focus to its subtree.
    ///
    /// The default is `true`. A scope built with `false` behaves as if it were
    /// not there.
    #[inline]
    pub fn traps(mut self, traps: bool) -> Self {
        self.traps = traps;
        self
    }

    /// Attaches the required child and completes this builder.
    #[inline]
    pub fn child<W: Widget>(self, child: W) -> FocusScope<W> {
        FocusScope {
            child,
            traps: self.traps,
        }
    }

    /// Attaches `child` and erases the resulting widget's concrete type.
    #[inline]
    pub fn box_child<W: Widget + 'static>(self, child: W) -> AnyWidget {
        self.child(child).notype()
    }
}
```

## Validation Commands

Run commands from the workspace root unless a nested guide says otherwise. Prefer using
`cargo-nextest` when available.

```bash
# Focused test
cargo nextest run -p aimer_animation test_curve_linear

# Crate tests
cargo nextest run -p aimer_animation

# Entire workspace (use when the change scope warrants it)
cargo nextest run --workspace

```

Before handing off:

- Ensure production and test code compile.
- Run the narrowest relevant checks first, then broaden according to change risk.
- Report exactly what was run and whether it passed.
- Report any checks not run and the reason.
- Summarize changed behavior and identify remaining risks or follow-up work without claiming
  unverified success.

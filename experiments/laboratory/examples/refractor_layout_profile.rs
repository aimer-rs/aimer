//! Dirty-reconcile profile on a tree shaped like the Refractor code editor.
//!
//! `framework_phase_profile` rebuilds a flat column of containers. A real
//! application is mostly keyed stateful rows, hover regions, gesture detectors
//! and text, nested several levels deep, and most updates dirty one corner of
//! it. This executable builds the shell of `Refractor/ui/src/screen/editor.rs`
//! out of framework widgets only, at the sizes of a real project:
//!
//! - the sidebar: a resizable panel holding the file tree, one keyed stateful
//!   `FileRow` per entry (opacity, hover region, gesture detector, container,
//!   row of chevron, icon and name), folders owning their children;
//! - the editor area: a stateful tab bar over a horizontal scrollable, the
//!   breadcrumb, the text pane (one stateful leaf, as the real `TextArea` is one
//!   element), overlays, and a resizable problems panel of diagnostic rows;
//! - the status bar.
//!
//! What it leaves out: the workspace provider and `ctx.select` (so no widget is
//! rebuilt because shared state moved) and the text area internals. Every
//! scenario therefore drives the dirty path by hand, the way input does:
//!
//! - `full dirty`: the root is marked, as a window resize or theme change does;
//! - `hover one row`: one leaf `FileRow` sets its own state;
//! - `toggle one folder`: a top-level folder, with its whole subtree, sets state;
//! - `switch tab`: the tab bar sets state.
//!
//! Run it with:
//!
//! ```text
//! cargo build -p aimer_laboratory --example refractor_layout_profile
//! ./agents/target/debug/examples/refractor_layout_profile
//! ```
//!
//! It is meant for the debug profile, like the other phase profiles. Arguments narrow a run
//! to a scenario and a tree size, `full dirty 537`, and `trace 15 0` prints the framework
//! calls behind every file row build of one whole-tree rebuild of a small tree. `create [part]`
//! times making and dropping each part of a file row (a bare box, a stateless or stateful
//! element, each widget of its body), outside any rebuild.

use std::cell::Cell;
use std::hint::black_box;
use std::rc::Rc;

use aimer_time::Instant;

use aimer::input::gesture::GestureEvent;
use aimer::input::gesture::gesture_detector::GestureDetector;
use aimer::input::mouse_region::MouseRegion;
use aimer::quiver::winit::dpi::PhysicalSize;
use aimer::style::LayoutSpacing;
use aimer::text::Text;
use aimer::{
    AnyElement, AnyWidget, BuildContext, Color, Column, Container, Dimension, Direction, Element, Expanded, Key,
    Opacity, Rebuildable, Resizable, Row, ScrollAxis, ScrollController, Scrollable, SizedBox, Stack, State,
    StateUpdater, StateView, StatefulElement, StatelessElement, Vec2d, Widget,
};
use aimer::{Drawable, EventElement, LayoutElement, VisitorElement};
use aimer_canvas::{FrameCanvas, InnerCanvas};
use aimer_widget::base::WindowHandle;

const ROUNDS: usize = 7;
const WARMUP_OPERATIONS: usize = 4;
const MEASURED_OPERATIONS: usize = 32;
const FRAME_WIDTH: f32 = 1_440.0;
const FRAME_HEIGHT: f32 = 900.0;
/// Rows of the file tree: a small project, a typical one, and a large monorepo.
const TREE_SIZES: [usize; 3] = [150, 600, 2_400];
const TABS: usize = 14;
/// Target size of the tree in the nesting sweep.
const DEPTH_SWEEP_ROWS: usize = 600;
const STATUS_ITEMS: usize = 12;

const BACKGROUND: Color = Color::Rgb(30, 31, 34);
const SIDEBAR: Color = Color::Rgb(37, 38, 42);
const BAR: Color = Color::Rgb(43, 45, 48);
const DIVIDER: Color = Color::Rgb(57, 59, 64);
const HOVER: Color = Color::Rgb(60, 63, 70);

/// Which row a scenario drives, so its updater can be found again.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tag {
    None,
    Leaf,
    Folder,
}

/// What the build functions leave behind for the scenarios to use.
#[derive(Default)]
struct Probes {
    leaf: Cell<Option<StateUpdater<FileRowState>>>,
    folder: Cell<Option<StateUpdater<FileRowState>>>,
    tabs: Cell<Option<StateUpdater<TabBarState>>>,
    file_builds: Cell<usize>,
    other_builds: Cell<usize>,
}

thread_local! {
    static PROBES: Probes = Probes::default();
}

thread_local! {
    /// While set, every file row build records the framework calls that led to it.
    static TRACE: std::cell::RefCell<Option<std::collections::BTreeMap<String, usize>>> =
        const { std::cell::RefCell::new(None) };
}

/// The framework functions on the stack of a build, innermost first, repeated ones folded.
fn trace_build(row: &FileRow) {
    TRACE.with(|trace| {
        let mut trace = trace.borrow_mut();
        let Some(counts) = trace.as_mut() else { return };
        const NAMES: [&str; 12] = [
            "try_new_with_identity",
            "adopt_state_from",
            "build_pending",
            "propagate_rebuild",
            "reconcile_carried_tree",
            "reconcile_carried_candidate_tree",
            "carry_child_state",
            "carry_stateful",
            "rebuild_replaced_subtree",
            "finish",
            "from_builder",
            "rebuild_if_dirty",
        ];
        let text = std::backtrace::Backtrace::force_capture().to_string();
        let mut chain: Vec<&str> = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            let Some((_, name)) = line.split_once(": ") else {
                continue;
            };
            for known in NAMES {
                if name.contains(known) && chain.last() != Some(&known) {
                    chain.push(known);
                }
            }
        }
        let key = format!(
            "depth {} {}: {}",
            row.depth,
            if row.is_dir { "dir " } else { "file" },
            chain.join(" < ")
        );
        *counts.entry(key).or_default() += 1;
    });
}

fn count_other_build() {
    PROBES.with(|probes| probes.other_builds.set(probes.other_builds.get() + 1));
}

/// A stateless widget built from a closure, counted when it builds.
struct Lazy {
    name: &'static str,
    build: Rc<dyn Fn() -> AnyWidget>,
}

fn lazy(name: &'static str, build: impl Fn() -> AnyWidget + 'static) -> Lazy {
    Lazy {
        name,
        build: Rc::new(build),
    }
}

impl Widget for Lazy {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let build = self.build;
        StatelessElement::from_builder(
            ctx,
            move |ctx| {
                count_other_build();
                build().into_element(ctx)
            },
            None,
            self.name,
        )
        .boxed()
    }
}

/// One entry of the file tree; a folder owns the rows below it.
#[derive(Clone)]
struct FileRow {
    name: Rc<str>,
    key: Rc<str>,
    is_dir: bool,
    depth: u32,
    tag: Tag,
    children: Rc<Vec<FileRow>>,
}

struct FileRowState {
    row: FileRow,
    hovered: bool,
    revision: u32,
}

impl Widget for FileRow {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let key = Key::from(self.key.to_string());
        StatefulElement::new_with_name::<Self, FileRowState>(self, ctx, "FileRow", Some(key))
            .0
            .boxed()
    }
}

/// The line of a file row: opacity, hover region, gesture detector, a container of a chevron
/// space, an icon space and the name.
fn row_line(
    depth: u32,
    name: String,
    background: Color,
    on_enter: impl Fn() + 'static,
    on_exit: impl Fn() + 'static,
) -> impl Widget {
    // The wrappers a file-tree row has in the editor: a drop zone and a drag target around the
    // row, and the opacity a dragged row is dimmed with. Both build their content from a closure
    // that runs again on every rebuild of the wrapper, so what it needs is shared.
    let (enter, exit) = (Rc::new(on_enter), Rc::new(on_exit));
    aimer::dnd::DropZone::new().child(move |_| {
        let (enter, exit, name) = (enter.clone(), exit.clone(), name.clone());
        aimer::dnd::DragTarget::<u32>::new().child(move |_| {
            let (enter, exit, name) = (enter.clone(), exit.clone(), name.clone());
            Opacity::new().opacity(1.0).child(
                MouseRegion::new()
                    .on_hover_enter(move || enter())
                    .on_hover_exit(move || exit())
                    .child(
                        GestureDetector::new().on_gesture(|_: GestureEvent| {}).child(
                            Container::new()
                                .color(background)
                                .padding(LayoutSpacing::new().left(depth * 12 + 6).right(8))
                                .child(Row::new().children([
                                    SizedBox::new().width(14.0).height(14.0).boxed(),
                                    SizedBox::new().width(16.0).height(16.0).boxed(),
                                    Expanded::new().child(Text::new(name)).boxed(),
                                ])),
                        ),
                    ),
            )
        })
    })
}

impl State<FileRow> for FileRowState {
    fn create(widget: FileRow) -> Self {
        Self {
            row: widget,
            hovered: false,
            revision: 0,
        }
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.row = new.row;
    }

    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        trace_build(&this.row);
        PROBES.with(|probes| {
            probes.file_builds.set(probes.file_builds.get() + 1);
            match this.row.tag {
                Tag::Leaf => probes.leaf.set(Some(this.updater())),
                Tag::Folder => probes.folder.set(Some(this.updater())),
                Tag::None => {}
            }
        });
        let row = this.row.clone();
        let background = if this.hovered { HOVER } else { Color::Transparent };
        let (enter, exit) = (this.clone(), this.clone());
        let line = row_line(
            row.depth,
            row.name.to_string(),
            background,
            move || enter.set_state(|state| state.hovered = true),
            move || exit.set_state(|state| state.hovered = false),
        );
        if row.is_dir {
            Column::new()
                .children([
                    line.boxed(),
                    Column::new()
                        .children(row.children.iter().cloned().map(Widget::boxed).collect::<Vec<_>>())
                        .boxed(),
                ])
                .boxed()
        } else {
            line.boxed()
        }
    }
}

/// The open files along the top of the editor, over a scrollable row of tabs.
#[derive(Clone)]
struct TabBar {
    names: Rc<Vec<Rc<str>>>,
}

struct TabBarState {
    names: Rc<Vec<Rc<str>>>,
    scroll: ScrollController,
    active: usize,
}

impl Widget for TabBar {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        StatefulElement::new_with_name::<Self, TabBarState>(self, ctx, "TabBar", None)
            .0
            .boxed()
    }
}

impl State<TabBar> for TabBarState {
    fn create(widget: TabBar) -> Self {
        Self {
            names: widget.names,
            scroll: ScrollController::new(),
            active: 0,
        }
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.names = new.names;
    }

    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        PROBES.with(|probes| probes.tabs.set(Some(this.updater())));
        let active = this.active;
        let tabs: Vec<AnyWidget> = this
            .names
            .iter()
            .enumerate()
            .map(|(index, name)| tab(Rc::clone(name), index == active).boxed())
            .collect();
        Column::new().children([
            SizedBox::new()
                .width(Dimension::Percent(100.0))
                .height(34.0)
                .box_child(
                    Container::new().color(BAR).child(
                        Scrollable::new()
                            .controller(this.scroll.clone())
                            .axis(ScrollAxis::Horizontal)
                            .horizontal_scroll_bar(None)
                            .child(Row::new().children(tabs)),
                    ),
                )
                .boxed(),
            rule().boxed(),
        ])
    }
}

fn rule() -> AnyWidget {
    Container::new()
        .color(DIVIDER)
        .box_child(SizedBox::new().width(Dimension::Percent(100.0)).height(1.0))
        .boxed()
}

fn tab(name: Rc<str>, active: bool) -> Lazy {
    lazy("Tab", move || {
        let background = if active { HOVER } else { BAR };
        MouseRegion::new()
            .on_hover_enter(|| {})
            .on_hover_exit(|| {})
            .child(
                GestureDetector::new().on_gesture(|_: GestureEvent| {}).child(
                    Container::new()
                        .color(background)
                        .padding(LayoutSpacing::new().left(12).right(6))
                        .child(
                            Row::new().children([
                                SizedBox::new().width(16.0).height(16.0).boxed(),
                                Text::new(name.to_string()).boxed(),
                                lazy("TabAction", || {
                                    MouseRegion::new()
                                        .on_hover_enter(|| {})
                                        .on_hover_exit(|| {})
                                        .child(SizedBox::new().width(13.0).height(13.0))
                                        .boxed()
                                })
                                .boxed(),
                            ]),
                        ),
                ),
            )
            .boxed()
    })
}

/// The text pane: one stateful element, as the real text area is.
#[derive(Clone)]
struct EditorPane;

struct EditorPaneState;

impl Widget for EditorPane {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        StatefulElement::new_with_name::<Self, EditorPaneState>(self, ctx, "EditorPane", None)
            .0
            .boxed()
    }
}

impl State<EditorPane> for EditorPaneState {
    fn create(_widget: EditorPane) -> Self {
        Self
    }

    fn adopt_config_from(&mut self, _new: Self) {}

    fn build(_this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        Container::new().color(BACKGROUND).box_child(
            SizedBox::new()
                .width(Dimension::Percent(100.0))
                .height(Dimension::Percent(100.0)),
        )
    }
}

/// Everything the shell is built from, shared by the root's builder.
struct Content {
    tree: Vec<FileRow>,
    tabs: Rc<Vec<Rc<str>>>,
    problems: usize,
    scroll: ScrollController,
    panel_scroll: ScrollController,
    rows: usize,
    /// How many levels of folders the tree really has.
    levels: u32,
}

struct Generator {
    next: usize,
    leaf_tagged: bool,
    /// How many folders deep the tree may nest.
    max_depth: u32,
}

impl Generator {
    /// Builds one level of `budget` rows at most: folders first, then files.
    ///
    /// The top level is wide (a project root and its crates), the levels below are ten entries of
    /// which three are folders, so the tree reaches `budget` rows by breadth first and by depth
    /// only as far as `max_depth` allows.
    fn level(&mut self, depth: u32, budget: usize) -> Vec<FileRow> {
        let (fan, dirs) = if depth == 0 {
            let fan = (budget / 40).clamp(12, 60).min(budget);
            (fan, if self.max_depth == 0 { 0 } else { fan.saturating_sub(6) })
        } else {
            let fan = 10.min(budget);
            (fan, if depth < self.max_depth { 3.min(fan / 2) } else { 0 })
        };
        // Each folder gets an equal share of what is left after this level's own entries, so a
        // level never spends more than its budget however deep it goes.
        let child_budget = budget.saturating_sub(fan) / dirs.max(1);
        let mut rows = Vec::new();
        for index in 0..fan {
            let id = self.next;
            self.next += 1;
            let is_dir = index < dirs;
            let children = if is_dir && child_budget > 0 {
                self.level(depth + 1, child_budget)
            } else {
                Vec::new()
            };
            let tag = if is_dir && depth == 0 && index == 0 {
                Tag::Folder
            } else if !is_dir && depth >= 2 && !self.leaf_tagged {
                self.leaf_tagged = true;
                Tag::Leaf
            } else {
                Tag::None
            };
            let name: Rc<str> = if is_dir {
                format!("module_{id}").into()
            } else {
                format!("source_file_{id}.rs").into()
            };
            rows.push(FileRow {
                key: format!("/workspace/{id}/{name}").into(),
                name,
                is_dir,
                depth,
                tag,
                children: Rc::new(children),
            });
        }
        rows
    }
}

fn levels(rows: &[FileRow]) -> u32 {
    rows.iter()
        .map(|row| {
            if row.children.is_empty() {
                0
            } else {
                1 + levels(&row.children)
            }
        })
        .max()
        .unwrap_or(0)
}

fn count_rows(rows: &[FileRow]) -> usize {
    rows.iter().map(|row| 1 + count_rows(&row.children)).sum()
}

fn content(target: usize, max_depth: u32) -> Rc<Content> {
    let mut generator = Generator {
        next: 0,
        leaf_tagged: false,
        max_depth,
    };
    let tree = generator.level(0, target);
    let found_levels = levels(&tree) + 1;
    let rows = count_rows(&tree);
    Rc::new(Content {
        tree,
        tabs: Rc::new((0..TABS).map(|i| Rc::from(format!("editor_{i}.rs"))).collect()),
        problems: (rows / 6).max(25),
        scroll: ScrollController::new(),
        panel_scroll: ScrollController::new(),
        rows,
        levels: found_levels,
    })
}

fn side_panel(content: &Content) -> Lazy {
    let tree = content.tree.clone();
    let scroll = content.scroll.clone();
    lazy("SidePanel", move || {
        Column::new()
            .children([
                Container::new()
                    .color(BAR)
                    .padding(LayoutSpacing::all(8))
                    .box_child(Row::new().children([
                        Expanded::new().child(Text::new("Files")).boxed(),
                        SizedBox::new().width(16.0).height(16.0).boxed(),
                        SizedBox::new().width(16.0).height(16.0).boxed(),
                    ]))
                    .boxed(),
                Expanded::new()
                    .child(
                        Scrollable::new()
                            .controller(scroll.clone())
                            .vertical_scroll_bar(None)
                            .horizontal_scroll_bar(None)
                            .child(Column::new().children(tree.iter().cloned().map(Widget::boxed).collect::<Vec<_>>())),
                    )
                    .boxed(),
            ])
            .boxed()
    })
}

fn breadcrumb() -> Lazy {
    lazy("Breadcrumb", || {
        Container::new()
            .padding(LayoutSpacing::all(6))
            .box_child(
                Row::new().children(
                    (0..6)
                        .flat_map(|i| {
                            [
                                Text::new(format!("segment_{i}")).boxed(),
                                SizedBox::new().width(10.0).height(10.0).boxed(),
                            ]
                        })
                        .collect::<Vec<_>>(),
                ),
            )
            .boxed()
    })
}

fn problems_panel(content: &Content) -> Lazy {
    let count = content.problems;
    let scroll = content.panel_scroll.clone();
    lazy("ProblemsPanel", move || {
        Scrollable::new()
            .controller(scroll.clone())
            .vertical_scroll_bar(None)
            .horizontal_scroll_bar(None)
            .child(Column::new().children((0..count).map(|i| {
                lazy("ProblemRow", move || {
                    Container::new()
                        .padding(LayoutSpacing::new().left(12).right(12).top(3).bottom(3))
                        .box_child(
                            Row::new().children([
                                SizedBox::new().width(16.0).height(16.0).boxed(),
                                Expanded::new()
                                    .child(Text::new(format!("unused variable `value_{i}` in this scope")))
                                    .boxed(),
                                Text::new(format!("src/module_{i}.rs:{}", i + 3)).boxed(),
                            ]),
                        )
                        .boxed()
                })
                .boxed()
            })))
            .boxed()
    })
}

fn status_bar() -> Lazy {
    lazy("StatusBar", || {
        Container::new()
            .color(BAR)
            .padding(LayoutSpacing::new().left(10).right(10).top(4).bottom(4))
            .box_child(Row::new().children((0..STATUS_ITEMS).map(|i| {
                lazy("StatusItem", move || {
                    Container::new()
                        .padding(LayoutSpacing::new().left(6).right(6))
                        .box_child(Row::new().children([
                            SizedBox::new().width(12.0).height(12.0).boxed(),
                            Text::new(format!("status {i}")).boxed(),
                        ]))
                        .boxed()
                })
                .boxed()
            })))
            .boxed()
    })
}

fn editor_area(content: &Content) -> AnyWidget {
    Column::new()
        .children([
            TabBar {
                names: Rc::clone(&content.tabs),
            }
            .boxed(),
            breadcrumb().boxed(),
            Expanded::new()
                .child(
                    Stack::new()
                        .add_child(EditorPane)
                        .add_child(
                            SizedBox::new()
                                .width(Dimension::Percent(100.0))
                                .height(Dimension::Percent(100.0)),
                        )
                        .add_child(
                            SizedBox::new()
                                .width(Dimension::Percent(100.0))
                                .height(Dimension::Percent(100.0)),
                        ),
                )
                .boxed(),
            Container::new()
                .color(BACKGROUND)
                .child(
                    Resizable::new()
                        .height(220.0)
                        .width(f32::MAX)
                        .min_height(120.0)
                        .max_height(600.0)
                        .handle_thickness(10.0)
                        .handle_outset(4.0)
                        .direction(Direction::TOP)
                        .child(problems_panel(content)),
                )
                .boxed(),
        ])
        .boxed()
}

/// The shell of the editor screen: sidebar, edge, editor area, status bar.
fn shell(content: &Content) -> AnyWidget {
    Container::new()
        .color(BACKGROUND)
        .child(
            Column::new().children([
                Expanded::new()
                    .child(
                        Row::new().children([
                            Container::new()
                                .color(SIDEBAR)
                                .child(
                                    Resizable::new()
                                        .width(250.0)
                                        .height(f32::MAX)
                                        .min_width(160.0)
                                        .max_width(560.0)
                                        .handle_thickness(14.0)
                                        .handle_outset(6.0)
                                        .direction(Direction::RIGHT)
                                        .child(side_panel(content)),
                                )
                                .boxed(),
                            Container::new()
                                .color(DIVIDER)
                                .box_child(SizedBox::new().width(1.0).height(Dimension::Percent(100.0)))
                                .boxed(),
                            Expanded::new()
                                .child(SizedBox::new().height(Dimension::Percent(100.0)).box_child(lazy(
                                    "EditorArea",
                                    {
                                        let tabs = Rc::clone(&content.tabs);
                                        let problems = content.problems;
                                        let panel_scroll = content.panel_scroll.clone();
                                        move || {
                                            editor_area(&Content {
                                                tree: Vec::new(),
                                                tabs: Rc::clone(&tabs),
                                                problems,
                                                scroll: ScrollController::new(),
                                                panel_scroll: panel_scroll.clone(),
                                                rows: 0,
                                                levels: 0,
                                            })
                                        }
                                    },
                                )))
                                .boxed(),
                        ]),
                    )
                    .boxed(),
                GestureDetector::new()
                    .on_gesture(|_: GestureEvent| {})
                    .child(status_bar())
                    .boxed(),
            ]),
        )
        .boxed()
}

fn context(runtime: &tokio::runtime::Runtime) -> BuildContext<'static> {
    let inner = Box::leak(Box::new(InnerCanvas::new()));
    let mut context = BuildContext::new(
        FrameCanvas::new(inner),
        aimer::ResolvedSize {
            width: FRAME_WIDTH,
            height: FRAME_HEIGHT,
        },
        1.0,
        Vec2d::default(),
        Vec2d::default(),
        WindowHandle::headless(PhysicalSize::new(FRAME_WIDTH as u32, FRAME_HEIGHT as u32), 1.0),
        runtime.handle().clone(),
    );
    context.box_constraint.max_width = FRAME_WIDTH;
    context.box_constraint.max_height = FRAME_HEIGHT;
    context
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("refractor layout profile runtime")
}

/// Command line: `[scenario] [rows]`. A scenario is a substring of its label, `rows` the number of
/// rows of a tree. Either narrows the run so a profiler sees one thing; with none, everything runs.
fn selected(label: &str, rows: usize) -> bool {
    let mut arguments = std::env::args().skip(1);
    let scenario = arguments.next();
    let size = arguments.next().and_then(|size| size.parse::<usize>().ok());
    scenario.is_none_or(|scenario| scenario == "all" || label.contains(&scenario))
        && size.is_none_or(|size| size == rows)
}

fn percentile(sorted: &[f64], fraction: f64) -> f64 {
    let index = ((sorted.len() - 1) as f64 * fraction).round() as usize;
    sorted[index]
}

/// A stateful root, whose rebuild runs inside the keyed-state scope the framework opens for
/// every stateful rebuild, as most real trees have somewhere above their keyed elements.
#[derive(Clone)]
struct StatefulShell {
    content: Rc<Content>,
}

struct StatefulShellState {
    content: Rc<Content>,
}

impl Widget for StatefulShell {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        StatefulElement::new_with_name::<Self, StatefulShellState>(self, ctx, "StatefulShell", None)
            .0
            .boxed()
    }
}

impl State<StatefulShell> for StatefulShellState {
    fn create(widget: StatefulShell) -> Self {
        Self {
            content: widget.content,
        }
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.content = new.content;
    }

    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        shell(&this.content)
    }
}

/// What the tree hangs from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Root {
    Stateless,
    Stateful,
}

/// How many times a scenario repeats: rounds, warm-up operations, measured operations.
#[derive(Clone, Copy)]
struct Effort(usize, usize, usize);

impl Effort {
    /// Scoped updates, which cost about a millisecond.
    const LIGHT: Self = Self(ROUNDS, WARMUP_OPERATIONS, MEASURED_OPERATIONS);
    /// A rebuild of the whole tree, which costs a fraction of a second on a large one.
    const HEAVY: Self = Self(5, 2, 8);
}

/// Runs one scenario: `trigger` dirties the tree, then the root rebuilds.
fn measure(
    label: &str,
    effort: Effort,
    root_kind: Root,
    content: &Rc<Content>,
    runtime: &tokio::runtime::Runtime,
    trigger: impl Fn(&AnyElement),
) {
    if !selected(label, content.rows) {
        return;
    }
    let Effort(rounds, warmup, operations) = effort;
    let mut samples = Vec::new();
    let (mut file_builds, mut other_builds) = (0, 0);
    let (mut visits, mut descents) = (0, 0);
    for _ in 0..rounds {
        let context = context(runtime);
        let shared = Rc::clone(content);
        let root = match root_kind {
            Root::Stateless => StatelessElement::from_builder(
                &context,
                move |context| shell(&shared).into_element(context),
                None,
                "RefractorShell",
            )
            .boxed(),
            Root::Stateful => StatefulShell { content: shared }.to_element(&context),
        };
        root.rebuild_if_dirty(&context);
        for _ in 0..warmup {
            trigger(&root);
            root.rebuild_if_dirty(&context);
        }
        let (files_before, others_before) = PROBES.with(|probes| (probes.file_builds.get(), probes.other_builds.get()));
        let (visits_before, descents_before) = (
            aimer_widget::rebuild_visit_count(),
            aimer_widget::rebuild_descent_count(),
        );
        let start = Instant::now();
        for _ in 0..operations {
            trigger(&root);
            root.rebuild_if_dirty(&context);
        }
        samples.push(start.elapsed().as_secs_f64() * 1e6 / operations as f64);
        visits = (aimer_widget::rebuild_visit_count() - visits_before) / operations as u64;
        descents = (aimer_widget::rebuild_descent_count() - descents_before) / operations as u64;
        PROBES.with(|probes| {
            file_builds = (probes.file_builds.get() - files_before) / operations;
            other_builds = (probes.other_builds.get() - others_before) / operations;
        });
        black_box(&root);
    }
    samples.sort_by(f64::total_cmp);
    println!(
        "{:>5} rows, {} deep  {label:<20} p50 {:>10.2} us  p95 {:>10.2} us   builds/op: {file_builds} file rows, {other_builds} other; boundaries/op: {visits} entered, {descents} descended",
        content.rows,
        content.levels,
        percentile(&samples, 0.50),
        percentile(&samples, 0.95),
    );
}

/// `trace`: one full rebuild of a small tree, with the call chain of every file row build.
fn trace_full_dirty(runtime: &tokio::runtime::Runtime, target: usize, max_depth: u32) {
    let content = content(target, max_depth);
    let context = context(runtime);
    let shared = Rc::clone(&content);
    let root = StatelessElement::from_builder(
        &context,
        move |context| shell(&shared).into_element(context),
        None,
        "RefractorShell",
    )
    .boxed();
    root.rebuild_if_dirty(&context);
    root.mark_needs_rebuild();
    TRACE.with(|trace| *trace.borrow_mut() = Some(Default::default()));
    root.rebuild_if_dirty(&context);
    let counts = TRACE.with(|trace| trace.borrow_mut().take()).expect("trace was set");
    println!(
        "{} rows, {} levels, {} file row builds",
        content.rows,
        content.levels,
        counts.values().sum::<usize>()
    );
    for (chain, count) in counts {
        println!("{count:>6}  {chain}");
    }
}

/// A stateful widget that builds one box and keeps nothing: what a stateful element costs to make.
#[derive(Clone)]
struct TrivialStateful;

struct TrivialState;

impl Widget for TrivialStateful {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        StatefulElement::new_with_name::<Self, TrivialState>(self, ctx, "TrivialStateful", None)
            .0
            .boxed()
    }
}

impl State<TrivialStateful> for TrivialState {
    fn create(_widget: TrivialStateful) -> Self {
        Self
    }

    fn adopt_config_from(&mut self, _new: Self) {}

    fn build(_this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        SizedBox::new().width(14.0).height(14.0)
    }
}

/// An element that is only its size, to see what moving a large element costs.
struct Fat<const BYTES: usize> {
    bytes: [u8; BYTES],
}

impl<const BYTES: usize> VisitorElement for Fat<BYTES> {}

impl<const BYTES: usize> Element for Fat<BYTES> {
    fn name(&self) -> &'static str {
        "Fat"
    }
}

impl<const BYTES: usize> Drawable for Fat<BYTES> {
    fn update(&self, _ctx: &BuildContext) {}
}

impl<const BYTES: usize> EventElement for Fat<BYTES> {}
impl<const BYTES: usize> LayoutElement for Fat<BYTES> {}
impl<const BYTES: usize> Rebuildable for Fat<BYTES> {}

/// `create`: what each part of making a file row costs, one element tree made and dropped at a
/// time, outside any rebuild.
fn creation_costs(runtime: &tokio::runtime::Runtime) {
    const ITERATIONS: usize = 2_000;
    let context = context(runtime);
    let row = FileRow {
        name: "source_file_42.rs".into(),
        key: "/workspace/42/source_file_42.rs".into(),
        is_dir: false,
        depth: 3,
        tag: Tag::None,
        children: Rc::new(Vec::new()),
    };
    // `create <part> <times>`: only the variants whose label has `part`, `times` as many
    // iterations, so a profiler has something to look at.
    let part = std::env::args().nth(2).unwrap_or_default();
    let scale = std::env::args()
        .nth(3)
        .and_then(|n| n.parse::<usize>().ok())
        .unwrap_or(1);
    let iterations = ITERATIONS * scale;
    let measure = |label: &str, make: &dyn Fn()| {
        if !label.contains(&part) {
            return;
        }
        for _ in 0..iterations / 4 {
            make();
        }
        let mut samples = Vec::new();
        for _ in 0..7 {
            let start = Instant::now();
            for _ in 0..iterations {
                make();
            }
            samples.push(start.elapsed().as_secs_f64() * 1e9 / iterations as f64);
        }
        samples.sort_by(f64::total_cmp);
        println!("{label:<48} {:>9.0} ns", samples[samples.len() / 2]);
    };
    println!("made and dropped, p50 of 7 rounds of {ITERATIONS}:");
    fn fat<const BYTES: usize>() -> AnyElement {
        Fat::<BYTES> {
            bytes: black_box([7u8; BYTES]),
        }
        .boxed()
    }
    measure("element of 16 bytes boxed", &|| {
        black_box(fat::<16>());
    });
    measure("element of 128 bytes boxed", &|| {
        black_box(fat::<128>());
    });
    measure("element of 256 bytes boxed", &|| {
        black_box(fat::<256>());
    });
    measure("element of 512 bytes boxed", &|| {
        black_box(fat::<512>());
    });
    measure("element of 1024 bytes boxed", &|| {
        black_box(fat::<1024>());
    });
    measure("a bare SizedBox", &|| {
        black_box(SizedBox::new().width(14.0).height(14.0).to_element(&context));
    });
    measure("a Text", &|| {
        black_box(Text::new("source_file_42.rs").to_element(&context));
    });
    // The widgets of a file row body, each around one SizedBox: its cost over the SizedBox
    // alone is what the widget itself costs to make.
    let leaf = || SizedBox::new().width(14.0).height(14.0);
    measure("widget: Opacity > SizedBox", &|| {
        black_box(Opacity::new().opacity(1.0).child(leaf()).to_element(&context));
    });
    measure("widget: MouseRegion > SizedBox", &|| {
        black_box(
            MouseRegion::new()
                .on_hover_enter(|| {})
                .on_hover_exit(|| {})
                .child(leaf())
                .to_element(&context),
        );
    });
    measure("widget: GestureDetector > SizedBox", &|| {
        black_box(
            GestureDetector::new()
                .on_gesture(|_: GestureEvent| {})
                .child(leaf())
                .to_element(&context),
        );
    });
    measure("widget: Container(color, padding) > SizedBox", &|| {
        black_box(
            Container::new()
                .color(HOVER)
                .padding(LayoutSpacing::new().left(30).right(8))
                .child(leaf())
                .to_element(&context),
        );
    });
    measure("widget: Row of 3 SizedBox", &|| {
        black_box(
            Row::new()
                .children([leaf().boxed(), leaf().boxed(), leaf().boxed()])
                .to_element(&context),
        );
    });
    measure("widget: Expanded > Text", &|| {
        black_box(
            Expanded::new()
                .child(Text::new("source_file_42.rs"))
                .to_element(&context),
        );
    });
    measure("a stateless element building a SizedBox", &|| {
        black_box(lazy("Trivial", || SizedBox::new().width(14.0).height(14.0).boxed()).to_element(&context));
    });
    measure("a stateful element building a SizedBox", &|| {
        black_box(TrivialStateful.to_element(&context));
    });
    measure("the body of a file row (9 widgets), no state", &|| {
        black_box(row_line(3, "source_file_42.rs".to_string(), HOVER, || {}, || {}).to_element(&context));
    });
    measure("a whole file row (keyed stateful + that body)", &|| {
        black_box(row.clone().to_element(&context));
    });
}

/// `frames [rows] [passes]`: the frames a hover glide over the file tree costs, in the headless app.
///
/// The pointer moves down the sidebar a few pixels at a time, `passes` times; each move is
/// one event and one frame. Rows set their own state as the pointer enters and leaves them, as
/// they do in the editor, so each frame has one or two rows rebuilt and repainted.
fn hover_frames(target: usize, passes: usize) {
    use aimer::quiver::winit::dpi::{PhysicalPosition, PhysicalSize};
    use aimer::quiver::winit::event::{DeviceId, WindowEvent};
    use aimer::quiver::{AimerApp, HeadlessOptions};

    let content = content(target, 4);
    let mut app = AimerApp::start_headless_with(
        shell(&content),
        HeadlessOptions {
            size: PhysicalSize::new(1100, 720),
            scale_factor: 1.0,
        },
    );
    for _ in 0..6 {
        app.render_frame();
    }
    let device_id = DeviceId::dummy();
    let mut frames = Vec::new();
    let mut events = Vec::new();
    aimer::quiver::frame_stats::reset_frame_content_stats();
    aimer::quiver::frame_stats::reset_frame_breakdown();
    // Which subtrees a frame walks and why they could not be left alone.
    aimer_widget::set_clean_skip_blocker_probe(true);
    aimer_widget::reset_clean_subtree_skip_stats();
    // `VERIFY=1`: walk what would be left alone and report any difference as a violation.
    let verify = std::env::var_os("VERIFY").is_some();
    aimer_widget::set_clean_skip_verify(verify);
    for _ in 0..passes {
        let mut y = 60.0;
        while y < 700.0 {
            let start = Instant::now();
            app.send_window_event(WindowEvent::CursorMoved {
                device_id,
                position: PhysicalPosition::new(120.0, y),
            });
            events.push(start.elapsed().as_secs_f64() * 1e6);
            let start = Instant::now();
            app.render_frame();
            frames.push(start.elapsed().as_secs_f64() * 1e6);
            y += 6.0;
        }
    }
    let report = |label: &str, mut values: Vec<f64>| {
        values.sort_by(f64::total_cmp);
        println!(
            "{label:<8} p50 {:>9.1} us   p95 {:>9.1} us   ({} samples)",
            values[values.len() / 2],
            values[(values.len() * 95 / 100).min(values.len() - 1)],
            values.len()
        );
    };
    println!("{} rows, hover glide, headless 1100x720", content.rows);
    let frames_taken = frames.len();
    report("event", events);
    report("frame", frames);
    let steps = frames_taken as f64;
    if verify {
        let violations = aimer_widget::clean_skip_violations();
        println!(
            "verify: {} violations over {:.1} verified skips per frame",
            violations.len(),
            aimer_widget::clean_subtree_skip_stats().verified as f64 / frames_taken as f64
        );
        for violation in violations.iter().take(8) {
            println!("  {violation:?}");
        }
    }
    let skip = aimer_widget::clean_subtree_skip_stats();
    println!(
        "clean skip per frame: visits {:.0}  skips {:.1}  records {:.1}  tree queries {:.1}",
        skip.visits as f64 / steps,
        skip.skips as f64 / steps,
        skip.records as f64 / steps,
        skip.tree_queries as f64 / steps
    );
    for (name, count) in aimer_widget::clean_skip_blockers().into_iter().take(14) {
        println!("  per frame {:>8.1}  {name}", count as f64 / steps);
    }
    let content = aimer::quiver::frame_stats::frame_content_stats();
    println!(
        "per frame: draw-commands {:.1}  drawn-nodes {:.1}  retained-layers {:.1}  text-commands {:.1}",
        content.average_draw_commands(),
        content.average_drawn_nodes(),
        content.average_retained_layers(),
        content.average_text_commands(),
    );
}

/// `layout [rows] [frames]`: whole headless frames after a scoped update, with
/// the layout-cache hits, misses and stores each frame pays.
///
/// A scoped update replaces one corner of the tree. Measurements outside the
/// path from the root to that corner still describe their elements, so the
/// misses here are the cost a layout invalidation that names its element can
/// remove.
/// A pointer move to `x` at the height of the sidebar's middle.
fn cursor_to(x: f64) -> aimer::quiver::winit::event::WindowEvent {
    use aimer::quiver::winit::dpi::PhysicalPosition;
    use aimer::quiver::winit::event::{DeviceId, WindowEvent};
    WindowEvent::CursorMoved {
        device_id: DeviceId::dummy(),
        position: PhysicalPosition::new(x, 300.0),
    }
}

fn layout_frames(target: usize, frames: usize) {
    use aimer::quiver::winit::dpi::PhysicalSize;
    use aimer::quiver::winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};
    use aimer::quiver::{AimerApp, HeadlessOptions};
    use aimer::widget::layout_cache::probe;

    let content = content(target, 4);
    let mut app = AimerApp::start_headless_with(
        shell(&content),
        HeadlessOptions {
            size: PhysicalSize::new(1100, 720),
            scale_factor: 1.0,
        },
    );
    for _ in 0..6 {
        app.render_frame();
    }
    println!(
        "{} rows, {} deep, headless 1100x720, {frames} frames per scenario",
        content.rows, content.levels
    );
    let drag_step = std::cell::Cell::new(0_u32);
    // Window events a scenario asks for, sent before its frame.
    let events = std::cell::RefCell::new(Vec::new());
    let scroll_step = std::cell::Cell::new(0_u32);
    let scenarios: [(&str, &dyn Fn()); 6] = [
        ("idle", &|| {}),
        ("hover one row", &|| {
            PROBES
                .with(|probes| probes.leaf.get())
                .expect("a leaf row was built")
                .set_state(|state| state.hovered = !state.hovered);
        }),
        ("toggle one folder", &|| {
            PROBES
                .with(|probes| probes.folder.get())
                .expect("a folder row was built")
                .set_state(|state| state.revision = state.revision.wrapping_add(1));
        }),
        ("switch tab", &|| {
            PROBES
                .with(|probes| probes.tabs.get())
                .expect("the tab bar was built")
                .set_state(|state| state.active = (state.active + 1) % TABS);
        }),
        // One step of a drag on the sidebar's edge, alternating between two widths. The press
        // lands on the outer half of the grab band, past the panel's own rows.
        ("drag sidebar", &|| {
            let step = drag_step.get();
            let mut events = events.borrow_mut();
            drag_step.set(step + 1);
            match step {
                // Hover the edge for a frame, then press it, as a hand does.
                0 => events.push(cursor_to(253.0)),
                1 => events.push(WindowEvent::MouseInput {
                    device_id: DeviceId::dummy(),
                    state: ElementState::Pressed,
                    button: MouseButton::Left,
                }),
                _ => events.push(cursor_to(if step % 2 == 0 { 273.0 } else { 253.0 })),
            }
        }),
        // Wheel the sidebar's rows after the drag, which is where rows left out of view by a
        // layout change are caught up as they come back.
        ("scroll sidebar", &|| {
            use aimer::quiver::winit::dpi::PhysicalPosition;
            use aimer::quiver::winit::event::{MouseScrollDelta, TouchPhase};
            let step = scroll_step.get();
            let mut events = events.borrow_mut();
            scroll_step.set(step + 1);
            if step == 0 {
                events.push(WindowEvent::MouseInput {
                    device_id: DeviceId::dummy(),
                    state: ElementState::Released,
                    button: MouseButton::Left,
                });
                events.push(cursor_to(120.0));
            }
            let down = (step / 60) % 2 == 0;
            events.push(WindowEvent::MouseWheel {
                device_id: DeviceId::dummy(),
                delta: MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, if down { -40.0 } else { 40.0 })),
                phase: TouchPhase::Moved,
            });
        }),
    ];
    for (label, trigger) in scenarios {
        if std::env::args()
            .nth(4)
            .is_some_and(|only| !label.contains(only.as_str()))
        {
            continue;
        }
        for _ in 0..4 {
            trigger();
            for event in events.borrow_mut().drain(..) {
                app.send_window_event(event);
            }
            app.render_frame();
        }
        let _ = probe::take();
        let mut samples = Vec::with_capacity(frames);
        for _ in 0..frames {
            trigger();
            // Input is part of the frame it changes: the drag step marks layout.
            let start = Instant::now();
            for event in events.borrow_mut().drain(..) {
                app.send_window_event(event);
            }
            app.render_frame();
            samples.push(start.elapsed().as_secs_f64() * 1e6);
        }
        let (hits, misses, sets) = probe::take();
        samples.sort_by(f64::total_cmp);
        let per = frames as f64;
        println!(
            "{label:<18} frame p50 {:>9.1} us  p95 {:>9.1} us  max {:>9.1} us   cache/frame: hits {:>8.1}  misses {:>8.1}  stores {:>8.1}",
            percentile(&samples, 0.50),
            percentile(&samples, 0.95),
            samples.last().copied().unwrap_or(0.0),
            hits as f64 / per,
            misses as f64 / per,
            sets as f64 / per,
        );
    }
}

fn main() {
    let runtime = runtime();
    let _guard = runtime.enter();
    if std::env::args().nth(1).as_deref() == Some("layout") {
        let target = std::env::args().nth(2).and_then(|n| n.parse().ok()).unwrap_or(600);
        let frames = std::env::args().nth(3).and_then(|n| n.parse().ok()).unwrap_or(60);
        layout_frames(target, frames);
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("frames") {
        let target = std::env::args().nth(2).and_then(|n| n.parse().ok()).unwrap_or(200);
        let passes = std::env::args().nth(3).and_then(|n| n.parse().ok()).unwrap_or(3);
        hover_frames(target, passes);
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("create") {
        creation_costs(&runtime);
        return;
    }
    if let Some(arguments) = std::env::args().nth(1).filter(|argument| argument == "trace") {
        let target = std::env::args().nth(2).and_then(|n| n.parse().ok()).unwrap_or(30);
        let depth = std::env::args().nth(3).and_then(|n| n.parse().ok()).unwrap_or(1);
        let _ = arguments;
        trace_full_dirty(&runtime, target, depth);
        return;
    }
    println!("refractor layout profile (debug, {ROUNDS} rounds, {MEASURED_OPERATIONS} measured operations)");
    for target in TREE_SIZES {
        let content = content(target, 4);
        measure(
            "full dirty",
            Effort::HEAVY,
            Root::Stateless,
            &content,
            &runtime,
            |root| root.mark_needs_rebuild(),
        );
        measure(
            "full dirty, stateful root",
            Effort::HEAVY,
            Root::Stateful,
            &content,
            &runtime,
            |root| root.mark_needs_rebuild(),
        );
        measure(
            "hover one row",
            Effort::LIGHT,
            Root::Stateless,
            &content,
            &runtime,
            |_| {
                PROBES
                    .with(|probes| probes.leaf.get())
                    .expect("a leaf row was built")
                    .set_state(|state| state.revision = state.revision.wrapping_add(1));
            },
        );
        measure(
            "toggle one folder",
            Effort::LIGHT,
            Root::Stateless,
            &content,
            &runtime,
            |_| {
                PROBES
                    .with(|probes| probes.folder.get())
                    .expect("a folder row was built")
                    .set_state(|state| state.revision = state.revision.wrapping_add(1));
            },
        );
        measure("switch tab", Effort::LIGHT, Root::Stateless, &content, &runtime, |_| {
            PROBES
                .with(|probes| probes.tabs.get())
                .expect("the tab bar was built")
                .set_state(|state| state.active = (state.active + 1) % TABS);
        });
        println!();
    }

    // The same project, nested deeper: how a full rebuild grows with the folders a row sits in.
    // Only on a run that selects nothing, or asks for it, so a profiler sees one scenario.
    let first = std::env::args().nth(1);
    if first
        .as_deref()
        .is_some_and(|argument| argument != "sweep" && argument != "all")
    {
        return;
    }
    println!("nesting sweep, {} target rows", DEPTH_SWEEP_ROWS);
    for max_depth in 0..=5 {
        let content = content(DEPTH_SWEEP_ROWS, max_depth);
        measure(
            "full dirty",
            Effort::HEAVY,
            Root::Stateless,
            &content,
            &runtime,
            |root| root.mark_needs_rebuild(),
        );
    }
}

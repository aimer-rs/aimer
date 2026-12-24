//! A rebuild skips the keyed pass of its state carry only when the tree it built holds no keyed
//! stateful element, and must never skip it when it does.
//!
//! The decision is made from a count of the keyed elements a build created, so these tests pin
//! down what the count covers (a keyed element is made by two constructors) and what a skipped
//! pass must still hand over.

use std::collections::HashMap;

use super::*;
use crate::BuildContextRetain;
use crate::{AnyWidget, Key};

fn dummy_async_handle() -> tokio::runtime::Handle {
    use std::sync::OnceLock;

    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    let runtime = RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a current-thread runtime can always be built")
    });
    let _guard = runtime.enter();
    tokio::runtime::Handle::current()
}

fn dummy_build_context() -> BuildContext<'static> {
    let canvas = {
        let inner = Box::leak(Box::new(aimer_canvas::InnerCanvas::new()));
        aimer_canvas::FrameCanvas::new(inner)
    };
    BuildContext::new(
        canvas,
        Default::default(),
        1.0,
        Default::default(),
        Default::default(),
        WindowHandle::headless(Default::default(), 1.0),
        dummy_async_handle(),
    )
}

/// What the nodes of one test share: how to reach each node's state, and what each build saw.
#[derive(Default)]
struct Shared {
    updaters: RefCell<HashMap<&'static str, StateUpdater<NodeState>>>,
    /// `(node, value)` of every build, in order.
    builds: RefCell<Vec<(&'static str, u32)>>,
}

impl Shared {
    fn set(&self, node: &'static str, value: u32) {
        self.updaters.borrow()[node].set_state(move |state| state.value = value);
    }

    /// The value the last build of `node` saw.
    fn last_build(&self, node: &'static str) -> Option<u32> {
        self.builds
            .borrow()
            .iter()
            .rev()
            .find(|(name, _)| *name == node)
            .map(|(_, value)| *value)
    }

    fn builds_of(&self, node: &'static str) -> usize {
        self.builds.borrow().iter().filter(|(name, _)| *name == node).count()
    }
}

/// A stateful widget with one number of state, which builds what `child` makes.
#[derive(Clone)]
struct Node {
    name: &'static str,
    key: Option<&'static str>,
    /// When set, the child is a part the node keeps between builds.
    retain: Option<&'static str>,
    child: Rc<dyn Fn() -> AnyWidget>,
    shared: Rc<Shared>,
}

struct NodeState {
    value: u32,
    node: Node,
}

struct Leaf;

impl Widget for Leaf {
    fn to_element(self, _ctx: &BuildContext) -> AnyElement {
        struct LeafElement;
        impl VisitorElement for LeafElement {}
        impl Element for LeafElement {
            fn name(&self) -> &'static str {
                "KeyedPassLeaf"
            }
        }
        impl Drawable for LeafElement {
            fn update(&self, _ctx: &BuildContext) {}
        }
        impl LayoutElement for LeafElement {}
        impl EventElement for LeafElement {}
        impl Rebuildable for LeafElement {}
        LeafElement.boxed()
    }
}

impl Node {
    fn new(name: &'static str, shared: &Rc<Shared>, child: impl Fn() -> AnyWidget + 'static) -> Self {
        Self {
            name,
            key: None,
            retain: None,
            child: Rc::new(child),
            shared: shared.clone(),
        }
    }

    fn keyed(mut self) -> Self {
        self.key = Some(self.name);
        self
    }

    fn retaining(mut self, part: &'static str) -> Self {
        self.retain = Some(part);
        self
    }

    fn key(&self) -> Option<Key> {
        self.key.map(|key| Key::Value(key.to_string()))
    }
}

impl Widget for Node {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let (name, key) = (self.name, self.key());
        StatefulElement::from_widget::<Self, NodeState>(self, ctx, name, key)
    }
}

impl State<Node> for NodeState {
    fn create(node: Node) -> Self {
        Self { value: 0, node }
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.node = new.node;
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        let node = this.node.clone();
        node.shared.updaters.borrow_mut().insert(node.name, this.updater());
        node.shared.builds.borrow_mut().push((node.name, this.value));
        match node.retain {
            Some(part) => {
                let make = node.child.clone();
                ctx.retain(part, move || make()).boxed()
            }
            None => (node.child)(),
        }
    }
}

fn leaf() -> AnyWidget {
    Leaf.boxed()
}

/// `outer -> middle -> keyed -> inner`, the shape of a sidebar section: the keyed element is
/// reached through unkeyed stateful ones, whose first build waits for the carry.
fn chain(shared: &Rc<Shared>) -> Node {
    let inner = Node::new("inner", shared, leaf);
    let keyed = {
        let inner = inner.clone();
        Node::new("keyed", shared, move || inner.clone().boxed()).keyed()
    };
    let middle = {
        let keyed = keyed.clone();
        Node::new("middle", shared, move || keyed.clone().boxed())
    };
    Node::new("outer", shared, move || middle.clone().boxed())
}

fn rebuild(root: &AnyElement, shared: &Shared, node: &'static str, ctx: &BuildContext) {
    shared.updaters.borrow()[node].set_state(|_| {});
    root.rebuild_if_dirty(ctx);
}

// ─── What the count covers ─────────────────────────────────────────────────

#[test]
fn an_unkeyed_element_is_not_counted() {
    let ctx = dummy_build_context();
    let shared = Rc::new(Shared::default());
    let watch = KeyedWatch::start();

    let _element = Node::new("plain", &shared, leaf).to_element(&ctx);

    assert!(watch.made_none());
}

#[test]
fn a_keyed_element_is_counted() {
    let ctx = dummy_build_context();
    let shared = Rc::new(Shared::default());
    let watch = KeyedWatch::start();

    let _element = Node::new("keyed", &shared, leaf).keyed().to_element(&ctx);

    assert!(!watch.made_none());
}

/// A keyed element made while a live one of the same key is registered reuses the live state
/// instead of creating its own, through a second constructor. It is the element a carry has to
/// hand state to, so it must be counted too.
#[test]
fn a_keyed_element_that_reuses_a_live_state_is_counted() {
    let ctx = dummy_build_context();
    let shared = Rc::new(Shared::default());
    let node = Node::new("keyed", &shared, leaf).keyed();
    let (live, live_updater) =
        StatefulElement::new_with_name::<Node, NodeState>(node.clone(), &ctx, "keyed", node.key());
    live_updater.set_state(|state| state.value = 9);
    live.rebuild_if_dirty(&ctx);

    let scope = KeyedStateScope::enter();
    register_keyed_state(&live);
    shared.builds.borrow_mut().clear();
    let watch = KeyedWatch::start();
    let _replacement = node.clone().to_element(&ctx);

    assert_eq!(
        shared.last_build("keyed"),
        Some(9),
        "the replacement was built from the live state, which is the path under test"
    );
    assert!(!watch.made_none());
    drop(scope);
}

// ─── What a skipped pass must still hand over ──────────────────────────────

/// The keyed element below unkeyed ones that have not built yet when the rebuild's own carry
/// begins: nothing keyed exists in the new tree at that moment, and one appears while the
/// unkeyed elements adopt their state. State below it must still arrive.
#[test]
fn state_below_a_keyed_element_built_during_the_carry_survives_a_rebuild() {
    let ctx = dummy_build_context();
    let shared = Rc::new(Shared::default());
    let root = chain(&shared).to_element(&ctx);
    shared.set("inner", 7);
    root.rebuild_if_dirty(&ctx);
    assert_eq!(shared.last_build("inner"), Some(7));

    rebuild(&root, &shared, "outer", &ctx);

    assert_eq!(
        shared.last_build("inner"),
        Some(7),
        "the state below the keyed element was lost"
    );
}

/// The same, one level further up: the rebuilt element is not the root.
#[test]
fn state_below_a_keyed_element_survives_a_rebuild_of_the_middle() {
    let ctx = dummy_build_context();
    let shared = Rc::new(Shared::default());
    let root = chain(&shared).to_element(&ctx);
    shared.set("inner", 7);
    shared.set("keyed", 3);
    root.rebuild_if_dirty(&ctx);

    rebuild(&root, &shared, "middle", &ctx);

    assert_eq!(shared.last_build("inner"), Some(7));
    assert_eq!(
        shared.last_build("keyed"),
        Some(3),
        "the keyed element lost its own state"
    );
}

/// A rebuild whose new tree holds nothing keyed still carries the unkeyed state, and does not
/// touch a keyed element elsewhere.
#[test]
fn a_rebuild_with_nothing_keyed_in_the_new_tree_still_carries_unkeyed_state() {
    let ctx = dummy_build_context();
    let shared = Rc::new(Shared::default());
    let bottom = Node::new("bottom", &shared, leaf);
    let top = {
        let bottom = bottom.clone();
        Node::new("top", &shared, move || bottom.clone().boxed())
    };
    let root = top.to_element(&ctx);
    shared.set("bottom", 4);
    root.rebuild_if_dirty(&ctx);

    rebuild(&root, &shared, "top", &ctx);

    assert_eq!(shared.last_build("bottom"), Some(4));
}

/// A keyed element the owner retains is placed into the new tree without being created by the
/// build. It keeps its state, and the state below it, and is not built again.
#[test]
fn a_retained_keyed_element_keeps_its_state_when_its_owner_rebuilds() {
    let ctx = dummy_build_context();
    let shared = Rc::new(Shared::default());
    let inner = Node::new("inner", &shared, leaf);
    let keyed = {
        let inner = inner.clone();
        Node::new("keyed", &shared, move || inner.clone().boxed()).keyed()
    };
    let owner = Node::new("owner", &shared, move || keyed.clone().boxed()).retaining("part");
    let root = owner.to_element(&ctx);
    shared.set("inner", 5);
    shared.set("keyed", 2);
    root.rebuild_if_dirty(&ctx);
    let keyed_builds = shared.builds_of("keyed");

    rebuild(&root, &shared, "owner", &ctx);

    assert_eq!(
        shared.builds_of("keyed"),
        keyed_builds,
        "the retained part was built again"
    );
    assert_eq!(shared.last_build("inner"), Some(5));
    assert_eq!(shared.last_build("keyed"), Some(2));
}

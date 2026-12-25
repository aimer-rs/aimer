use mini::*;
use std::{cell::Cell, rc::Rc};

pub struct Counter {
    count: Rc<Cell<i32>>,
    step: i32,
    extra: u64,
}
impl Drop for Counter {
    fn drop(&mut self) {
        println!("  counter dropped at {}", self.count.get())
    }
}
impl Widget for Counter {
    fn build(&mut self, ctx: &Ctx<'_>) -> Node {
        let (count, step) = (self.count.clone(), self.step);
        Node::Column(vec![
            Node::Text(format!(
                "{}#{} count={}",
                ctx.title,
                ctx.frame,
                self.count.get()
            )),
            Node::Button {
                label: "+".to_string(),
                on_press: Box::new(move || count.set(count.get() + step)),
            },
        ])
    }
    fn name(&self) -> String {
        String::from("Counter")
    }
}
pub fn start() -> App {
    App::new(Counter {
        count: Rc::new(Cell::new(0)),
        step: 1,
        extra: 7,
    })
}

// The attribute must not keep an edit from a loop that already runs.
#[inline(always)]
fn tick(i: i32) -> i32 {
    i * 10
}
/// Stays on the VM stack while `tick` is replaced underneath it.
pub fn long_running() -> String {
    let mut out = String::new();
    for i in 1..=4 {
        if i == 3 {
            reload_point()
        }
        // Once directly, and once through library functions, which are inlined.
        let through = Some(i).into_iter().map(tick).sum::<i32>();
        out.push_str(&format!("{} {through} ", tick(i)));
    }
    out
}

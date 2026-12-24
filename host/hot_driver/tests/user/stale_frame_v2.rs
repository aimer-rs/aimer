use mini::*;
pub struct Item {
    id: u32,
}
fn make(id: u32) -> Item {
    Item { id }
}
pub fn work() -> String {
    let mut o = String::new();
    for i in 0..3 {
        if i == 1 {
            reload_point()
        }
        let s = make(i);
        o.push_str(&format!("only {}, ", s.id))
    }
    o
}

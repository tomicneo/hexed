#![windows_subsystem = "windows"]
mod world;
use std::{collections::HashMap, rc::Rc};

#[inline(never)]
fn look(world: &world::World, kills: &HashMap<String, u32>, near: Option<u32>, far: Option<Rc<String>>) -> usize {
    let n = world.people.len() + kills.len(); // @look
    n + near.unwrap_or(0) as usize + far.map_or(0, |f| f.len())
}

fn main() {
    let mut world = world::World::new("Crab"); // @first
    world.add("Ferris", 90);
    world.add("Corro", 12);
    let mut kills = HashMap::new();
    kills.insert("Ferris".to_string(), 3);
    let n = look(&world, &kills, Some(7), Some(Rc::new("far".to_string())));
    if std::env::args().nth(1).as_deref() == Some("panic") {
        panic!("nothing left of {n}"); // @panics
    }
    std::process::exit(n as i32); // @last
}

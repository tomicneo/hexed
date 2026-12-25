// What Rust programs keep. Behind each stands what hexed has to read out of it: see tests/holds.rs.
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    hint::black_box,
    rc::Rc,
    sync::Arc,
};

#[derive(Clone)]
struct Person {
    name: String,
    health: i32,
}

#[derive(Clone, Copy)]
enum Mood {
    Calm,
    Angry,
}

enum Shape {
    Empty,
    Circle(f64),
    Box { wide: u32, high: u32 },
}

#[inline(never)]
fn here(n: i32) -> i32 {
    black_box(n) // @here
}

fn main() {
    let count = -5i32; //= -5
    let huge = u64::MAX; //= 18446744073709551615
    let half = 0.5f64; //= 0.5
    let yes = true; //= true
    let mood = Mood::Angry; //= Angry
    let calm = Mood::Calm; //= Calm
    let text = "a text"; //= "a text"
    let owned = String::from("owned"); //= "owned"
    let empty = String::new(); //= ""
    let numbers = vec![7i16, -8, 9]; //= 3 numbers | [0] 7 | [1] -8 | [2] 9
    let nothing: Vec<u8> = vec![]; //= empty
    let people = vec![Person { name: "Ada".into(), health: 90 }, Person { name: "Bob".into(), health: -1 }]; //= 2 persons | [0] "Ada", health 90 | [1] "Bob", health -1
    let hero = people[0].clone(); //= "Ada", health 90 | name "Ada" | health 90
    let slice = &numbers[1..]; //= 2 numbers | [0] -8 | [1] 9
    let array = [1u8, 2, 3]; //= 3 numbers | [0] 1 | [1] 2 | [2] 3
    let boxed = Box::new(hero.clone()); //= -> "Ada", health 90 | name "Ada" | health 90
    let shared = Rc::new(77u32); //= -> 77
    let across = Arc::new(String::from("arc")); //= -> "arc"
    let some = Some(12u32); //= 12
    let none: Option<u32> = None; //= none
    let within: Option<Option<bool>> = Some(None); //= Some none
    let nowhere: Option<Option<bool>> = None; //= none
    let deep = Some(Some(true)); //= true
    let letter = 'é'; //= 'é'
    let found = Some('q'); //= 'q'
    let letters = vec!['a', 'ß']; //= 2 letters | [0] 'a' | [1] 'ß'
    let named = Some(String::from("in it")); //= "in it"
    let unnamed: Option<String> = None; //= none
    let maybe = Some(Rc::new(5u8)); //= -> 5
    let good: Result<u32, String> = Ok(3); //= Ok 3
    let bad: Result<u32, String> = Err("wrong".into()); //= Err "wrong"
    let circle = Shape::Circle(1.5); //= Circle 1.5
    let square = Shape::Box { wide: 3, high: 4 }; //= Box wide 3, high 4
    let point = Shape::Empty; //= Empty
    let tuple = (1u8, "b", 2.5f32); //= (1, "b", 2.5) | [0] 1 | [1] "b" | [2] 2.5
    let mut kills = HashMap::new(); //= 1 pair | "Ada" 3
    kills.insert(String::from("Ada"), 3u32);
    let seen: HashSet<u32> = [42].into(); //= 1 number | [0] 42
    let cell = RefCell::new(8u32); //= 8
    black_box((&count, &huge, &half, &yes, &mood, &calm, &text, &owned, &empty, &numbers, &nothing));
    black_box((&people, &hero, &slice, &array, &boxed, &shared, &across, &some, &none, &named, &unnamed));
    black_box((&maybe, &good, &bad, &circle, &square, &point, &tuple, &kills, &seen, &cell));
    black_box((&within, &nowhere, &deep, &letter, &found, &letters));
    let code = here(count); // @stop
    black_box((&count, &huge, &half, &yes, &mood, &calm, &text, &owned, &empty, &numbers, &nothing));
    black_box((&people, &hero, &slice, &array, &boxed, &shared, &across, &some, &none, &named, &unnamed));
    black_box((&maybe, &good, &bad, &circle, &square, &point, &tuple, &kills, &seen, &cell));
    black_box((&within, &nowhere, &deep, &letter, &found, &letters));
    std::process::exit(code + 5); // @end
}

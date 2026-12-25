// Says itself what its variables hold: file|line|names|values.
use std::{collections::HashMap, fmt::Write as _, hint::black_box, sync::Mutex};
static SAID: Mutex<String> = Mutex::new(String::new());
trait Num { fn say(&self) -> String; }
macro_rules! ints { ($($t:ty)*) => { $(impl Num for $t { fn say(&self) -> String { format!("i{}", *self as i64) } })* } }
ints!(i8 i16 i32 i64 u8 u16 u32 u64 usize);
impl Num for f64 { fn say(&self) -> String { format!("d{}", self.to_bits() as i64) } }
#[inline(never)]
fn said(line: u32, names: &str, v: &[&dyn Num]) {
    let mut s = SAID.lock().unwrap();
    let _ = writeln!(s, "{}|{line}|{names}|{}", file!(), v.iter().map(|v| v.say()).collect::<Vec<_>>().join(","));
}

struct Item { id: u32, weight: f64, tags: [u8; 4] }
enum Shape { Dot, Circle(f64), Box { w: i32, h: i32 } }

#[inline(never)]
fn shadows(n: i32) -> i32 {
    let v = n * 2;
    said(line!(), "v, n", &[&v, &n]);
    let v = v as i64 + 100;
    said(line!(), "v, n", &[&v, &n]);
    let v = {
        let v = v * 3;
        said(line!(), "v", &[&v]);
        v + 1
    };
    said(line!(), "v", &[&v]);
    v as i32
}
#[inline(never)]
fn iterators(n: i32) -> i64 {
    let mut total = 0i64;
    for i in (0..n).filter(|i| i % 2 == 0) {
        let square = i as i64 * i as i64;
        said(line!(), "i, square, total", &[&i, &square, &total]);
        total += square;
    }
    let base = n + 1;
    let sum: i64 = (1..=3).map(|k| {
        let r = (k * base) as i64;
        said(line!(), "k, r", &[&k, &r]);
        r
    }).sum();
    said(line!(), "sum, total", &[&sum, &total]);
    total + sum
}
#[inline(never)]
fn area(s: &Shape) -> i32 {
    match s {
        Shape::Dot => 0,
        Shape::Circle(r) => {
        let out = (r * r * 3.0) as i32;
        said(line!(), "out, r", &[&out, r]);
        out
    }
        Shape::Box { w, h } => {
        let out = w * h;
        said(line!(), "out, w, h", &[&out, w, h]);
        out
    }
    }
}
#[inline(never)]
fn generic<T: Copy + Num + std::ops::Add<Output = T>>(a: T, b: T) -> T {
    let c = a + b;
    said(line!(), "a, b, c", &[&a, &b, &c]);
    c
}
#[inline(always)]
fn deep3(c: i32) -> i32 {
        let three = c * 7;
        said(line!(), "c, three", &[&c, &three]);
        three + 1
    }
#[inline(always)]
fn deep2(b: i32) -> i32 {
        let two = deep3(b + 1);
        said(line!(), "b, two", &[&b, &two]);
        two + 1
    }
#[inline(always)]
fn deep1(a: i32) -> i32 {
        let one = deep2(a + 1);
        said(line!(), "a, one", &[&a, &one]);
        one + 1
    }
#[inline(never)]
fn structures(id: u32) -> f64 {
    let item = Item { id, weight: black_box(1.5), tags: [1, 2, 3, black_box(4)] };
    said(line!(), "item.id, item.weight, item.tags[3]", &[&item.id, &item.weight, &item.tags[3]]);
    let Item { id: other, weight, .. } = item;
    said(line!(), "other, weight", &[&other, &weight]);
    let mut all = HashMap::new();
    all.insert(id, weight);
    let found = all.get(&id).copied().unwrap_or(0.0);
    said(line!(), "found", &[&found]);
    found + weight
}
fn main() {
    let n = black_box(5);
    let mut t = shadows(n) as i64 + iterators(n);
    t += (area(&black_box(Shape::Circle(2.0))) + area(&black_box(Shape::Box { w: 3, h: n })) + area(&black_box(Shape::Dot))) as i64;
    t += generic(n, 3) as i64 + generic(n as f64, 0.5) as i64;
    t += (deep1(n) + deep1(n * 2)) as i64;
    let x = structures(n as u32);
    said(line!(), "t, x", &[&t, &x]);
    std::fs::write(std::env::args().nth(1).unwrap(), &*SAID.lock().unwrap()).unwrap();
    std::process::exit(77);
}

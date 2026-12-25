// The Rust half of tests/source.rs, built with `rustc -g`, optimised and not. Marks as in source.cpp.
#![crate_type = "bin"]
use std::hint::black_box;

#[inline(never)]
fn touch(v: i32) {
    black_box(v);
}

#[derive(Clone, Copy)]
pub struct Point {
    pub x: i32,
    pub y: i32,
    pub far_away: i64,
}

#[inline(always)]
fn inner(a: i32) -> i32 {
    let b = a * 3; // @inner_first
    touch(b); // @inner_second b=18|48
    b + black_box(1) // @inner_third b=18|48 a=6|16
}

#[inline(always)]
fn outer(a: i32) -> i32 {
    touch(a); // @outer_first
    let c = inner(a + 1); // @outer_calls a=5|15
    c + a // @outer_last c=19|49 a=5|15
}

#[inline(never)]
fn inlines(n: i32) -> i32 {
    let mut total = 0; // @inlines_first
    total += outer(n); // @inlines_a n=5 total=0
    total += outer(n + 10); // @inlines_b total=24 n=5
    touch(total); // @inlines_touch total=88
    total
}

#[inline(never)]
fn twice<T: Copy + std::ops::Add<Output = T>>(v: T) -> T {
    let r = black_box(v) + v; // @twice
    touch(7); // @twice_touch
    r
}

#[inline(never)]
fn loops(n: i32) -> i32 {
    let mut sum = 0; // @loops_first n=10
    for i in 0..n { // @loops_for
        let square = i * i; // @loops_square
        touch(square); // @loops_touch
        sum += square; // @loops_sum
    }
    while sum > 100 { sum -= black_box(1) } // @loops_one_line
    touch(sum); // @loops_after sum=100
    sum // @loops_last sum=100
}

#[inline(never)]
fn variables(first: i32, second: f64, third: Point, fourth: &Point, text: &str) -> i64 {
    let local = first * 7; // @variables_first first=2 second=2.5 third.x=3 third.far_away=5 text.length=4
    touch(local); // @variables_local local=14 first=2
    let wide = (local as i64) << 33; // @variables_wide local=14 second=2.5
    let pair = (black_box(local), black_box(second)); // @variables_pair wide=120259084288 local=14
    touch(pair.0); // @variables_after_pair pair.__0=14 pair.__1=2.5
    let block = third.x + fourth.y; // @variables_block pair.__0=14 third.x=3 text.length=4
    touch(block); // @variables_in_block block=7 first=2 text.length=4
    touch(text.len() as i32); // @variables_text text.length=4 block=7
    wide + block as i64 + pair.1 as i64 + first as i64 // @variables_last wide=120259084288 block=7 pair.__1=2.5 first=2
}

fn main() {
    let n = black_box(1);
    let p = Point { x: 3, y: 4, far_away: 5 };
    let mut r = 0i64;
    r += inlines(n + 4) as i64;
    r += loops(n + 9) as i64;
    r += twice(n + 1) as i64 + twice(n as f64 * 2.5) as i64 + twice(n as i16) as i64;
    r += variables(n + 1, 2.5, black_box(p), &black_box(p), black_box("text"));
    r += p.far_away;
    std::process::exit((r % 1000) as i32);
}

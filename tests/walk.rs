//! From the image header to an exported function by following one offset after the other.
#![cfg(windows)]
use eframe::egui::vec2;
use egui_kittest::Harness;
use hexed::{
    core::buffer::Buffer,
    ui::{
        App,
        commands::Cmd,
        doc::{Action, Doc},
    },
};
use std::time::{Duration, Instant};

fn settle(h: &mut Harness<'static, App>) {
    let start = Instant::now();
    for i in 0.. {
        h.step();
        if i > 30 && !h.state().busy() {
            break;
        }
        assert!(start.elapsed().as_secs() < 90, "still busy");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn act(h: &mut Harness<'static, App>, a: Action) -> u64 {
    let ctx = h.ctx.clone();
    h.state_mut().act(&ctx, a);
    settle(h);
    h.state().docs[0].view.cursor
}

fn u32_at(d: &Doc, at: u64) -> u64 {
    u32::from_le_bytes(d.buffer.view().slice(at..at + 4).as_ref().try_into().unwrap()) as u64
}

#[test]
fn every_offset_on_the_way_to_an_export_can_be_followed() {
    let path = std::path::Path::new(&std::env::var_os("SystemRoot").unwrap()).join("System32/kernel32.dll");
    let mut h: Harness<'static, App> = Harness::builder().with_size(vec2(1500.0, 900.0)).allow_missing_glyphs().wgpu().build_eframe(|cc| App::new(cc));
    h.state_mut().add(Buffer::open(&path).unwrap());
    settle(&mut h);
    let follow = |h: &mut Harness<'static, App>, at: u64| {
        act(h, Action::Goto(at));
        act(h, Action::Run(Cmd::Follow))
    };

    let nt = follow(&mut h, 0x3C);
    assert_eq!(h.state().docs[0].buffer.view().slice(nt..nt + 4).as_ref(), b"PE\0\0");
    // The first data directory of a 64-bit image.
    let exports = follow(&mut h, nt + 24 + 112);
    let doc = &h.state().docs[0];
    let map = |rva: u64| doc.image.as_ref().and_then(|i| i.va_to_offset(i.base + rva)).unwrap();
    let (functions, names) = (map(u32_at(doc, exports + 28)), map(u32_at(doc, exports + 32)));
    let ordinals = map(u32_at(doc, exports + 36));
    let expected = doc.image.as_ref().unwrap().resolve("AddAtomA").unwrap();
    assert_eq!(follow(&mut h, exports + 28), functions);
    assert_eq!(follow(&mut h, exports + 32), names);
    assert_eq!(follow(&mut h, exports + 36), ordinals);

    let count = u32_at(&h.state().docs[0], exports + 24);
    let i = (0..count)
        .find(|i| {
            let d = &h.state().docs[0];
            let at = d.image.as_ref().and_then(|m| m.va_to_offset(m.base + u32_at(d, names + i * 4))).unwrap();
            d.buffer.view().slice(at..at + 9).as_ref() == b"AddAtomA\0"
        })
        .unwrap();
    let text = follow(&mut h, names + i * 4);
    assert_eq!(h.state().docs[0].buffer.view().slice(text..text + 9).as_ref(), b"AddAtomA\0");
    let b = h.state().docs[0].buffer.view().slice(ordinals + i * 2..ordinals + i * 2 + 2).into_owned();
    let slot = u16::from_le_bytes(b.try_into().unwrap()) as u64;
    assert_eq!(follow(&mut h, functions + slot * 4), expected);
}

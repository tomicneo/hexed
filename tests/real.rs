//! Everything together on programs that come with Windows: names, types and structures, in the
//! engine and in the window. The files are only read. `shots/real-*.png` show the result.
#![cfg(windows)]
use eframe::egui::vec2;
use egui_kittest::Harness;
use hexed::{
    core::{buffer::Buffer, jobs::Token},
    re::{image, know, sym, types},
    ui::{App, doc::Action, panels::Panel},
};
use rayon::prelude::*;
use std::{path::Path, sync::Arc, time::Instant};

const FILES: [&str; 8] = ["notepad.exe", "ntdll.dll", "kernel32.dll", "user32.dll", "crypt32.dll", "drivers\\tcpip.sys", "..\\SysWOW64\\kernel32.dll", "..\\explorer.exe"];

fn system(name: &str) -> Option<std::path::PathBuf> {
    let p = Path::new(&std::env::var_os("SystemRoot")?).join("System32").join(name);
    p.is_file().then_some(p)
}

#[test]
fn knowledge_of_system_files_holds_together() {
    let lines: Vec<String> = FILES
        .par_iter()
        .filter_map(|f| {
            let path = system(f)?;
            let snap = Buffer::open(&path).ok()?.snapshot();
            let headers = Arc::new(image::parse(&snap.all())?);
            let start = Instant::now();
            // No cache and no folders: what the file alone says.
            let facts = know::facts(&snap, Some(&headers), headers.arch, Some(&path), &sym::Options::default(), None, &Token::default());
            let slow = start.elapsed();
            let start = Instant::now();
            let k = know::assemble(snap.len(), Some(&headers), headers.arch, &facts, None, &know::Project::default());
            let quick = start.elapsed();
            let image = k.image.clone().unwrap();
            let env = types::Env { snap: &snap, types: &k.types, image: k.image.as_deref(), big_endian: false };
            let mut fields = 0;
            for m in facts.marks.iter().filter(|m| m.range.end - m.range.start < 4096).step_by(7) {
                assert!(m.range.end <= snap.len(), "{f}: {m:?} reaches past the end");
                fields += types::read::place(&k.types, &m.ty, m.range.start, m.range.start).is_some() as usize;
                types::read::value(&env, &m.ty, m.range.start);
            }
            assert!(facts.marks.len() > 20 && fields > 3, "{f}: {} structures, {fields} with fields", facts.marks.len());
            assert!(image.symbols.len() >= headers.symbols.len() / 2, "{f}: names were lost");
            Some(format!("{f}: {} names, {} structures, {} derived, facts {slow:.0?}, assemble {quick:.1?}", image.symbols.len(), facts.marks.len(), facts.found.symbols.len()))
        })
        .collect();
    println!("{}", lines.join("\n"));
    assert!(!lines.is_empty());
}

fn window(file: &str, panel: Panel, shot: &str, at: impl Fn(&hexed::ui::doc::Doc) -> Option<u64>) {
    let Some(path) = system(file) else { return };
    let mut h: Harness<'static, App> =
        Harness::builder().with_size(vec2(1500.0, 900.0)).with_pixels_per_point(1.5).with_step_dt(1.0 / 60.0).with_max_steps(400).allow_missing_glyphs().wgpu().build_eframe(|cc| App::new(cc));
    h.state_mut().panes.edit(|l| {
        l.show(panel.into());
        true
    });
    h.state_mut().add(Buffer::open(&path).unwrap());
    let settle = |h: &mut Harness<'static, App>| {
        let start = Instant::now();
        for i in 0.. {
            h.step();
            if i > 30 && !h.state().busy() {
                break;
            }
            assert!(start.elapsed().as_secs() < 90, "{file}: still busy");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        h.run_steps(60);
    };
    settle(&mut h);
    let to = at(&h.state().docs[0]);
    if let Some(p) = to {
        let ctx = h.ctx.clone();
        h.state_mut().act(&ctx, Action::Goto(p));
        settle(&mut h);
    }
    std::fs::create_dir_all("shots").unwrap();
    h.render().unwrap().save(format!("shots/real-{shot}.png")).unwrap();
}

#[test]
fn window_on_code() {
    window("notepad.exe", Panel::Symbols, "code", |d| d.image.as_ref()?.resolve("entry"));
}

#[test]
fn window_on_structures() {
    let start = |d: &hexed::ui::doc::Doc| Some(d.know.marks.all().iter().find(|m| m.name.contains("oad config") || types::read::name(&m.ty).contains("LOAD_CONFIG"))?.range.start);
    window("kernel32.dll", Panel::Template, "structures", start);
}

#[test]
fn window_on_a_large_library() {
    window("ntdll.dll", Panel::Structure, "large", |d| d.image.as_ref()?.resolve("NtCreateFile"));
}

/// What the bytes at the cursor are, on code with calls in it, in a table and in a resource.
#[test]
fn window_on_insights() {
    let near = |name: &'static str, by: u64| move |d: &hexed::ui::doc::Doc| Some(d.image.as_ref()?.resolve(name)? + by);
    std::thread::scope(|s| {
        s.spawn(|| window("kernel32.dll", Panel::Insights, "insights-code", near("GetSystemPowerStatus", 0x20)));
        s.spawn(|| window("user32.dll", Panel::Insights, "insights-resource", |d| Some(d.image.as_ref()?.sections.iter().find(|s| s.name == ".rsrc")?.offset + 0x8000)));
        s.spawn(|| window("notepad.exe", Panel::Insights, "insights-data", |d| {
            let img = d.image.as_ref()?;
            let s = img.sections.iter().find(|s| s.name == ".rdata")?;
            // A name far before some data says nothing about it.
            for by in (0..s.vsize).step_by(0x40) {
                let named = img.locate(s.va + by).unwrap_or_default();
                assert!(named.rsplit_once('+').is_none_or(|(_, n)| n.len() <= 2), "{named}");
            }
            Some(s.offset + 0x1800)
        }));
    });
}

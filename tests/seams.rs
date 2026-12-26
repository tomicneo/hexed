//! What was put into the shared files for panes, offsets and source text before their packages began.
//! It holds with stand-ins, and has to go on holding once they are gone.
mod window;
use hexed::{
    dbg::{self, Command, Launch, Reason, Status, Thread},
    re::know::{Object, Project},
    ui::{
        debug::{Origin, StandIn},
        panes::{Arrangements, before::Before, Hold, Layout, Node, Preset, Side, Stay, Target, What},
        source, trail,
    },
};
use window::*;

/// As the version before `View::Source` wrote it: a pinned listing, a pinned file beside the bytes, the log
/// in a window, types at the edge, and two arrangements with names.
const SAVED: &str = r#"{"normal":{"main":{"Split":{"down":false,"parts":[{"size":1046.0,"node":{"Split":{"down":true,"parts":[{"size":594.0,"node":{"Split":{"down":false,"parts":[{"size":292.0,"node":{"Group":{"id":1000,"panes":[{"id":5,"view":"Structure","zoom":1.0,"hold":"Follow","stay":"Here"},{"id":6,"view":"Symbols","zoom":1.0,"hold":"Follow","stay":"Shut"},{"id":7,"view":"Strings","zoom":1.0,"hold":"Follow","stay":"Shut"},{"id":8,"view":"Search","zoom":1.0,"hold":"Follow","stay":"Shut"},{"id":9,"view":"Marks","zoom":1.0,"hold":"Follow","stay":"Shut"},{"id":10,"view":"Types","zoom":1.0,"hold":"Follow","stay":"Shut"},{"id":11,"view":"Statistics","zoom":1.0,"hold":"Follow","stay":"Shut"},{"id":12,"view":"Insights","zoom":1.0,"hold":"Follow","stay":"Shut"}],"open":0,"hides":false}}},{"size":690.0,"node":{"Group":{"id":1001,"panes":[{"id":1,"view":"Bytes","zoom":1.0,"hold":"Follow","stay":"Here"}],"open":0,"hides":false}}},{"size":64.0,"node":{"Group":{"id":1002,"panes":[{"id":4,"view":"Map","zoom":1.0,"hold":"Follow","stay":"Here"}],"open":0,"hides":false}}}]}}},{"size":236.0,"node":{"Split":{"down":false,"parts":[{"size":450.0,"node":{"Group":{"id":1003,"panes":[{"id":13,"view":"Registers","zoom":1.0,"hold":"Follow","stay":"Here"}],"open":0,"hides":false}}},{"size":270.0,"node":{"Group":{"id":1004,"panes":[{"id":14,"view":"Stack","zoom":1.0,"hold":"Follow","stay":"Here"}],"open":0,"hides":false}}},{"size":330.0,"node":{"Group":{"id":1005,"panes":[{"id":15,"view":"Calls","zoom":1.0,"hold":"Follow","stay":"Here"},{"id":16,"view":"Breakpoints","zoom":1.0,"hold":"Follow","stay":"Here"},{"id":17,"view":"Threads","zoom":1.0,"hold":"Follow","stay":"Here"},{"id":18,"view":"Modules","zoom":1.0,"hold":"Follow","stay":"Here"},{"id":19,"view":"Memory","zoom":1.0,"hold":"Follow","stay":"Here"},{"id":20,"view":"Log","zoom":1.0,"hold":"Follow","stay":"Here"}],"open":0,"hides":false}}}]}}}]}}},{"size":344.0,"node":{"Split":{"down":true,"parts":[{"size":338.0,"node":{"Group":{"id":1006,"panes":[{"id":2,"view":"Inspector","zoom":1.0,"hold":"Follow","stay":"Here"}],"open":0,"hides":false}}},{"size":492.0,"node":{"Group":{"id":1007,"panes":[{"id":3,"view":"Disassembly","zoom":1.0,"hold":"Follow","stay":"Here"}],"open":0,"hides":false}}}]}}}]}},"windows":[],"next":1008}
,"debugging":{"main":{"Split":{"down":false,"parts":[{"size":900.0,"node":{"Split":{"down":true,"parts":[{"size":420.0,"node":{"Group":{"id":1003,"panes":[{"id":1008,"view":"Disassembly","zoom":1.0,"hold":{"Place":[{"path":"C:/samples/crackme.exe"},5264]},"stay":"Here"},{"id":3,"view":"Disassembly","zoom":1.0,"hold":"Follow","stay":"Here"}],"open":1,"hides":false}}},{"size":300.0,"node":{"Split":{"down":false,"parts":[{"size":292.0,"node":{"Group":{"id":1000,"panes":[{"id":5,"view":"Structure","zoom":1.0,"hold":"Follow","stay":"Shut"},{"id":6,"view":"Symbols","zoom":1.0,"hold":"Follow","stay":"Shut"},{"id":7,"view":"Strings","zoom":1.0,"hold":"Follow","stay":"Shut"},{"id":8,"view":"Search","zoom":1.0,"hold":"Follow","stay":"Shut"},{"id":9,"view":"Marks","zoom":1.0,"hold":"Follow","stay":"Shut"},{"id":11,"view":"Statistics","zoom":1.0,"hold":"Follow","stay":"Shut"},{"id":12,"view":"Insights","zoom":1.0,"hold":"Follow","stay":"Shut"}],"open":5,"hides":false}}},{"size":390.0,"node":{"Group":{"id":1001,"panes":[{"id":1,"view":"Bytes","zoom":1.0,"hold":"Follow","stay":"Here"}],"open":0,"hides":false}}},{"size":300.0,"node":{"Group":{"id":1010,"panes":[{"id":1009,"view":"Bytes","zoom":1.0,"hold":{"File":{"path":"C:/samples/crackme.exe"}},"stay":"Here"}],"open":0,"hides":false}}},{"size":64.0,"node":{"Group":{"id":1002,"panes":[{"id":4,"view":"Map","zoom":1.0,"hold":"Follow","stay":"Here"}],"open":0,"hides":false}}}]}}}]}}},{"size":430.0,"node":{"Split":{"down":true,"parts":[{"size":330.0,"node":{"Group":{"id":1004,"panes":[{"id":13,"view":"Registers","zoom":1.0,"hold":"Follow","stay":"Here"}],"open":0,"hides":false}}},{"size":270.0,"node":{"Group":{"id":1005,"panes":[{"id":14,"view":"Stack","zoom":1.0,"hold":"Follow","stay":"Here"}],"open":0,"hides":false}}},{"size":230.0,"node":{"Group":{"id":1006,"panes":[{"id":15,"view":"Calls","zoom":1.0,"hold":"Follow","stay":"Here"},{"id":16,"view":"Breakpoints","zoom":1.0,"hold":"Follow","stay":"Here"},{"id":17,"view":"Threads","zoom":1.0,"hold":"Follow","stay":"Here"},{"id":18,"view":"Modules","zoom":1.0,"hold":"Follow","stay":"Here"},{"id":19,"view":"Memory","zoom":1.0,"hold":"Follow","stay":"Here"},{"id":20,"view":"Log","zoom":1.0,"hold":"Follow","stay":"Out"}],"open":0,"hides":false}}},{"size":330.0,"node":{"Group":{"id":1007,"panes":[{"id":2,"view":"Inspector","zoom":1.0,"hold":"Follow","stay":"Shut"}],"open":0,"hides":false}}}]}}},{"size":260.0,"node":{"Group":{"id":1013,"panes":[{"id":10,"view":"Types","zoom":1.0,"hold":"Follow","stay":"Here"}],"open":0,"hides":false}}}]}},"windows":[{"id":1012,"node":{"Group":{"id":1011,"panes":[{"id":20,"view":"Log","zoom":1.5,"hold":"Follow","stay":"Here"}],"open":0,"hides":false}},"at":{"x":100.0,"y":80.0},"size":{"x":640.0,"y":480.0},"maximised":false,"on_top":false}],"next":1014}
,"named":[["Code",{"main":{"Split":{"down":false,"parts":[{"size":292.0,"node":{"Group":{"id":1006,"panes":[{"id":5,"view":"Structure","zoom":1.0,"hold":"Follow","stay":"Here"},{"id":6,"view":"Symbols","zoom":1.0,"hold":"Follow","stay":"Shut"},{"id":7,"view":"Strings","zoom":1.0,"hold":"Follow","stay":"Shut"},{"id":8,"view":"Search","zoom":1.0,"hold":"Follow","stay":"Shut"},{"id":9,"view":"Marks","zoom":1.0,"hold":"Follow","stay":"Shut"},{"id":10,"view":"Types","zoom":1.0,"hold":"Follow","stay":"Shut"},{"id":11,"view":"Statistics","zoom":1.0,"hold":"Follow","stay":"Shut"},{"id":12,"view":"Insights","zoom":1.0,"hold":"Follow","stay":"Shut"}],"open":0,"hides":false}}},{"size":754.0,"node":{"Split":{"down":true,"parts":[{"size":440.0,"node":{"Group":{"id":1005,"panes":[{"id":3,"view":"Disassembly","zoom":1.0,"hold":"Follow","stay":"Here"}],"open":0,"hides":false}}},{"size":300.0,"node":{"Split":{"down":false,"parts":[{"size":690.0,"node":{"Group":{"id":1000,"panes":[{"id":1,"view":"Bytes","zoom":1.0,"hold":"Follow","stay":"Here"}],"open":0,"hides":false}}},{"size":64.0,"node":{"Group":{"id":1001,"panes":[{"id":4,"view":"Map","zoom":1.0,"hold":"Follow","stay":"Here"}],"open":0,"hides":false}}}]}}},{"size":236.0,"node":{"Split":{"down":false,"parts":[{"size":450.0,"node":{"Group":{"id":1002,"panes":[{"id":13,"view":"Registers","zoom":1.0,"hold":"Follow","stay":"Here"}],"open":0,"hides":false}}},{"size":270.0,"node":{"Group":{"id":1003,"panes":[{"id":14,"view":"Stack","zoom":1.0,"hold":"Follow","stay":"Here"}],"open":0,"hides":false}}},{"size":330.0,"node":{"Group":{"id":1004,"panes":[{"id":15,"view":"Calls","zoom":1.0,"hold":"Follow","stay":"Here"},{"id":16,"view":"Breakpoints","zoom":1.0,"hold":"Follow","stay":"Here"},{"id":17,"view":"Threads","zoom":1.0,"hold":"Follow","stay":"Here"},{"id":18,"view":"Modules","zoom":1.0,"hold":"Follow","stay":"Here"},{"id":19,"view":"Memory","zoom":1.0,"hold":"Follow","stay":"Here"},{"id":20,"view":"Log","zoom":1.0,"hold":"Follow","stay":"Here"}],"open":0,"hides":false}}}]}}}]}}},{"size":344.0,"node":{"Group":{"id":1007,"panes":[{"id":2,"view":"Inspector","zoom":1.0,"hold":"Follow","stay":"Here"}],"open":0,"hides":false}}}]}},"windows":[],"next":1008}],["Debugging",{"main":{"Split":{"down":false,"parts":[{"size":900.0,"node":{"Split":{"down":true,"parts":[{"size":420.0,"node":{"Group":{"id":1003,"panes":[{"id":3,"view":"Disassembly","zoom":1.0,"hold":"Follow","stay":"Here"}],"open":0,"hides":false}}},{"size":300.0,"node":{"Split":{"down":false,"parts":[{"size":292.0,"node":{"Group":{"id":1000,"panes":[{"id":5,"view":"Structure","zoom":1.0,"hold":"Follow","stay":"Shut"},{"id":6,"view":"Symbols","zoom":1.0,"hold":"Follow","stay":"Shut"},{"id":7,"view":"Strings","zoom":1.0,"hold":"Follow","stay":"Shut"},{"id":8,"view":"Search","zoom":1.0,"hold":"Follow","stay":"Shut"},{"id":9,"view":"Marks","zoom":1.0,"hold":"Follow","stay":"Shut"},{"id":10,"view":"Types","zoom":1.0,"hold":"Follow","stay":"Shut"},{"id":11,"view":"Statistics","zoom":1.0,"hold":"Follow","stay":"Shut"},{"id":12,"view":"Insights","zoom":1.0,"hold":"Follow","stay":"Shut"}],"open":0,"hides":false}}},{"size":690.0,"node":{"Group":{"id":1001,"panes":[{"id":1,"view":"Bytes","zoom":1.0,"hold":"Follow","stay":"Here"}],"open":0,"hides":false}}},{"size":64.0,"node":{"Group":{"id":1002,"panes":[{"id":4,"view":"Map","zoom":1.0,"hold":"Follow","stay":"Here"}],"open":0,"hides":false}}}]}}}]}}},{"size":430.0,"node":{"Split":{"down":true,"parts":[{"size":330.0,"node":{"Group":{"id":1004,"panes":[{"id":13,"view":"Registers","zoom":1.0,"hold":"Follow","stay":"Here"}],"open":0,"hides":false}}},{"size":270.0,"node":{"Group":{"id":1005,"panes":[{"id":14,"view":"Stack","zoom":1.0,"hold":"Follow","stay":"Here"}],"open":0,"hides":false}}},{"size":230.0,"node":{"Group":{"id":1006,"panes":[{"id":15,"view":"Calls","zoom":1.0,"hold":"Follow","stay":"Here"},{"id":16,"view":"Breakpoints","zoom":1.0,"hold":"Follow","stay":"Here"},{"id":17,"view":"Threads","zoom":1.0,"hold":"Follow","stay":"Here"},{"id":18,"view":"Modules","zoom":1.0,"hold":"Follow","stay":"Here"},{"id":19,"view":"Memory","zoom":1.0,"hold":"Follow","stay":"Here"},{"id":20,"view":"Log","zoom":1.0,"hold":"Follow","stay":"Here"}],"open":0,"hides":false}}},{"size":330.0,"node":{"Group":{"id":1007,"panes":[{"id":2,"view":"Inspector","zoom":1.0,"hold":"Follow","stay":"Shut"}],"open":0,"hides":false}}}]}}}]}},"windows":[],"next":1008}]]}"#;

/// Without its places for the text and the variables, an arrangement is what it was.
fn without_text(l: &mut Layout) {
    let groups: Vec<u64> = l.groups().map(|(_, g)| g.id).collect();
    for id in groups {
        let g = l.group_mut(id).unwrap();
        if let Some(i) = g.panes.iter().position(|p| p.view == View::Source) {
            assert!(g.panes.iter().any(|p| p.view == View::Disassembly), "it stands with the code");
            assert!(g.panes[i].stay == Stay::Shut && g.open != i);
            g.panes.remove(i);
        }
        if let Some(i) = g.panes.iter().position(|p| p.view == View::Variables) {
            assert!(g.panes[0].view == View::Registers && g.open == 0, "it stands behind the registers");
            g.panes.remove(i);
        }
    }
    // The same goes for three others, which have a column of their own.
    for v in [View::Pseudo, View::Assistant, View::Classes] {
        assert_eq!(l.follower(v).map(|p| p.stay), Some(Stay::Shut), "{v:?}");
        without_column(&mut l.main, v);
        assert!(l.follower(v).is_none(), "{v:?}");
        l.next -= 1;
    }
}

fn without_column(n: &mut Node, v: View) {
    let Node::Split { parts, .. } = n else { return };
    parts.retain(|p| !matches!(&p.node, Node::Group(g) if g.panes.iter().all(|p| p.view == v)));
    parts.iter_mut().for_each(|p| without_column(&mut p.node, v));
    if parts.len() == 1 {
        *n = parts.remove(0).node;
    }
}

/// The pane of guesses as it was saved, which is part of Types and Structure now.
const INSIGHTS: &str = r#",{"id":12,"view":"Insights","zoom":1.0,"hold":"Follow","stay":"Shut"}"#;

#[test]
fn old_arrangements_load_unchanged() {
    let old = SAVED.replace('\n', "");
    let mut a = Arrangements::load(&old);
    assert_eq!(old.matches(INSIGHTS).count(), 4, "one in each");
    let old = old.replace(INSIGHTS, "");
    let again = a.save();
    assert_eq!(Arrangements::load(&again), a);
    for l in [Some(&mut a.normal), a.debugging.as_mut()].into_iter().flatten().chain(a.named.iter_mut().map(|n| &mut n.1)) {
        assert!(l.follower(View::Source).is_some());
        without_text(l);
    }
    assert_eq!(a.save(), old);
}

/// Whoever had the guesses open has Types in their place, and everything else stays as it was.
#[test]
fn open_guesses_come_back_as_types() {
    let shown = |l: &Layout, v: View| l.follower(v).map(|p| p.stay);
    let group = |l: &Layout, v: View| l.find(v.id()).map(|(w, g)| (w, g.id, g.panes[g.open].view));
    let load = |text: &str| Arrangements::load(text).normal;
    let old = SAVED.replace('\n', "");
    let first = |from: &str, to: &str| old.replacen(from, to, 1);
    let was = load(&old);

    // Open and in front at the left, with Types closed beside it.
    let open = r#",{"id":12,"view":"Insights","zoom":1.3,"hold":"Follow","stay":"Here"}],"open":7"#;
    let text = first(&format!("{INSIGHTS}],\"open\":0"), open);
    assert_ne!(text, old);
    let l = load(&text);
    assert_eq!(shown(&l, View::Types), Some(Stay::Here));
    assert_eq!(group(&l, View::Types), Some((0, 1000, View::Types)), "in its place and in front");
    assert_eq!(l.pane(View::Types.id()).unwrap().zoom, 1.3);
    assert_eq!(l.groups().flat_map(|g| &g.1.panes).filter(|p| p.view == View::Types).count(), 1);
    for v in View::ALL.into_iter().filter(|v| *v != View::Types) {
        assert_eq!(l.follower(v), was.follower(v), "{v:?}");
    }

    // Both open: Types stays where it is, and comes to the front where the other one was.
    let both = text.replacen(r#""view":"Types","zoom":1.0,"hold":"Follow","stay":"Shut""#, r#""view":"Types","zoom":1.0,"hold":"Follow","stay":"Here""#, 1);
    let l = load(&both);
    assert_eq!((shown(&l, View::Types), group(&l, View::Types)), (Some(Stay::Here), Some((0, 1000, View::Types))));
    assert_eq!(l.pane(View::Types.id()).unwrap().zoom, 1.0);

    // In a window of its own.
    let there = r#"{"id":1020,"node":{"Group":{"id":1021,"panes":[{"id":12,"view":"Insights","zoom":1.0,"hold":"Follow","stay":"Here"}],"open":0,"hides":false}},"at":null,"size":{"x":500.0,"y":400.0},"maximised":false,"on_top":true}"#;
    let main = old.replacen(INSIGHTS, "", 1);
    let out = main.replacen(r#""windows":[]"#, &format!("\"windows\":[{there}]"), 1);
    assert_ne!(out, main);
    let l = load(&out);
    assert_eq!((shown(&l, View::Types), l.windows.len(), l.windows[0].on_top), (Some(Stay::Here), 1, true));
    assert_eq!(l.windows[0].node.groups()[0].panes[0].view, View::Types);

    // Pinned to a file, it goes on being pinned to it.
    let pinned = r#",{"id":1009,"view":"Insights","zoom":1.0,"hold":{"File":{"path":"C:/samples/crackme.exe"}},"stay":"Here"}"#;
    let l = load(&first(INSIGHTS, pinned));
    assert_eq!(l.pane(1009).map(|p| (p.view, p.stay)), Some((View::Types, Stay::Here)));
    assert_eq!(shown(&l, View::Types), Some(Stay::Shut));

    // Settings from before there were panes at all.
    let before: Before = serde_json::from_str(r#"{"panel":"Insights"}"#).unwrap();
    let l = Arrangements::from(before).normal;
    assert_eq!((shown(&l, View::Types), shown(&l, View::Structure)), (Some(Stay::Here), Some(Stay::Shut)));
}

/// What the ready-made ones were, they still are, except for the place that is shut.
#[test]
fn the_text_is_shut_until_it_is_asked_for() {
    for p in Preset::ALL.into_iter().filter(|p| *p != Preset::Source) {
        let mut l = p.layout();
        assert_eq!(l.follower(View::Source).map(|p| p.stay), Some(Stay::Shut), "{p:?}");
        without_text(&mut l);
    }
}

#[test]
fn where_a_number_leads_is_kept() {
    let mut l = Layout::default();
    let id = l.pin(View::Bytes.id(), Hold::Leads).unwrap();
    let a = Arrangements { normal: l, ..Default::default() };
    let back = Arrangements::load(&a.save());
    assert_eq!(back.normal.pane(id).map(|p| (p.view, &p.hold)), Some((View::Bytes, &Hold::Leads)));
    assert_eq!(back, a);
}

#[test]
fn old_projects_load() {
    let mut p: Project = serde_json::from_str(r#"{"names":{},"types":{},"source":"","notes":{},"breakpoints":[{"place":{"Module":["crackme.exe",5264]},"trigger":"Execute","enabled":true,"condition":"rcx == 5","once":false,"then":"Stop","log":"","filter":""}],"modules":{},"pdb":null,"protos":{},"slots":{},"holds":{},"kept":[],"loose":[],"learn":false}"#).unwrap();
    let b = &p.breakpoints[0];
    assert!(b.line.is_none() && !b.lost && b.condition == "rcx == 5");
    assert_eq!(p.roots, Default::default());
    assert!(p.objects.is_empty() && !b.quiet);
    p.objects.push(Object { ty: "Player".into(), at: "[\"crackme.exe\"+0x3010]".into(), pid: Some(7), ..Default::default() });
    assert_eq!(serde_json::from_str::<Project>(&serde_json::to_string(&p).unwrap()).unwrap(), p);
}

// ---------------------------------------------------------------- In the window

fn stopped() -> StandIn {
    let view = dbg::View {
        revision: 1,
        stop: 1,
        status: Status::Stopped(Reason::Step),
        pid: 4242,
        program: "C:/samples/crackme.exe".into(),
        thread: 1,
        threads: vec![Thread { id: 1, name: "Main thread".into(), ip: 0x1_4000_1000, teb: 0, suspended: false, held: false, waits: None }],
        frames: vec![dbg::Frame { ip: 0x1_4000_1000, sp: 0x7_F000, ..Default::default() }],
        ..Default::default()
    };
    StandIn::new(view, None)
}

/// Nothing open, a file, and a file with a program that is stopped.
fn all_kinds() -> [(&'static str, H); 3] {
    let mut file = app(Panel::Structure, own());
    settle(&mut file, 20);
    let mut program = app(Panel::Structure, own());
    program.state_mut().debug.state.origin = Some(Origin::Launch(Launch { program: "C:/samples/crackme.exe".into(), ..Default::default() }));
    program.state_mut().debug.state.stand_in = Some(stopped());
    settle(&mut program, 20);
    [("nothing", blank([1440.0, 900.0])), ("a file", file), ("a program", program)]
}

fn act(h: &mut H, a: Action) {
    let ctx = h.ctx.clone();
    h.state_mut().act(&ctx, a);
    h.run_steps(4);
}

/// Also where a layout says that it is open.
#[test]
fn a_pane_without_a_text_harms_nothing() {
    for (what, mut h) in all_kinds() {
        act(&mut h, Action::Reveal(View::Source));
        act(&mut h, Action::Definition(source::Of::Bytes(0)));
        act(&mut h, Action::Line { file: "C:/samples/main.cpp".into(), line: 42 });
        h.state_mut().panes.edit(|l| {
            l.show(View::Source);
            true
        });
        h.run_steps(20);
        let app = h.state();
        let seen = app.panes.rect(View::Source.id()).is_some();
        assert_eq!(seen, !app.docs.is_empty(), "{what}");
        assert!(app.docs.iter().all(|d| !d.buffer.dirty()), "{what}");
    }
}

/// `e_lfanew` leads to the headers. Bytes, inspector and listing go there, and the cursor stays.
#[test]
fn panes_go_where_the_number_leads() {
    for (what, mut h) in all_kinds() {
        let mut ids = vec![];
        h.state_mut().panes.edit(|l| {
            for v in [View::Bytes, View::Inspector, View::Disassembly] {
                let g = l.find(View::Bytes.id()).unwrap().1.id;
                ids.push(l.place(&What::New(v, Hold::Leads), &Target::Split { group: g, side: Side::Bottom }, 200.0, 800.0).unwrap());
            }
            true
        });
        h.run_steps(10);
        if h.state().docs.is_empty() {
            continue;
        }
        let nt = {
            let app = h.state_mut();
            app.active = 0;
            let d = &mut app.docs[0];
            let v = d.buffer.view();
            (0..4).map(|i| (v.byte(0x3C + i).unwrap() as u64) << (8 * i)).sum::<u64>()
        };
        act(&mut h, Action::Goto(0x3C));
        settle(&mut h, 20);
        assert_eq!(trail::leads(h.state().doc().unwrap()), Some(nt), "{what}");
        assert_eq!(h.state().doc().unwrap().view.cursor, 0x3C, "{what}");
        for id in &ids {
            assert!(h.state().panes.rect(*id).is_some(), "{what}");
            assert_eq!(h.state().view_of(*id).map(|v| v.cursor), Some(nt), "{what}");
        }
        // Where nothing leads anywhere they say so, and nothing else happens.
        act(&mut h, Action::Goto(0x4E));
        settle(&mut h, 20);
        assert_eq!(h.state().doc().unwrap().view.cursor, 0x4E, "{what}");
    }
}

/// F10 and F11 ask one place whether they go by line.
#[test]
fn steps_go_on_in_a_text_too() {
    let [_, _, (_, mut h)] = all_kinds();
    for (last, cmd) in [(false, Cmd::StepInto), (true, Cmd::StepInto), (true, Cmd::StepOver)] {
        h.state_mut().source.last = last;
        assert_eq!(source::by_line(h.state()), last);
        h.state_mut().program.sent.clear();
        let ctx = h.ctx.clone();
        h.state_mut().run(&ctx, cmd);
        let sent = &h.state().program.sent;
        assert!(sent.iter().any(|c| !matches!(c, Command::Pause)), "{last} {cmd:?}: {sent:?}");
        settle(&mut h, 2);
    }
}

#[test]
fn counting_from_a_place_stops_again() {
    let mut h = app(Panel::Structure, own());
    act(&mut h, Action::Goto(0x40));
    let base = |h: &H| h.state().doc().unwrap().trail.base;
    for wanted in [Some(0x40), None] {
        let ctx = h.ctx.clone();
        h.state_mut().run(&ctx, Cmd::CountFromHere);
        h.run_steps(4);
        assert_eq!(base(&h), wanted);
        assert_eq!(trail::base(h.state().doc().unwrap()).is_some(), wanted.is_some());
    }
}

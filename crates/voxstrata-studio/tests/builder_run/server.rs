//! A study run on a `voxstrata serve`, from the window of this machine and from a page: which server
//! is asked and when, what it is sent, and its store in the views.

use voxstrata_compute::serve::testing::{self, FakeServe};
use voxstrata_compute::serve::{self, ServeMessage};

use egui::Modifiers;

use super::*;

const TOKEN: &str = "s3cret";

/// Chooses the target `name`.
fn choose(h: &mut Window, name: &str) {
    h.get_by_role_and_label(Role::ComboBox, "Target").click();
    settle(h);
    let option = h.query_all_by_label(name).last();
    let option = option.unwrap_or_else(|| panic!("no target {name}: {:#?}", words(h)));
    option.click();
    settle(h);
}

/// Types `address` as that of the server, and asks it.
fn asks(h: &mut Window, address: &str) {
    type_into(h, "Address", address);
    assert_eq!(field(h, "Address"), address, "a key was lost");
    h.key_press(Key::Enter);
    settle(h);
}

/// The channel in a window whose target is `fake`, connected.
fn on(fake: &FakeServe) -> (Bench, Window) {
    let bench = Bench::new(json!({}));
    let mut h = bench.channel();
    choose(&mut h, "A server");
    asks(&mut h, fake.base().as_str());
    (bench, h)
}

/// `on` with the study named, Run on.
fn ready(fake: &FakeServe) -> (Bench, Window) {
    let (bench, mut h) = on(fake);
    type_into(&mut h, "Study", "study.json");
    assert_eq!(field(&h, "Study"), "study.json", "a key was lost");
    assert_eq!(run_is_on(&h), Ok(()));
    (bench, h)
}

/// The folder a run gets where none is typed: what the empty field shows.
fn free_folder(h: &Window) -> String {
    assert_eq!(field(h, "Output"), "", "one is typed");
    let output = h.get_by_role_and_label(Role::TextInput, "Output");
    let free = output.accesskit_node().placeholder().map(str::to_owned);
    free.expect("a folder")
}

/// The requests to `fake` that begin with `method`.
fn requests(fake: &FakeServe, method: &str) -> Vec<testing::Asked> {
    let asked = fake.asked().into_iter();
    asked
        .filter(|asked| asked.what.starts_with(method))
        .collect()
}

fn why_off(h: &Window) -> String {
    run_is_on(h).expect_err("Run is on")
}

/// Tells who listens to `fake` that its last run is as `change` has it.
fn tell(fake: &FakeServe, change: impl FnOnce(&mut serve::RunRecord)) {
    let mut run = fake.runs().pop().expect("a run");
    change(&mut run);
    fake.event(&ServeMessage::Run(run));
}

/// The first `n` times of the channel's store in the folder `out` of the server.
fn writes(bench: &Bench, fake: &FakeServe, files: &Path, out: &str, n: u32) {
    bench.write_store(&files.join(out).join("result.zarr"), n);
    fake.event(&ServeMessage::Store(testing::store(out, n, 4)));
}

#[test]
fn a_study_on_the_server_runs_and_its_store_opens() {
    let files = tempfile::tempdir().unwrap();
    let fake = FakeServe::start(Vec::new(), Some(TOKEN)).with_files(files.path());
    let (bench, mut h) = on(&fake);
    // its token is asked for as the view of a server asks
    type_into(&mut h, "Token", TOKEN);
    h.key_press(Key::Enter);
    settle(&mut h);
    assert_says(&h, "Connected: voxstrata");
    assert_says(
        &h,
        "The server runs the file it has. Studio cannot send it this study.",
    );
    assert_eq!(free_folder(&h), "runs/channel");
    type_into(&mut h, "Study", "study.json");
    run(&mut h);
    until(&mut h, "the run", |_| !fake.runs().is_empty());
    running(&mut h);
    until(&mut h, "who listens", |_| fake.connections() > 0);
    writes(&bench, &fake, files.path(), "runs/channel", 2);
    until_said(&mut h, "2 of 4 times");
    assert_eq!(h.state().time(), 1);
    // it is read again as it grows
    writes(&bench, &fake, files.path(), "runs/channel", 4);
    tell(&fake, |run| {
        run.state = serve::RunState::Done;
        run.log_tail = vec!["t = 20 s".into()];
    });
    assert!(matches!(ended(&mut h), RunEnd::Done { .. }));
    until_said(&mut h, "4 of 4 times");
    settle(&mut h);
    // the next one has a folder of its own
    assert_eq!(free_folder(&h), "runs/channel-2");
    assert_eq!(run_is_on(&h), Ok(()));
    // nothing was started or written here
    assert!(bench.subs().is_empty());
}

#[test]
fn the_server_gets_the_path_and_nothing_of_the_study() {
    let fake = FakeServe::start(Vec::new(), None).with_study("studies/channel.json");
    let (bench, mut h) = on(&fake);
    // (what is not saved is not run, and holds nothing up)
    set_run(&mut h, "/fields/0/diffusion", json!(123.5));
    type_into(&mut h, "Study", "studies/channel.json");
    type_into(&mut h, "Output", "runs/a");
    h.get_by_role_and_label(Role::ComboBox, "Engine").click();
    settle(&mut h);
    h.get_by_label("Voxels").click();
    settle(&mut h);
    type_into(&mut h, "Voxel edge", "20");
    type_into(&mut h, "Threads", "4");
    assert_eq!(field(&h, "Threads"), "4");
    run(&mut h);
    running(&mut h);
    assert!(unsaved(&h), "it was saved");
    let posts = requests(&fake, "POST");
    assert_eq!(posts.len(), 1);
    let body: Value = serde_json::from_str(&posts[0].body).unwrap();
    assert_eq!(
        body,
        json!({
            "type": "run_request", "study": "studies/channel.json", "out": "runs/a",
            "engine": "voxel", "voxel_um": 20.0, "threads": 4,
        })
    );
    let here = bench.dir.path().display().to_string();
    for asked in fake.asked() {
        let all = format!("{asked:?}");
        assert!(!all.contains("123.5") && !all.contains(&here), "{all}");
        assert!(asked.body.is_empty() || asked.what == "POST /api/runs");
    }
}

/// Empties the field `name` with Backspace, then types `text` a key at a time.
fn retype(h: &mut Window, name: &str, text: &str) {
    h.get_by_role_and_label(Role::TextInput, name).focus();
    h.step();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.step();
    h.key_press(Key::Backspace);
    h.step();
    h.step();
    assert_eq!(field(h, name), "", "{name} was filled again");
    for (i, key) in text.char_indices() {
        h.event(egui::Event::Text(key.into()));
        h.step();
        let typed = &text[..i + key.len_utf8()];
        assert_eq!(field(h, name), typed, "{name} holds something else");
    }
    // the keys that take one away
    h.key_press(Key::Backspace);
    h.step();
    let last = text.chars().last().unwrap();
    assert_eq!(field(h, name), text.strip_suffix(last).unwrap());
    h.event(egui::Event::Text(last.into()));
    h.step();
    assert_eq!(field(h, name), text);
}

#[test]
fn every_field_can_be_emptied_and_typed_anew() {
    let fake = FakeServe::start(Vec::new(), None);
    let (_bench, mut h) = ready(&fake);
    h.get_by_role_and_label(Role::ComboBox, "Engine").click();
    settle(&mut h);
    h.get_by_label("Voxels").click();
    settle(&mut h);
    retype(&mut h, "Output", "runs/b");
    retype(&mut h, "Study", "study.json");
    retype(&mut h, "Voxel edge", "20");
    retype(&mut h, "Threads", "4");
    retype(&mut h, "Address", fake.base().as_str());
    h.key_press(Key::Enter);
    settle(&mut h);
    run(&mut h);
    running(&mut h);
    let posts = requests(&fake, "POST");
    let body: Value = serde_json::from_str(&posts[0].body).unwrap();
    assert_eq!(body["out"], "runs/b");
}

#[test]
fn an_address_that_is_missing_is_asked_for_in_one_wording() {
    let fake = FakeServe::start(Vec::new(), None);
    let bench = Bench::new(json!({}));
    let mut h = bench.channel();
    choose(&mut h, "A server");
    let why = "Give the address of the server.";
    assert_eq!(why_off(&h), why);
    assert_says(&h, why);
    assert!(!says(&h, "Press Enter"), "{:?}", words(&h));
    type_into(&mut h, "Address", fake.base().as_str());
    let why = "Press Enter in the address to ask the server.";
    assert_eq!(why_off(&h), why);
    assert_says(&h, why);
}

#[test]
fn a_failure_on_the_server_is_told_as_one_of_its_file() {
    let fake = FakeServe::start(Vec::new(), None);
    let (_bench, mut h) = ready(&fake);
    run(&mut h);
    running(&mut h);
    until(&mut h, "who listens", |_| fake.connections() > 0);
    tell(&fake, |run| {
        run.state = serve::RunState::Failed;
        run.exit = Some(1);
        run.log_tail = vec!["error: fields[1].diffusion must be > 0, got -1".into()];
    });
    assert!(matches!(ended(&mut h), RunEnd::Failed { .. }));
    settle(&mut h);
    // (which field that is there, nobody here knows: it is told by its number)
    let said = "In the server's file: Field 2 \u{203a} diffusion. fields[1].diffusion must be > 0, \
                got -1";
    assert_says(&h, said);
    // it leads nowhere in the study that is open
    let links = h.query_all_by_label_contains("must be > 0");
    let links = links.filter(|node| node.accesskit_node().role() == Role::Button);
    assert_eq!(links.count(), 0);
    assert!(!says(&h, "Field P \u{203a} diffusion"), "{:?}", words(&h));
}

#[test]
fn a_folder_that_was_typed_is_not_wrong_after_its_own_run() {
    let fake = FakeServe::start(vec![testing::store("runs/old", 4, 4)], None);
    let (_bench, mut h) = ready(&fake);
    type_into(&mut h, "Output", "runs/a");
    run(&mut h);
    running(&mut h);
    until(&mut h, "who listens", |_| fake.connections() > 0);
    tell(&fake, |run| run.state = serve::RunState::Stopped);
    assert_eq!(ended(&mut h), RunEnd::Stopped);
    settle(&mut h);
    let own = "The output of the last run is in runs/a. Another run needs another folder.";
    assert_says(&h, own);
    let taken = "The server has a result in runs/a already. Name another folder.";
    assert!(!says(&h, taken) || why_off(&h) == taken);
    let shown = h.query_all_by_label(taken).count();
    assert_eq!(shown, 0, "it is told as an error of the run");
    // the next run is not started there
    assert_eq!(why_off(&h), taken);
    // that of another is taken
    type_into(&mut h, "Output", "runs/old");
    settle(&mut h);
    let why = "The server has a result in runs/old already. Name another folder.";
    assert!(h.query_all_by_label(why).count() > 0, "{:?}", words(&h));
    assert!(!says(&h, "of the last run"), "{:?}", words(&h));
}

#[test]
fn a_server_is_asked_once_its_address_is_meant() {
    let fake = FakeServe::start(Vec::new(), None);
    let bench = Bench::new(json!({}));
    let mut h = bench.channel();
    choose(&mut h, "A server");
    assert!(why_off(&h).contains("Give the address"), "{}", why_off(&h));
    type_into(&mut h, "Address", fake.base().as_str());
    wait(&mut h);
    assert_eq!(fake.asked().len(), 0, "it was asked while it was typed");
    assert!(why_off(&h).contains("Press Enter"), "{}", why_off(&h));
    // the field is left: it is meant
    h.get_by_role_and_label(Role::TextInput, "Study").focus();
    settle(&mut h);
    assert_says(&h, "Connected: voxstrata");
    let asked = fake.asked().len();
    // to type the study asks nothing
    type_into(&mut h, "Study", "study.json");
    settle(&mut h);
    assert_eq!(fake.asked().len(), asked);
    assert_eq!(requests(&fake, "POST").len(), 0);
    assert_eq!(run_is_on(&h), Ok(()));
}

#[test]
fn without_the_studys_path_the_server_is_refused_with_why() {
    let fake = FakeServe::start(vec![testing::store("runs/old", 4, 4)], None);
    let (_bench, mut h) = on(&fake);
    let why = "Name the study's file on the server";
    assert!(why_off(&h).contains(why), "{}", why_off(&h));
    assert_says(&h, why);
    type_into(&mut h, "Study", "/data/study.json");
    settle(&mut h);
    assert!(why_off(&h).contains("served directory"), "{}", why_off(&h));
    type_into(&mut h, "Study", "study.json");
    // a folder that has a result already
    type_into(&mut h, "Output", "runs/old");
    settle(&mut h);
    assert!(why_off(&h).contains("runs/old already"), "{}", why_off(&h));
    // none typed: the one that is free
    type_into(&mut h, "Output", " ");
    h.key_press(Key::Tab);
    settle(&mut h);
    assert_eq!(run_is_on(&h), Ok(()));
    // the study here is checked all the same
    h.state_mut().edit_study(remove("/time/dt"));
    settle(&mut h);
    assert!(run_is_on(&h).is_err());
    assert_eq!(requests(&fake, "POST").len(), 0);
}

#[test]
fn an_address_that_is_no_server_is_refused_with_why() {
    let files = tempfile::tempdir().unwrap();
    let host = voxstrata_devhost::serve(files.path().to_owned(), 0).unwrap();
    let bench = Bench::new(json!({}));
    let mut h = bench.channel();
    choose(&mut h, "A server");
    asks(&mut h, &host.url("/"));
    assert!(
        why_off(&h).contains("is not voxstrata serve"),
        "{}",
        why_off(&h)
    );
    assert_says(&h, "is not voxstrata serve");
    asks(&mut h, "liver");
    assert!(why_off(&h).contains("http://"), "{}", why_off(&h));
    let fake = FakeServe::start(Vec::new(), None);
    fake.set_down(true);
    asks(&mut h, fake.base().as_str());
    assert!(why_off(&h).contains("No answer from"), "{}", why_off(&h));
    // Enter asks again
    fake.set_down(false);
    h.get_by_role_and_label(Role::TextInput, "Address").focus();
    h.step();
    h.key_press(Key::Enter);
    settle(&mut h);
    assert_says(&h, "Connected: voxstrata");
    // and this machine is there as before
    choose(&mut h, "This machine");
    assert_eq!(run_is_on(&h), Ok(()));
    assert!(
        h.query_by_role_and_label(Role::TextInput, "Address")
            .is_none()
    );
}

#[test]
fn the_token_of_another_server_is_not_sent() {
    let [first, second] = [(); 2].map(|()| FakeServe::start(Vec::new(), Some(TOKEN)));
    let bench = Bench::new(json!({}));
    let mut h = bench.channel();
    choose(&mut h, "A server");
    // as the server prints its address, which is not left to be read
    asks(&mut h, &format!("{}#token={TOKEN}", first.base()));
    assert_says(&h, "Connected: voxstrata");
    assert_eq!(field(&h, "Address"), first.base().as_str());
    assert!(!says(&h, TOKEN), "{:?}", words(&h));
    // (it would take the very same token)
    asks(&mut h, second.base().as_str());
    assert_says(&h, "asks for its token");
    let given_up = h.query_by_role_and_label(Role::TextInput, "Token");
    assert!(given_up.is_some());
    h.key_press(Key::Escape);
    settle(&mut h);
    assert!(
        why_off(&h).contains("asks for its token"),
        "{}",
        why_off(&h)
    );
    let all = format!("{:?}", second.asked());
    assert!(!second.asked().is_empty() && !all.contains(TOKEN), "{all}");
    // the first is still read with its own, which the keyring has
    asks(&mut h, first.base().as_str());
    assert_says(&h, "Connected: voxstrata");
    // one that is wrong is asked for again
    asks(&mut h, second.base().as_str());
    type_into(&mut h, "Token", "wrong");
    h.key_press(Key::Enter);
    settle(&mut h);
    assert_says(&h, "The server did not take this token.");
    type_into(&mut h, "Token", TOKEN);
    h.key_press(Key::Enter);
    settle(&mut h);
    assert_says(&h, "Connected: voxstrata");
}

#[test]
fn stop_asks_the_server_to_stop() {
    let fake = FakeServe::start(Vec::new(), None);
    let (_bench, mut h) = ready(&fake);
    run(&mut h);
    running(&mut h);
    assert!(why_off(&h).contains("A run is going"), "{}", why_off(&h));
    // the target stays as it is while a run goes
    let target = h.get_by_role_and_label(Role::ComboBox, "Target");
    assert!(target.accesskit_node().is_disabled());
    // (the panel grows as the run begins)
    settle(&mut h);
    click(&mut h, "Stop");
    assert_eq!(ended(&mut h), RunEnd::Stopped);
    let stops = requests(&fake, "DELETE");
    let stops: Vec<_> = stops.iter().map(|asked| asked.what.as_str()).collect();
    assert_eq!(stops, ["DELETE /api/runs/r1"]);
    settle(&mut h);
    assert_eq!(run_is_on(&h), Ok(()));
}

#[test]
fn the_target_stays_once_run_was_clicked() {
    let (bench, kept, mut h) = kept();
    let disk = Arc::new(Slow::default());
    // (the window is made anew with a disk that is held)
    drop(h);
    let (with, held) = (kept.app(&bench), disk.clone());
    h = bench.window(Some(&bench.study.clone()), move |app| {
        with(app).with_files(held)
    });
    set_run(&mut h, "/time/dt", json!(0.5));
    let go = disk.hold();
    run(&mut h);
    wait(&mut h);
    // the study is being saved: the run that comes is one on this machine
    assert!(kept.started().is_empty());
    let target = h.get_by_role_and_label(Role::ComboBox, "Target");
    assert!(target.accesskit_node().is_disabled(), "it can be changed");
    go.send(()).unwrap();
    until(&mut h, "the run", |_| kept.started().len() == 1);
}

#[test]
fn a_run_on_the_server_does_not_hold_the_window() {
    let fake = FakeServe::start(Vec::new(), None);
    let (_bench, mut h) = ready(&fake);
    run(&mut h);
    running(&mut h);
    settle(&mut h);
    assert!(close(&mut h).is_empty(), "it holds the window");
    assert_says(&h, "It goes on there when Studio closes.");
    drop(h);
    assert_eq!(requests(&fake, "DELETE").len(), 0);
}

#[test]
fn a_refusal_of_the_server_is_said_and_the_next_run_starts() {
    let fake = FakeServe::start(Vec::new(), None);
    let (_bench, mut h) = ready(&fake);
    fake.refuse_runs(Some((409, "1 runs are going, the most allowed")));
    run(&mut h);
    let RunEnd::Failed { message, at } = ended(&mut h) else {
        panic!("it is refused");
    };
    assert!(message.contains("1 runs are going, the most allowed."));
    assert_eq!(at, None);
    fake.refuse_runs(None);
    // a server that has another token since asks for it
    fake.set_token(Some(TOKEN));
    run(&mut h);
    assert!(matches!(ended(&mut h), RunEnd::Failed { .. }));
    settle(&mut h);
    type_into(&mut h, "Token", TOKEN);
    h.key_press(Key::Enter);
    settle(&mut h);
    run(&mut h);
    running(&mut h);
    assert_eq!(field(&h, "Study"), "study.json");
}

#[test]
fn a_page_runs_a_study_on_a_server() {
    let files = tempfile::tempdir().unwrap();
    let fake = FakeServe::start(Vec::new(), None).with_files(files.path());
    let (page, bench) = (page::page(), Bench::new(json!({})));
    let mut h = page.opens("avascular");
    choose(&mut h, "A server");
    asks(&mut h, fake.base().as_str());
    assert_eq!(free_folder(&h), "runs/avascular");
    type_into(&mut h, "Study", "study.json");
    // (an address has another word for some of a path)
    let out = "runs/50% of \u{b5}";
    type_into(&mut h, "Output", out);
    run(&mut h);
    running(&mut h);
    until(&mut h, "who listens", |_| fake.connections() > 0);
    writes(&bench, &fake, files.path(), out, 4);
    tell(&fake, |run| run.state = serve::RunState::Done);
    assert!(matches!(ended(&mut h), RunEnd::Done { .. }));
    until_said(&mut h, "4 of 4 times");
    assert!(page.kept.started().is_empty(), "the page ran it");
    settle(&mut h);
    choose(&mut h, "This browser");
    assert_eq!(run_is_on(&h), Ok(()));
    run(&mut h);
    until(&mut h, "the page's run", |_| page.kept.started().len() == 1);
}

/// The fake on `port`, which its pictures show; on another where that is taken, and then no pictures
/// are compared.
fn fake_on(port: u16) -> (FakeServe, bool) {
    match FakeServe::start_on(port, Vec::new(), None) {
        Ok(fake) => (fake, true),
        Err(_) => (FakeServe::start(Vec::new(), None), false),
    }
}

#[test]
fn a_run_on_a_server_in_pictures() {
    let mut results = SnapshotResults::new();
    let (fake, is_there) = fake_on(47_817);
    let fake = fake.with_study("studies/channel.json");
    for theme in ["dark", "light"] {
        let files = tempfile::tempdir().unwrap();
        let fake = fake.serves(files.path());
        let bench = Bench::new(json!({}));
        let mut h = bench.channel();
        if theme == "light" {
            h.state_mut().set_light();
        }
        // (the harness stills the cursor of a field in the theme it began with alone)
        h.step();
        h.ctx
            .all_styles_mut(|style| style.visuals.text_cursor.blink = false);
        let mut picture = |h: &mut Window, name: &str| {
            // (a cursor that blinks is drawn again and again)
            h.ctx.memory_mut(|m| {
                if let Some(field) = m.focused() {
                    m.surrender_focus(field);
                }
            });
            snapshot(
                h,
                &mut results,
                &format!("builder_run_server_{name}_{theme}"),
            );
        };
        choose(&mut h, "A server");
        assert_says(&h, "Give the address of the server.");
        picture(&mut h, "start");
        asks(&mut h, fake.base().as_str());
        type_into(&mut h, "Study", "studies/channel.json");
        type_into(&mut h, "Output", &format!("runs/{theme}"));
        settle(&mut h);
        assert_says(&h, "Connected: voxstrata 0.3.0");
        assert_eq!(run_is_on(&h), Ok(()));
        picture(&mut h, "ready");
        run(&mut h);
        running(&mut h);
        let listens = if theme == "dark" { 1 } else { 2 };
        until(&mut h, "who listens", |_| fake.connections() == listens);
        tell(fake, |run| {
            run.log_tail = ["voxel run: 8 voxels of 100 um", "device: cpu", "t = 5 s"]
                .map(str::to_owned)
                .to_vec();
        });
        writes(&bench, fake, files.path(), &format!("runs/{theme}"), 2);
        until_said(&mut h, "2 of 4 times");
        assert_eq!(h.state().study_run().unwrap().log.len(), 4);
        picture(&mut h, "going");
        tell(fake, |run| {
            run.state = serve::RunState::Failed;
            run.exit = Some(1);
            let line = "error: fields[1].diffusion must be > 0, got -1".to_owned();
            run.log_tail.push(line);
        });
        until_said(&mut h, "got -1");
        picture(&mut h, "failed");
        asks(&mut h, "http://127.0.0.1:1/");
        assert_says(&h, "No answer from 127.0.0.1:1.");
        picture(&mut h, "no_answer");
    }
    match is_there {
        true => compare(results),
        false => drop(results.into_inner()),
    }
}

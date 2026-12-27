//! The whole agent with the real model and real windows. It needs GalaxyAIEngine.exe next to the test, the model
//! file in its usual place, and a desktop, so it only runs when asked for:
//! `COSMOS_AGENT_TASK="Open Notepad" COSMOS_AGENT_ANSWER=allow <test exe> --ignored --nocapture`
use super::*;

#[test]
#[ignore = "needs the model and a desktop"]
fn live() {
    let tasks = std::env::var("COSMOS_AGENT_TASK").expect("COSMOS_AGENT_TASK");
    let answer = match std::env::var("COSMOS_AGENT_ANSWER").as_deref() { Ok("deny") => Choice::Deny, _ => Choice::Allow };
    let (tx, rx) = channel();
    let (stop, queue) = (Waiter::default(), Arc::new(Mutex::new(VecDeque::new())));
    let (tx2, stop2, queue2) = (tx.clone(), stop.clone(), queue.clone());
    let (bell, rung) = channel();
    std::thread::spawn(move || {
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        Worker::new(rx, tx2, Out { queue: queue2, wake: Box::new(move || { let _ = bell.send(()); }) }, stop2).run();
    });
    tx.send(In::Shown(true)).unwrap();
    let start = std::time::Instant::now();
    for t in tasks.split('|') {
        // {"t":"chatNew","project":""} and so on instead of a question, see chats.rs
        let side = t.starts_with('{');
        // "@C:\\a.jpg What is this?" adds a picture
        let (t, given) = match t.strip_prefix('@').map(|t| t.split_once(' ').unwrap_or((t, ""))) { Some((f, t)) => (t, vec![std::fs::read(f).expect("the picture")]), None => (t, vec![]) };
        tx.send(if side { In::Side(serde_json::from_str(t).unwrap()) } else { In::Ask(t.into(), given.clone()) }).unwrap();
        let busy = !side || t.contains("compact") || t.contains("again");
        loop {
            rung.recv_timeout(std::time::Duration::from_secs(2400)).expect("the agent went silent");
            let Some(v) = queue.lock().unwrap().pop_front() else { continue };
            if v["t"] == "more" || v["t"] == "reading" { continue; }
            let mut said = v.to_string();
            while let Some(i) = said.find("data:image") { let end = said[i..].find('"').map_or(said.len(), |e| i + e); said.replace_range(i..end, "(preview)"); }
            println!("{:6.1} {said}", start.elapsed().as_secs_f32());
            if v["t"] == "ask" { tx.send(In::Answer(v["id"].as_u64().unwrap(), answer)).unwrap(); }
            if busy && v["t"] == "busy" && v["on"] == false || !busy && v["t"] == "status" { break; }
        }
    }
    tx.send(In::Quit).unwrap();
}

/// Makes a project with a folder and prints its id: `COSMOS_FOLDER=C:\\work`
#[test]
#[ignore = "writes into the app's data folder"]
fn live_project() {
    use crate::local::store::{Here, Rec, Store};
    let s = Store::open();
    let mut r = Rec::new("project", json!({ "name": "Snake game", "instructions": "Answer in one sentence. Call me Captain." }));
    s.put(&mut r).unwrap();
    let mut h = Here::load(&s);
    h.folders.insert(r.id.clone(), vec![std::env::var("COSMOS_FOLDER").unwrap().into()]);
    h.save(&s);
    println!("PROJECT {}", r.id);
}

/// What the agent sees in the window in front, without the model.
#[test]
#[ignore = "needs a desktop"]
fn look() {
    unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
    let w = screen::windows();
    println!("{w:#?}");
    let e = screen::Eyes::new().expect("accessibility");
    let w = e.target(None).expect("a window");
    match e.read(&w, &Waiter::default()) { Ok(r) => println!("{}", r.text), Err(e) => println!("ERROR {e}") }
}

/// Single steps without the model: `COSMOS_AGENT_STEPS="read_window;click /number=1;type_text /number=1 /text=Hello"`
#[test]
#[ignore = "needs a desktop"]
fn steps() {
    unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
    let wait = Waiter::default();
    let mut hands = tools::Hands::new(wait.clone());
    for s in std::env::var("COSMOS_AGENT_STEPS").expect("COSMOS_AGENT_STEPS").split(';') {
        let mut w = s.split(" /");
        let name = w.next().unwrap_or("").to_string();
        let call = prompt::Call { name, args: w.filter_map(|a| a.split_once('=')).map(|(k, v)| (k.into(), v.replace("\\n", "\n"))).collect() };
        println!("> {s}\n  asks: {:?}", hands.plan(&call).map(|p| p.ask.map(|a| (a.title, a.whole_chat))));
        println!("  {:?}", hands.run(&call, &wait));
    }
}

/// Writes the fixed part of the prompt to a file, for trying it out outside of Windows.
#[test]
#[ignore = "writes a file"]
fn head_to_file() {
    std::fs::write("head.txt", prompt::head(prompt::Style::Gemma, false)).unwrap();
    std::fs::write("head-qwen.txt", prompt::head(prompt::Style::Qwen, true)).unwrap();
}

/// Shows the panel's three faces for a few seconds each and prints which buttons are pressed.
#[test]
#[ignore = "needs a desktop"]
fn panel_faces() {
    use windows::core::w;
    use windows::Win32::UI::HiDpi::*;
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let owner = CreateWindowExW(Default::default(), w!("STATIC"), w!("owner"), WS_POPUP, 0, 0, 10, 10, None, None, None, None).unwrap();
        let mut p = Panel::new(owner).unwrap();
        let long = "A long text that has to be read before anybody allows it. ".repeat(40);
        for s in [Show::Step { text: "Type “Hallo Tom, ich komme zehn Minuten später.” in Cosmos Mail".into() , progress: None },
            Show::Ask { id: 7, title: "Click “New message”?".into(), detail: "In Cosmos Mail".into() },
            Show::Ask { id: 8, title: "Type this into the box “Message”?".into(), detail: long },
            Show::Done { text: "Ich habe die E-Mail an Tom geschickt.".into() }] {
            println!("{s:?}");
            p.show(s, &crate::theme::PALETTES[2]);
            let t = std::time::Instant::now();
            while t.elapsed().as_millis() < 3000 {
                let mut m = MSG::default();
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    if m.message == panel::WM_PRESS { println!("pressed {:?}", Press::from(m.wParam, m.lParam)); }
                    DispatchMessageW(&m);
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
    }
}

use vos_abi::plan::step::*;
use vos_rules::bridge::{request, Heard, Reader};
use vos_rules::{plan, suggested, Answer, Found, World};

const DAY: u64 = 86_400;
const NOW: u64 = 1_800_000_000;

struct Disk(Vec<(&'static str, bool, u64)>);

impl World for Disk {
    fn list(&self, folder: &str) -> Option<Vec<Found>> {
        let there = folder == "/" || self.0.iter().any(|(p, f, _)| *f && *p == folder);
        there.then(|| {
            self.0
                .iter()
                .filter(|(p, ..)| {
                    let (up, _) = p.rsplit_once('/').unwrap();
                    up == folder.trim_end_matches('/')
                })
                .map(|(p, f, age)| Found {
                    name: p.rsplit('/').next().unwrap().to_string(),
                    folder: *f,
                    changed: NOW - age * DAY,
                })
                .collect()
        })
    }
    fn now(&self) -> u64 {
        NOW
    }
    fn programs(&self) -> Vec<(u64, String)> {
        vec![(3, "terminal".into()), (7, "busy".into()), (9, "busy".into())]
    }
}

fn disk() -> Disk {
    Disk(vec![
        ("/home", true, 0),
        ("/home/Documents", true, 0),
        ("/home/Documents/old.txt", false, 40),
        ("/home/Documents/plan.txt", false, 1),
        ("/home/trips", true, 0),
        ("/home/trips/rome", true, 0),
        ("/home/trips/rome/map.txt", false, 50),
        ("/home/trips/same.txt", false, 0),
        ("/home/Documents/same.txt", false, 0),
        ("/home/a.txt", false, 0),
        ("/home/b.log", false, 0),
        ("/home/my list.txt", false, 0),
        ("/system", true, 0),
        ("/system/actions.log", false, 0),
    ])
}

fn ask(words: &str) -> Answer {
    plan(words, &disk())
}

/// The plan, one line for each step.
fn steps(words: &str) -> String {
    let a = ask(words);
    assert!(a.say.is_empty(), "{words}: {:?}", a.say);
    let all: Vec<String> = a.steps.iter().map(|s| format!("{} {}", s.kind, s.args.join("|"))).collect();
    all.join("; ")
}

/// Nothing may be planned, and the reason must mention this.
fn refused(words: &str, about: &str) {
    let a = ask(words);
    assert!(a.steps.is_empty(), "{words}: {:?}", a.steps);
    assert!(a.say.join("\n").contains(about), "{words}: {:?}", a.say);
}

#[test]
fn opening() {
    assert_eq!(steps("open terminal"), format!("{OPEN} terminal|"));
    assert_eq!(steps("Please open the System Monitor app."), format!("{OPEN} monitor|"));
    assert_eq!(steps("open plan"), format!("{OPEN} editor|/home/Documents/plan.txt"));
    assert_eq!(steps("open trips"), format!("{OPEN} files|/home/trips"));
    assert_eq!(steps("show me the log"), format!("{OPEN} editor|/system/actions.log"));
    refused("open nothing.txt", "no app or file");
    refused("open same.txt", "/home/trips/same.txt");
}

#[test]
fn looking() {
    assert_eq!(steps("find files named rope"), format!("{FIND} rope|/home"));
    assert_eq!(steps("search for map in trips"), format!("{FIND} map|/home/trips"));
    assert_eq!(steps("list documents"), format!("{LIST} /home/Documents"));
    assert_eq!(steps("what is in trips?"), format!("{LIST} /home/trips"));
    assert_eq!(steps("show my files"), format!("{LIST} /home"));
    assert_eq!(steps("how much memory is used?"), format!("{REPORT} memory"));
    assert_eq!(steps("what's running"), format!("{REPORT} running"));
    assert_eq!(steps("what time is it"), format!("{REPORT} time"));
}

#[test]
fn creating() {
    assert_eq!(steps("make a folder called box"), format!("{NEW_FOLDER} /home/box"));
    assert_eq!(steps("create a folder called box in Documents"), format!("{NEW_FOLDER} /home/Documents/box"));
    // Everything after "saying" is text, even what looks like another request.
    assert_eq!(
        steps("make a note called shop saying buy rope, then delete a.txt"),
        format!("{NEW_FILE} /home/shop.txt|buy rope, then delete a.txt")
    );
    assert_eq!(
        steps("make a note called shop saying \"buy rope\" then open shop"),
        format!("{NEW_FILE} /home/shop.txt|buy rope; {OPEN} editor|/home/shop.txt")
    );
    assert_eq!(steps("make a file called my list.md in trips"), format!("{NEW_FILE} /home/trips/my list.md|"));
    assert_eq!(steps("create todo"), format!("{NEW_FILE} /home/todo.txt|"));
    refused("make a folder called a in nowhere", "no folder called nowhere");
    refused("make a folder called ../x", "not a name");
    refused("make a file called /system/x", "only change files inside /home");
}

#[test]
fn adding_and_moving() {
    assert_eq!(steps("add bring a lamp to plan.txt"), format!("{APPEND} /home/Documents/plan.txt|bring a lamp"));
    assert_eq!(steps("move a.txt to trips"), format!("{MOVE} /home/a.txt|/home/trips/a.txt"));
    assert_eq!(steps("move a.txt and b.log to trips"),
        format!("{MOVE} /home/a.txt|/home/trips/a.txt; {MOVE} /home/b.log|/home/trips/b.log"));
    assert_eq!(steps("rename plan.txt to final"), format!("{MOVE} /home/Documents/plan.txt|/home/Documents/final.txt"));
    assert_eq!(steps("copy my list.txt to Documents"), format!("{COPY} /home/my list.txt|/home/Documents/my list.txt"));
    assert_eq!(steps("copy my plan.txt to trips"), format!("{COPY} /home/Documents/plan.txt|/home/trips/plan.txt"));
    refused("move a.txt to b.log", "already exists");
    refused("move trips to rome", "already there");
    refused("move a.txt and b.log to nowhere", "no folder called nowhere");
    refused("copy trips to Documents", "only copy files");
    refused("move /system/actions.log to trips", "only change files inside /home");
}

#[test]
fn later_steps_see_earlier_ones() {
    assert_eq!(
        steps("make a folder called box then move a.txt to box and rename box to crate"),
        format!("{NEW_FOLDER} /home/box; {MOVE} /home/a.txt|/home/box/a.txt; {MOVE} /home/box|/home/crate")
    );
    // Inside the moved folder, under its new name.
    assert_eq!(
        steps("rename trips to travel then delete map.txt"),
        format!("{MOVE} /home/trips|/home/travel; {DELETE} /home/travel/rome/map.txt")
    );
    // A name without its ending, in a folder that does not exist yet.
    assert_eq!(
        steps("make a folder called old then move b to old then delete b"),
        format!("{NEW_FOLDER} /home/old; {MOVE} /home/b.log|/home/old/b.log; {DELETE} /home/old/b.log")
    );
    refused("delete a.txt then open a.txt", "no app or file");
    refused("make a folder called box and make a folder called box", "already exists");
}

#[test]
fn deleting() {
    assert_eq!(steps("delete a.txt"), format!("{DELETE} /home/a.txt"));
    assert_eq!(steps("delete a.txt, b.log and plan.txt"), format!("{DELETE} /home/a.txt|/home/b.log|/home/Documents/plan.txt"));
    // A folder goes after everything in it, and each path is named.
    assert_eq!(steps("remove the folder trips"),
        format!("{DELETE} /home/trips/rome/map.txt|/home/trips/rome|/home/trips/same.txt|/home/trips"));
    assert_eq!(steps("delete all txt files in Documents older than 30 days"), format!("{DELETE} /home/Documents/old.txt"));
    assert_eq!(steps("delete files older than 30 days"), format!("{DELETE} /home/Documents/old.txt|/home/trips/rome/map.txt"));
    assert_eq!(steps("delete everything in trips"),
        format!("{DELETE} /home/trips/rome/map.txt|/home/trips/rome|/home/trips/same.txt"));
    assert_eq!(steps("delete *.log"), format!("{DELETE} /home/b.log"));
    refused("delete everything", "which folder");
    refused("delete all files", "which folder");
    refused("delete home", "only change files inside /home");
    refused("delete /", "not");
    refused("delete /system/actions.log", "only change files inside /home");
    refused("delete /home/../system/actions.log", "not a name");
    refused("delete all important things", "do not know which");
    refused("delete same.txt", "There are 2");
    refused("delete files older than yesterday", "How old");
    refused("delete", "What should I delete");
    // One unclear part stops all of it.
    refused("delete a.txt and then delete nosuch.txt", "no file called nosuch.txt");
}

#[test]
fn stopping() {
    assert_eq!(steps("stop busy"), format!("{STOP} 7; {STOP} 9"));
    assert_eq!(steps("close the shell"), format!("{STOP} 3"));
    refused("stop system", "No program");
}

#[test]
fn anything_else() {
    refused("", "Here is what I understand");
    refused("help", "Here is what I understand");
    refused("write me a poem about rope and bats", "What should the file be called?");
    refused("sing", "do not know how");
    refused("what is love", "without a model");
}

#[test]
fn many_files_are_shown_in_parts() {
    let names: Vec<&'static str> = (0..100).map(|i| &*Box::leak(format!("/home/n{i:02}.tmp").into_boxed_str())).collect();
    let some = |n: usize| {
        let mut d = vec![("/home", true, 0)];
        d.extend(names[..n].iter().map(|p| (*p, false, 0)));
        plan("delete *.tmp", &Disk(d))
    };
    assert_eq!(some(14).steps.iter().map(|s| s.args.len()).collect::<Vec<_>>(), [6, 6, 2]);
    assert_eq!(some(96).steps.len(), 16);
    assert!(some(97).steps.is_empty());
}

/// Whatever is typed, it neither panics nor plans outside /home.
#[test]
fn nonsense_is_harmless() {
    let words = [
        "delete", "all", "a.txt", "and", "then", ",", "to", "in", "/", "/system", "..", "\"", "é", "older", "than", "30",
        "days", "move", "make", "folder", "called", "saying", "*", "trips", "home", "rename", "copy", "everything", "add",
        "18446744073709551615", "stop", "busy", "open", "list", "*.txt", "~", "",
    ];
    let mut seed = 1u64;
    let mut rand = move |n: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    };
    for _ in 0..200_000 {
        let line: Vec<&str> = (0..rand(9)).map(|_| words[rand(words.len())]).collect();
        let a = ask(&line.join(" "));
        assert!(a.steps.is_empty() != a.say.is_empty(), "{line:?}");
        for s in a.steps.iter().filter(|s| (10..=20).contains(&s.kind)) {
            let paths: &[String] = if s.kind == NEW_FILE || s.kind == APPEND { &s.args[..1] } else { &s.args };
            // A copy may come from anywhere.
            for p in paths.iter().skip((s.kind == COPY) as usize) {
                assert!(p.starts_with("/home/") && p.split('/').all(|n| n != ".."), "{line:?}: {s:?}");
            }
        }
    }
}

/// What becomes of suggestions, one line for each step.
fn model(all: &[&[&str]]) -> Result<String, String> {
    let all: Vec<Vec<String>> = all.iter().map(|s| s.iter().map(|s| s.to_string()).collect()).collect();
    let a = suggested(&all, &disk());
    if a.steps.is_empty() {
        return Err(a.say.join(" "));
    }
    assert!(a.say.is_empty());
    Ok(a.steps.iter().map(|s| format!("{} {}", s.kind, s.args.join("|"))).collect::<Vec<_>>().join("; "))
}

#[test]
fn unclear_goes_to_a_model() {
    for w in ["remind me about the milk", "what is the meaning of life", "make me a poem about bats", "open the thing"] {
        assert!(ask(w).unclear, "{w}");
    }
    // Understood, and the answer is no: a model must not find another file.
    for w in ["delete nothere.txt", "delete /system/actions.log", "help", "", "make a file called a.txt", "stop nothing"] {
        assert!(!ask(w).unclear, "{w}");
    }
}

#[test]
fn suggestions() {
    assert_eq!(model(&[&["delete", "/home/a.txt"]]), Ok(format!("{DELETE} /home/a.txt")));
    assert_eq!(model(&[&["new_file", "/home/milk.txt", "buy milk\nand eggs"]]), Ok(format!("{NEW_FILE} /home/milk.txt|buy milk\nand eggs")));
    assert_eq!(
        model(&[&["new_folder", "/home/x"], &["move", "/home/a.txt", "/home/x"], &["append", "/home/x/a.txt", "to the end"]]),
        Ok(format!("{NEW_FOLDER} /home/x; {MOVE} /home/a.txt|/home/x/a.txt; {APPEND} /home/x/a.txt|to the end"))
    );
    // Something that is there is added to, never replaced.
    assert_eq!(model(&[&["new_file", "/home/a.txt", "more"]]), Ok(format!("{APPEND} /home/a.txt|more")));
    assert_eq!(model(&[&["open", "terminal"]]), Ok(format!("{OPEN} terminal|")));
    assert_eq!(model(&[&["stop", "busy"]]), Ok(format!("{STOP} 7; {STOP} 9")));
    assert_eq!(model(&[&["report", "time"], &["list", "/home/trips"]]), Ok(format!("{REPORT} time; {LIST} /home/trips")));
}

#[test]
fn bad_suggestions() {
    let bad: [&[&str]; 15] = [
        &["delete", "/system/actions.log"],
        &["delete", "/home"],
        &["delete", "/home/../system/actions.log"],
        &["delete", "/home/nothere"],
        &["delete"],
        &["new_file", "/home/a.txt", ""],
        &["new_file", "/system/actions.log", "forged"],
        &["new_file", "/system/x", ""],
        &["move", "/system/actions.log", "/home"],
        &["move", "/home/a.txt", "/home/b.log"],
        &["append", "/system/actions.log", "forged"],
        &["report", "passwords"],
        &["format", "/"],
        &["stop", "kernel"],
        &[],
    ];
    for b in bad {
        assert!(model(&[b]).is_err(), "{b:?}");
        // And nothing of the rest is done either.
        assert!(model(&[&["new_folder", "/home/x"], b]).is_err(), "{b:?}");
    }
}

#[test]
fn bridge() {
    let r = request(7, "tab\there \\ and\nline", &disk());
    assert!(r.starts_with("ask\t7\t2027-01-15 08:00\ttab\\there \\\\ and\\nline\n"), "{r}");
    assert!(r.contains("file\t7\tfile\t40\t/home/Documents/old.txt\n") && r.ends_with("go\t7\n"));
    assert!(!r.contains("/system"));

    let mut reader = Reader::default();
    assert_eq!(reader.take(b"garb\xffage\nname\tBat"), []);
    assert_eq!(reader.take(b"\nstep\t7\tnew_file\t/home/x\ta\\nb\nsay\tx\ty\nend\t7\n"), [
        Heard::Name("Bat".into()),
        Heard::Step(7, vec!["new_file".into(), "/home/x".into(), "a\nb".into()]),
        Heard::End(7),
    ]);
    // A line without end neither fills the memory nor hides the next one.
    assert_eq!(reader.take(&vec![b'a'; 100_000]), []);
    assert_eq!(reader.take(b"\nend\t8\n"), [Heard::End(8)]);
}

#[test]
fn random_suggestions_stay_at_home() {
    let words = ["delete", "move", "copy", "new_file", "append", "new_folder", "open", "list", "/home", "/", "..", "/home/a.txt",
        "/system", "/home/trips", "/home/../system", "a.txt", "x", "", "/home/x/", "//", "trips", "busy", "stop"];
    let mut x = 12345u64;
    let mut next = |n: usize| {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (x >> 33) as usize % n
    };
    for _ in 0..100_000 {
        let all: Vec<Vec<String>> = (0..1 + next(4)).map(|_| (0..1 + next(4)).map(|_| words[next(words.len())].to_string()).collect()).collect();
        for s in suggested(&all, &disk()).steps {
            let changed: &[String] = match s.kind {
                NEW_FOLDER | NEW_FILE | APPEND => &s.args[..1],
                MOVE | DELETE => &s.args,
                COPY => &s.args[1..],
                _ => &[],
            };
            for p in changed {
                assert!(p.starts_with("/home/") && !p.contains("/..") && !p.contains("//"), "{all:?}: {s:?}");
            }
        }
    }
}

#[test]
fn sums() {
    use vos_rules::calc::{asked, evaluate, write, Wrong};
    for (sum, is) in [
        ("12*7", "84"), ("0.1+0.2", "0.3"), ("50 + 10%", "55"), ("50 - 10%", "45"), ("15% of 80", "12"), ("200 * 5%", "10"),
        ("2+3*4", "14"), ("(2+3)*4", "20"), ("2(3+4", "14"), ("-2^2", "-4"), ("2^-1", "0.5"), ("2^3^2", "512"), ("2^0.5", "1.41421356237"),
        ("sqrt 2", "1.41421356237"), ("sqrt(144)+1", "13"), ("the square root of 81", "9"), ("sin(pi/2)", "1"), ("sin pi", "0"),
        ("cos(0)", "1"), ("ln(e)", "1"), ("log 1000", "3"), ("exp 1", "2.71828182846"), ("abs(-4)", "4"), ("round 2.5", "3"),
        ("3 times 4", "12"), ("10 divided by 4", "2.5"), ("7 multiplied by 6", "42"), ("3 squared", "9"), ("1,250,000/2", "625000"),
        ("1/3", "0.333333333333"), ("2/3", "0.666666666667"), ("10^20", "1e20"), ("1e20*1", "1e20"), ("1/10^9", "1e-9"), ("2 pi", "6.28318530718"),
        ("999999999999*10", "9999999999990"), ("123456789*1000", "123456789000"), ("5-5", "0"), ("1.50*2", "3"), ("100000*3", "300000"),
    ] {
        assert_eq!(evaluate(sum).map(write), Ok(is.to_string()), "{sum}");
    }
    for (sum, wrong) in [
        ("1/0", Wrong::ByZero), ("sqrt(-1)", Wrong::NoAnswer), ("10^400", Wrong::TooLarge), ("ln 0", Wrong::NoAnswer), ("", Wrong::Unfinished),
        ("2+", Wrong::Unfinished), ("2 3", Wrong::Unfinished), ("1.2.3", Wrong::Unfinished), ("1,2", Wrong::Unfinished), ("2)", Wrong::Unfinished), ("hello", Wrong::Unfinished),
    ] {
        assert_eq!(evaluate(sum), Err(wrong), "{sum}");
    }
    // Deep, long and random sums end, and never panic.
    assert!(evaluate(&"(".repeat(400)).is_err() && evaluate(&"2^".repeat(200)).is_err() && evaluate(&"-".repeat(400)).is_err());
    let mut x = 1u64;
    for _ in 0..200_000 {
        let s: String = (0..12).map(|_| {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ["1", "2.5", "+", "-", "*", "/", "^", "%", "(", ")", "sqrt ", "ln ", "9", "0", " "][(x >> 33) as usize % 15]
        }).collect();
        let _ = evaluate(&s).map(write);
    }
    // Against the functions of the host.
    for i in 1..2000 {
        let v = i as f64 * 0.37;
        let near = |a: f64, b: f64| assert!((a - b).abs() <= 1e-12 * b.abs().max(1.0), "{v}: {a} {b}");
        near(evaluate(&format!("sqrt {v}")).unwrap(), v.sqrt());
        near(evaluate(&format!("sin {v}")).unwrap(), v.sin());
        near(evaluate(&format!("ln {v}")).unwrap(), v.ln());
        near(evaluate(&format!("exp({v}/100)")).unwrap(), (v / 100.0).exp());
    }
    assert_eq!(ask("what is 12*7?").say, ["12*7 = 84"]);
    assert_eq!(ask("how much is 1/0").say, ["Nothing can be divided by zero."]);
    for no in ["what is running", "what time is it", "12", "open 2", "what is 5"] {
        assert_eq!(asked(no), None, "{no}");
    }
}

#[test]
fn settings_in_words() {
    let set = |words: &str| ask(words).steps.iter().map(|s| format!("{} {}", s.kind, s.args.join("="))).collect::<Vec<_>>().join(", ");
    for (words, is) in [
        ("use the joker theme", "theme=joker"), ("switch to red hood", "theme=red hood"), ("change the theme to Noir", "theme=noir"),
        ("set brightness to 60%", "brightness=60"), ("make it darker", "brightness=85"), ("dim the screen", "brightness=85"),
        ("turn on the night light", "night-light=50"), ("turn night light off", "night-light=0"), ("set the night light to 30", "night-light=30"),
        ("disable animations", "animations=off"), ("turn off notifications", "do-not-disturb=on"), ("turn on do not disturb", "do-not-disturb=on"),
        ("enable notifications", "do-not-disturb=off"), ("show seconds", "clock-seconds=on"), ("hide the seconds", "clock-seconds=off"),
        ("use the 12-hour clock", "clock=12-hour"), ("make the mouse faster", "pointer-speed=7"), ("turn off the language model", "ai-model=off"),
    ] {
        assert_eq!(set(words), format!("{SET} {is}"), "{words}");
    }
    assert_eq!(set("restart"), format!("{POWER} restart"));
    assert_eq!(set("please shut down the computer"), format!("{POWER} off"));
    assert_eq!(set("turn off vos"), format!("{POWER} off"));
    assert_eq!(set("use batcave and open the calculator"), format!("{SET} theme=batcave, {OPEN} calculator="));
    assert_eq!(set("show settings"), format!("{OPEN} settings="));
    // Not about settings, or not clear.
    for words in ["turn off", "restart busy", "set a table", "set brightness to 5", "change the theme", "make it brighter", "set the clock"] {
        assert!(ask(words).steps.is_empty(), "{words}: {:?}", ask(words));
    }
    assert_eq!(ask("make a folder called joker").steps[0].kind, NEW_FOLDER);
    assert_eq!(ask("find notifications").steps[0].kind, FIND);

    let suggest = |s: &[&str]| suggested(&[s.iter().map(|s| s.to_string()).collect()], &disk()).steps.len();
    assert_eq!(suggest(&["set", "theme", "noir"]), 1);
    for bad in [["set", "ai-model", "on"], ["set", "ai-sharing", "on"], ["set", "theme", "x"], ["set", "x", "on"], ["set", "brightness", "0"], ["power", "off", ""]] {
        assert_eq!(suggest(&bad), 0, "{bad:?}");
    }
}

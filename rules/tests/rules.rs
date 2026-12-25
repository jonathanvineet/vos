use vos_abi::plan::step::*;
use vos_rules::{plan, Answer, Found, World};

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

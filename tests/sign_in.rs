//! The binary against a portal of the test's own on 127.0.0.1: what signs in, what is
//! sent, and above all what is not sent a second time. The keychain is files in a
//! temporary home (the cargo feature `test-keys`), and every value is invented.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use assert_cmd::assert::Assert;
use assert_cmd::Command;
use serde_json::{json, Value};

/// What the portal does with the password.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Answer {
    Session,
    Wrong,
    Locked,
    Expired,
    /// Takes the post and closes the connection without an answer.
    Hang,
    /// Takes the password and gives no session: the proof read fails.
    NoSession,
    Busy,
}

#[derive(Default)]
struct Seen {
    /// Each password that was sent, with its username.
    passwords: Vec<(String, String)>,
    /// Reads the portal refused for want of a session.
    refused_reads: usize,
    /// The password is answered once this many reads were refused.
    hold_until_refused: usize,
    /// Signed-in reads answer 503: the portal is down past its sign-in.
    reads_down: bool,
}

struct Portal {
    url: String,
    answer: Arc<Mutex<Answer>>,
    /// The `ss-id` value now: a test ends every session by changing it.
    live: Arc<Mutex<String>>,
    seen: Arc<Mutex<Seen>>,
}

impl Portal {
    fn start(answer: Answer) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let portal = Portal {
            url: format!("http://{}", listener.local_addr().unwrap()),
            answer: Arc::new(Mutex::new(answer)),
            live: Arc::new(Mutex::new("live1".into())),
            seen: Arc::default(),
        };
        let (answer, live, seen) = (
            portal.answer.clone(),
            portal.live.clone(),
            portal.seen.clone(),
        );
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let answer = *answer.lock().unwrap();
                let (live, seen) = (live.clone(), seen.clone());
                std::thread::spawn(move || serve(stream, answer, &live, &seen));
            }
        });
        portal
    }

    fn answers(&self, answer: Answer) {
        *self.answer.lock().unwrap() = answer;
    }

    fn end_sessions(&self) {
        let mut live = self.live.lock().unwrap();
        *live = format!("{live}x");
    }

    fn sent(&self) -> usize {
        self.seen.lock().unwrap().passwords.len()
    }

    fn last(&self) -> (String, String) {
        self.seen.lock().unwrap().passwords.last().cloned().unwrap()
    }
}

const LOGIN_PAGE: &str = r#"<html><input id="txtPassword" type="password"></html>"#;

/// One request. A session is the cookie `ss-id=<live>`.
fn serve(mut stream: TcpStream, answer: Answer, live: &Mutex<String>, seen: &Mutex<Seen>) {
    let mut raw = Vec::new();
    let mut buffer = [0; 4096];
    let (head, body) = loop {
        let n = stream.read(&mut buffer).unwrap_or(0);
        raw.extend_from_slice(&buffer[..n]);
        let text = String::from_utf8_lossy(&raw).to_string();
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            if n == 0 {
                return;
            }
            continue;
        };
        let length = head
            .lines()
            .filter_map(|l| l.split_once(':'))
            .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
            .map_or(0, |(_, v)| v.trim().parse().unwrap());
        if body.len() >= length || n == 0 {
            break (head.to_string(), body.to_string());
        }
    };
    let live_now = live.lock().unwrap().clone();
    let signed_in = head.contains(&format!("ss-id={live_now}"));
    let path = head.split(' ').nth(1).unwrap_or("").to_string();
    let (mut status, mut extra, mut text) = ("200 OK", String::new(), String::new());
    let message = |m: &str| json!({"ResponseStatus": {"Message": m}}).to_string();
    match path.as_str() {
        "/auth/credentials" => {
            let v: Value = serde_json::from_str(&body).unwrap();
            let sent = (
                v["UserName"].as_str().unwrap().to_string(),
                v["Password"].as_str().unwrap().to_string(),
            );
            seen.lock().unwrap().passwords.push(sent);
            loop {
                let held = seen.lock().unwrap();
                if held.refused_reads >= held.hold_until_refused {
                    break;
                }
                drop(held);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            match answer {
                Answer::Session => {
                    extra = format!(
                        "Set-Cookie: ss-id={live_now}; Path=/\r\nSet-Cookie: opayUC=dummy; Path=/\r\n"
                    );
                    text = "{}".into();
                }
                Answer::Wrong => {
                    status = "401 Unauthorized";
                    text = message("Invalid UserName or Password");
                }
                Answer::Locked => {
                    status = "401 Unauthorized";
                    text = message("This account is locked out");
                }
                Answer::Expired => {
                    status = "401 Unauthorized";
                    text = message("Your password has expired");
                }
                Answer::Hang => return,
                Answer::NoSession => text = "{}".into(),
                Answer::Busy => status = "503 Service Unavailable",
            }
        }
        _ if signed_in && seen.lock().unwrap().reads_down => status = "503 Service Unavailable",
        _ if signed_in => text = "<html><table><tr><td>dummy</td></tr></table></html>".into(),
        _ => {
            seen.lock().unwrap().refused_reads += 1;
            text = LOGIN_PAGE.into();
        }
    }
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{text}",
        text.len()
    );
}

/// A home with `wabhoa` set up for `portal`.
struct Home {
    dir: tempfile::TempDir,
}

impl Home {
    /// As the release before profiles left it: a username in the config and its keychain
    /// items, whose session has ended.
    fn before_profiles(portal: &Portal) -> Self {
        let home = Home {
            dir: tempfile::tempdir().unwrap(),
        };
        let config = json!({"base_url": portal.url, "username": "someone"});
        home.write("config.json", &config.to_string());
        home.write("test-keys/password", "dummy-one");
        home.write("test-keys/session", "ss-id=ended");
        home
    }

    /// [`before_profiles`](Self::before_profiles), adopted as `home`.
    fn adopted(portal: &Portal) -> Self {
        let home = Self::before_profiles(portal);
        home.wabhoa(&["profiles", "adopt", "home"]).success();
        home
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.dir.path().join("wabhoa").join(rel)
    }

    fn write(&self, rel: &str, value: &str) {
        let path = self.path(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, value).unwrap();
    }

    fn item(&self, account: &str) -> Option<String> {
        std::fs::read_to_string(self.path("test-keys").join(account)).ok()
    }

    fn config(&self) -> Value {
        serde_json::from_str(&std::fs::read_to_string(self.path("config.json")).unwrap()).unwrap()
    }

    fn wabhoa(&self, args: &[&str]) -> Assert {
        self.wabhoa_with(args, "")
    }

    fn wabhoa_with(&self, args: &[&str], stdin: &str) -> Assert {
        Command::cargo_bin("wabhoa")
            .unwrap()
            .current_dir(self.dir.path())
            .env("HOME", self.dir.path())
            .env("XDG_CONFIG_HOME", self.dir.path())
            .env("WABHOA_TEST_KEYS", "1")
            .env_remove("WABHOA_USERNAME")
            .args(args)
            .write_stdin(stdin)
            .assert()
    }

    /// A read of the portal as `profile`: the exit code and the error's reason.
    fn read_as(&self, profile: &str) -> (i32, String) {
        let out = self.wabhoa(&["--profile", profile, "--json", "profile"]);
        let out = out.get_output();
        let v: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
        let reason = v["error"]["reason"].as_str().unwrap_or("").to_string();
        (out.status.code().unwrap(), reason)
    }

    fn read(&self) -> (i32, String) {
        self.read_as("home")
    }

    /// A read as `home` at `now`, Unix seconds, on the tests' clock.
    fn read_at(&self, now: u64) -> (i32, String) {
        let out = Command::cargo_bin("wabhoa")
            .unwrap()
            .current_dir(self.dir.path())
            .env("HOME", self.dir.path())
            .env("XDG_CONFIG_HOME", self.dir.path())
            .env("WABHOA_TEST_KEYS", "1")
            .env("WABHOA_TEST_NOW", now.to_string())
            .args(["--profile", "home", "--json", "profile"])
            .assert();
        let out = out.get_output();
        let v: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
        let reason = v["error"]["reason"].as_str().unwrap_or("").to_string();
        (out.status.code().unwrap(), reason)
    }

    fn status(&self) -> Value {
        let out = self.wabhoa(&["--profile", "home", "--json", "auth", "status"]);
        serde_json::from_slice(&out.get_output().stdout).unwrap()
    }
}

fn text(assert: &Assert) -> String {
    let out = assert.get_output();
    String::from_utf8_lossy(&[out.stdout.clone(), out.stderr.clone()].concat()).to_string()
}

#[test]
fn a_command_without_a_profile_names_them_and_sends_nothing() {
    let portal = Portal::start(Answer::Session);
    let home = Home::before_profiles(&portal);
    let said = text(&home.wabhoa(&["summary"]).code(2));
    assert!(said.contains("profiles adopt"), "{said}");
    home.wabhoa(&["profiles", "adopt", "home"]).success();
    for args in [
        &["summary"][..],
        &["properties", "list"],
        &["payments", "list"],
        &["documents", "list"],
        &["profile"],
        &["api", "/DashboardContent"],
        &["auth", "login"],
        &["auth", "status"],
        &["auth", "logout", "--forget"],
        &["auth", "retry", "--force"],
        &["auth", "key"],
        &["config", "set", "username", "another"],
    ] {
        let said = text(&home.wabhoa(args).code(2));
        assert!(
            said.contains("--profile") && said.contains("home"),
            "{args:?}: {said}"
        );
    }
    assert_eq!(portal.sent(), 0);
}

/// The upgrade and the way back: adopting moves none of the items, and what the release
/// before profiles reads is there, as it is now, after a new sign-in too.
#[test]
fn the_adopted_sign_in_stays_where_the_release_before_finds_it() {
    let portal = Portal::start(Answer::Session);
    let home = Home::before_profiles(&portal);
    home.wabhoa(&["profiles", "adopt", "home"]).success();
    assert_eq!(home.config()["username"], "someone");
    assert_eq!(home.read(), (0, String::new()));
    assert_eq!(portal.last(), ("someone".into(), "dummy-one".into()));
    assert_eq!(home.item("password").as_deref(), Some("dummy-one"));
    let session = home.item("session").unwrap();
    assert!(session.contains("ss-id=live1"), "{session}");
    assert_eq!(home.read().0, 0);
    assert_eq!(portal.sent(), 1, "the second read used the stored session");
}

/// A proof read after a taken post that fails with a 503 says nothing of the password:
/// the session is kept, nothing is recorded, and the next read uses it.
#[test]
fn a_failed_check_after_the_post_records_nothing() {
    let portal = Portal::start(Answer::Session);
    let home = Home::adopted(&portal);
    portal.seen.lock().unwrap().reads_down = true;
    let (code, reason) = home.read();
    assert_eq!((code, reason.as_str()), (5, ""));
    assert_eq!(portal.sent(), 1);
    let out = home
        .wabhoa(&["--profile", "home", "--json", "auth", "status"])
        .success();
    let v: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert!(v["password_block"].is_null(), "{v}");
    portal.seen.lock().unwrap().reads_down = false;
    assert_eq!(home.read(), (0, String::new()));
    assert_eq!(portal.sent(), 1, "the stored session was used");
}

/// Each answer to the password, the reason a later command stops with, and how often the
/// password goes out in three commands.
#[test]
fn a_password_that_did_not_sign_in_is_not_sent_again_by_a_read() {
    for (answer, reason, codes, sent) in [
        (Answer::Wrong, "password_refused", [3, 3, 3], 1),
        (Answer::Locked, "account_locked", [3, 3, 3], 1),
        (Answer::Expired, "password_needs_person", [3, 3, 3], 1),
        (Answer::Hang, "password_outcome_unknown", [5, 3, 3], 1),
        // Not judged: the next command tries again.
        (Answer::Busy, "", [5, 5, 5], 3),
    ] {
        let portal = Portal::start(answer);
        let home = Home::adopted(&portal);
        let seen: Vec<(i32, String)> = (0..3).map(|_| home.read()).collect();
        let expected: Vec<(i32, String)> = codes.iter().map(|c| (*c, reason.to_string())).collect();
        assert_eq!(seen, expected, "{answer:?}");
        assert_eq!(portal.sent(), sent, "{answer:?}");
        let block = &home.status()["password_block"];
        match answer {
            Answer::Busy => assert!(block.is_null(), "{block}"),
            _ => assert_eq!(block["reason"], reason),
        }
    }
}

/// A refused password waits for a person: another password, or one more try. The error
/// says the way out for a password the release before profiles stored meanwhile.
#[test]
fn a_refused_password_needs_a_new_one_or_a_retry() {
    let portal = Portal::start(Answer::Wrong);
    let home = Home::adopted(&portal);
    assert_eq!(home.read().1, "password_refused");
    let said = text(
        &home
            .wabhoa(&["--profile", "home", "auth", "login", "--non-interactive"])
            .code(3),
    );
    assert!(
        said.contains("auth login --overwrite --profile home"),
        "{said}"
    );
    assert!(
        said.contains("a release before 0.4.0 stored another password"),
        "{said}"
    );
    home.wabhoa(&["--profile", "home", "auth", "retry"]).code(6);
    assert_eq!(portal.sent(), 1);

    // As that release would.
    home.write("test-keys/password", "dummy-two");
    assert_eq!(home.read().1, "password_refused");
    portal.answers(Answer::Session);
    let retry = ["--profile", "home", "--json", "auth", "retry", "--force"];
    let answer = |a: Assert| -> Value { serde_json::from_slice(&a.get_output().stdout).unwrap() };
    let v = answer(home.wabhoa(&retry).success());
    assert_eq!(
        v,
        json!({"schema": "auth-retry/v1", "sent": true, "signed_in": true})
    );
    assert_eq!(portal.last().1, "dummy-two");
    let v = answer(home.wabhoa(&retry).success());
    assert_eq!((&v["sent"], &v["signed_in"]), (&json!(false), &json!(true)));

    // Another password starts without a record, and is the one that is sent.
    portal.end_sessions();
    portal.answers(Answer::Wrong);
    assert_eq!(home.read().1, "password_refused");
    portal.answers(Answer::Session);
    home.wabhoa_with(
        &[
            "--profile",
            "home",
            "auth",
            "login",
            "--overwrite",
            "--stdin",
        ],
        "dummy-three\n",
    )
    .success();
    assert_eq!(portal.last().1, "dummy-three");
    assert_eq!(home.item("password").as_deref(), Some("dummy-three"));
}

/// `auth set-credential` stores a password and sends nothing: the next read is its first
/// try. None over another without `--overwrite`.
#[test]
fn a_password_set_by_hand_is_sent_by_the_next_read() {
    let portal = Portal::start(Answer::Wrong);
    let home = Home::adopted(&portal);
    assert_eq!(home.read().1, "password_refused");
    let set = ["--profile", "home", "auth", "set-credential", "--stdin"];
    home.wabhoa_with(&set, "dummy-two\n").code(2);
    portal.answers(Answer::Session);
    let overwrite = [&set[..], &["--overwrite"]].concat();
    let said = text(&home.wabhoa_with(&overwrite, "dummy-two\n").success());
    assert!(said.contains("nothing was sent"), "{said}");
    assert_eq!(portal.sent(), 1);
    assert_eq!(home.item("password").as_deref(), Some("dummy-two"));
    assert_eq!(home.read().0, 0);
    assert_eq!(portal.last(), ("someone".into(), "dummy-two".into()));
}

/// With `auto_login` off a read sends no password at all, and names the login command.
#[test]
fn auto_login_off_sends_nothing() {
    let portal = Portal::start(Answer::Session);
    let home = Home::adopted(&portal);
    home.wabhoa(&["config", "set", "auto_login", "false"])
        .success();
    let out = home.wabhoa(&["--profile", "home", "profile"]).code(3);
    let said = text(&out);
    assert!(said.contains("auth login --profile home"), "{said}");
    assert_eq!(portal.sent(), 0);
}

/// Two logins: each has its own username, password, session and record. A forget of
/// one changes no other profile's settings and none of the shared ones.
#[test]
fn profiles_keep_their_sign_ins_apart() {
    let portal = Portal::start(Answer::Session);
    let home = Home::adopted(&portal);
    home.wabhoa(&["profiles", "add", "work"]).success();
    let work = |args: &[&str], stdin: &str| {
        home.wabhoa_with(&[&["--profile", "work"][..], args].concat(), stdin)
    };
    let said = text(&work(&["auth", "login", "--stdin"], "dummy-two\n").code(2));
    assert!(said.contains("config set username"), "{said}");
    work(&["config", "set", "username", "another"], "").success();
    work(&["auth", "login", "--stdin"], "dummy-two\n").success();
    assert_eq!(portal.last(), ("another".into(), "dummy-two".into()));
    assert_eq!(home.read_as("work").0, 0);
    assert_eq!(home.read().0, 0);
    let before = home.config();
    work(&["auth", "logout", "--forget"], "").success();
    assert_eq!(home.config(), before, "a forget changed the settings");
    assert_eq!(home.read_as("work").0, 3);
    assert_eq!(home.item("password").as_deref(), Some("dummy-one"));
    assert_eq!(home.read().0, 0);

    home.wabhoa(&["profiles", "remove", "home", "--force"])
        .success();
    for account in ["password", "session"] {
        assert_eq!(home.item(account), None, "{account}");
    }
    assert!(home.config()["username"].is_null());
    assert!(home.config()["profiles"]["work"].is_object());
    assert_eq!(home.config()["base_url"], json!(portal.url));
}

/// Another username than the stored password's: nothing goes out under the wrong name,
/// right after the adoption too, when the entry does not yet say whose it is.
#[test]
fn a_changed_username_stops_until_its_password_is_stored() {
    let portal = Portal::start(Answer::Session);
    let home = Home::adopted(&portal);
    let set = |name: &str| {
        home.wabhoa(&["--profile", "home", "config", "set", "username", name])
            .success();
    };
    set("another");
    // The release before profiles reads this password with this name.
    assert_eq!(home.config()["username"], "another");
    assert_eq!(home.read(), (3, "account_mismatch".into()));
    assert_eq!(home.status()["mismatch"]["reason"], "account_mismatch");
    home.wabhoa(&["--profile", "home", "auth", "login", "--non-interactive"])
        .code(3);
    assert_eq!(portal.sent(), 0);
    set("someone");
    assert_eq!(home.read().0, 0);
    assert_eq!(portal.sent(), 1);
}

/// `auth key` reads every item the profile's commands can need, in one document.
#[test]
fn a_key_check_names_every_item() {
    let portal = Portal::start(Answer::Session);
    let home = Home::adopted(&portal);
    let out = home
        .wabhoa(&["--profile", "home", "--json", "auth", "key"])
        .success();
    let v: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    let named: Vec<&str> = v["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["account"].as_str().unwrap())
        .collect();
    assert_eq!(named, ["vault-key", "session", "password"], "{v}");
    assert_eq!(portal.sent(), 0);
}

/// Two commands find the session ended at once: one signs in, and the other takes the
/// session it got.
#[test]
fn two_commands_at_once_send_one_password() {
    let portal = Portal::start(Answer::Session);
    let home = Home::adopted(&portal);
    portal.seen.lock().unwrap().hold_until_refused = 2;
    std::thread::scope(|scope| {
        let reads = [0; 2].map(|_| scope.spawn(|| home.read().0));
        assert_eq!(reads.map(|r| r.join().unwrap()), [0, 0]);
    });
    assert_eq!(portal.sent(), 1);
}

/// `auth reset` takes the sign-in from before profiles with the vault, so a refused
/// password does not outlive its record.
#[test]
fn a_reset_takes_the_adopted_sign_in_with_its_record() {
    let portal = Portal::start(Answer::Wrong);
    let home = Home::adopted(&portal);
    assert_eq!(home.read().1, "password_refused");
    home.wabhoa(&["auth", "reset", "--force"]).success();
    for account in ["password", "session"] {
        assert_eq!(home.item(account), None, "{account}");
    }
    home.read();
    assert_eq!(portal.sent(), 1);
}

/// A tests' run talks to no portal but one on 127.0.0.1.
#[test]
fn a_test_run_reaches_no_portal_off_this_machine() {
    let portal = Portal::start(Answer::Session);
    let home = Home::adopted(&portal);
    let mut config = home.config();
    config.as_object_mut().unwrap().remove("base_url");
    home.write("config.json", &config.to_string());
    let said = text(&home.wabhoa(&["--profile", "home", "profile"]).code(2));
    assert!(said.contains("127.0.0.1"), "{said}");
    assert_eq!(portal.sent(), 0);
}

/// The CHANGELOG's two blocks, each run twice, in an environment with nothing but PATH
/// and a sandbox HOME: the profiles survive 0.3.3 rewriting the config, and come back.
#[cfg(unix)]
#[test]
fn the_documented_way_back_keeps_the_profiles() {
    let changelog =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/CHANGELOG.md")).unwrap();
    let blocks: Vec<String> = changelog
        .split("```console\n")
        .skip(1)
        .map(|b| {
            b.split("```")
                .next()
                .unwrap()
                .trim_start_matches("$ ")
                .trim()
                .to_string()
        })
        .collect();
    let (keep, back) = (&blocks[0], &blocks[1]);
    assert!(
        keep.starts_with("test ! -e") && back.starts_with("test -e"),
        "{blocks:?}"
    );
    let portal = Portal::start(Answer::Session);
    let home = Home::adopted(&portal);
    let sh = |line: &str| {
        let _ = std::process::Command::new("sh")
            .arg("-c")
            .arg(line)
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", home.dir.path().join("sandbox"))
            .status()
            .unwrap();
    };
    // The blocks name ~/.config/wabhoa; the sandbox HOME points it at this home's.
    std::fs::create_dir_all(home.dir.path().join("sandbox/.config")).unwrap();
    std::os::unix::fs::symlink(
        home.path(""),
        home.dir.path().join("sandbox/.config/wabhoa"),
    )
    .unwrap();
    let with_profiles = home.config();
    sh(keep);
    sh(keep);
    // As 0.3.3 writes the file: its own fields, no profiles.
    home.write(
        "config.json",
        &json!({"base_url": portal.url, "username": "someone"}).to_string(),
    );
    sh(keep);
    sh(back);
    sh(back);
    assert_eq!(home.config(), with_profiles);
    assert_eq!(home.read().0, 0);
}

/// A try without an answer allows one more after 15 minutes, and none after a second.
#[test]
fn an_unknown_outcome_gets_one_more_try_after_the_pause_then_none() {
    let portal = Portal::start(Answer::Hang);
    let home = Home::adopted(&portal);
    let t = 1_900_000_000;
    let unknown = "password_outcome_unknown".to_string();
    assert_eq!(home.read_at(t), (5, unknown.clone()));
    assert_eq!(home.read_at(t + 60), (3, unknown.clone()));
    assert_eq!(home.read_at(t + 14 * 60), (3, unknown.clone()));
    assert_eq!(portal.sent(), 1);
    assert_eq!(home.read_at(t + 16 * 60), (5, unknown.clone()));
    assert_eq!(portal.sent(), 2);
    for later in [t + 40 * 60, t + 400 * 86_400] {
        assert_eq!(home.read_at(later), (3, unknown.clone()));
    }
    assert_eq!(portal.sent(), 2);
}

/// A post the portal took whose session does not open the payment history is no
/// sign-in: what came of the password is unknown, and later reads send nothing until
/// the pause is over.
#[test]
fn a_password_the_portal_took_without_a_session_is_not_sent_again_at_once() {
    let portal = Portal::start(Answer::NoSession);
    let home = Home::adopted(&portal);
    let t = 1_900_000_000;
    let unknown = "password_outcome_unknown".to_string();
    assert_eq!(home.read_at(t), (3, unknown.clone()));
    assert_eq!(home.read_at(t + 60), (3, unknown.clone()));
    assert_eq!(portal.sent(), 1);
    assert_eq!(home.read_at(t + 16 * 60), (3, unknown.clone()));
    assert_eq!(home.read_at(t + 40 * 60), (3, unknown));
    assert_eq!(portal.sent(), 2);
}

/// `auth retry` with nothing on record answers so, with no terminal and no --force.
#[test]
fn a_retry_with_nothing_on_record_needs_no_confirmation() {
    let portal = Portal::start(Answer::Session);
    let home = Home::adopted(&portal);
    let out = home
        .wabhoa(&["--profile", "home", "--json", "auth", "retry"])
        .success();
    let v: Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert_eq!(v["sent"], false);
    assert_eq!(portal.sent(), 0);
}

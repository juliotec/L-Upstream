use std::sync::Arc;

use game_sites::MainThread;
use host_sys::fake::net as fake;
use host_sys::net::{EventKind, Kind, NetEvent, NetResult};

use super::*;
use crate::call::TestHost;
use crate::disk::MemDisk;
use crate::manifest::{ModManifest, Reader, parse};
use crate::perms::Grants;
use crate::value::Json;

/// What the engine's side was asked of: settles and deliveries.
#[derive(Default)]
struct Engine {
    settled: Vec<(String, u64, Result<Value, ApiError>)>,
    delivered: Vec<(String, String, Vec<Value>)>,
    /// Both, as they came: whose, and what.
    told: Vec<String>,
    /// The mods whose frame is spent, and one that spends its own when this message reaches it.
    spent: Vec<String>,
    spends_at: Option<&'static str>,
    /// The mod closes this IPC connection from its listener when this comes.
    closes_at: Option<(&'static str, u32)>,
}

impl Engine {
    fn take_told(&mut self) -> Vec<String> {
        std::mem::take(&mut self.told)
    }
}

impl ScriptHost for Engine {
    fn start(
        &mut self,
        _: &MainThread,
        _: &mut Services,
        _: &crate::script::ScriptMod,
    ) -> Result<(), crate::script::StartError> {
        Ok(())
    }
    fn frame_begin(&mut self, _: &MainThread, _: u64) {}
    fn fire(&mut self, _: &MainThread, _: &mut Services, _: u16, _: &Value, _: Option<&ModId>) {}
    fn settle(&mut self, _: &MainThread, _: &mut Services) {}
    fn frame_end(&mut self, _: &MainThread) {}
    fn stop(&mut self, _: &MainThread, _: &ModId, _: &str) {}
    fn reap(&mut self, _: &MainThread) -> Vec<(ModId, crate::script::Stop)> {
        Vec::new()
    }
    fn deliver(&mut self, main: &MainThread, s: &mut Services, id: &ModId, kind: &str, args: &[Value]) {
        let what = args[1..].iter().find_map(|a| match a {
            Value::String(s) => Some(s.clone()),
            Value::Bytes(b) => Some(format!("{} bytes", b.len())),
            _ => None,
        });
        let what = what.unwrap_or_default();
        self.told.push(format!("{id} {kind} {what}").trim_end().to_owned());
        if self.spends_at.is_some_and(|at| at == what) {
            self.spent.push(id.to_string());
        }
        if let Some((at, conn)) = self.closes_at
            && at == what
        {
            lets_go(s, main, id, conn);
        }
        self.delivered.push((id.to_string(), kind.to_owned(), args.to_vec()));
    }
    fn caller_left_ns(&self, id: &ModId) -> i64 {
        if self.spent.iter().any(|s| s == id.as_str()) { 0 } else { 5_000_000 }
    }
    fn settle_now(
        &mut self,
        _: &MainThread,
        _: &mut Services,
        id: &ModId,
        promise: u64,
        result: Result<Value, ApiError>,
    ) -> bool {
        let what = match &result {
            Ok(Value::List(_)) => "connected".to_owned(),
            Ok(Value::Record(f)) => format!("fetched {:?}", f[4].1),
            Ok(v) => format!("{v:?}"),
            Err(e) => format!("failed {}", e.fields[1].as_deref().unwrap_or_default()),
        };
        self.told.push(format!("{id} {what}"));
        self.settled.push((id.to_string(), promise, result));
        true
    }
}

fn manifest(json: &str, reader: Reader) -> Arc<ModManifest> {
    Arc::new(parse(json.as_bytes(), reader).unwrap_or_else(|e| panic!("{json}: {e:?}")))
}

fn event(kind: EventKind, conn: u32) -> NetEvent {
    NetEvent {
        kind,
        conn,
        result: NetResult::Ok,
        status: 0,
        code: 0,
        binary: false,
        url: None,
        headers: None,
        protocol: None,
        reason: None,
        data: Vec::new(),
    }
}

/// Services with `app/net` running, granted `net:*`.
fn with_net(main: &MainThread) -> Services {
    host_sys::fake::reset();
    let mut s = Services::for_tests(Arc::new(MemDisk::new()));
    let m = manifest(r#"{"id":"app/net","name":"Net","version":"1.0.0","permissions":["net:*"]}"#, Reader::Player);
    s.mod_starting(main, &ModId::new("app/net"), &m, &Grants::from_names(["net:*"]), false);
    s
}

#[test]
fn a_connect_is_checked_before_anything_is_sent() {
    let main = MainThread::for_tests();
    host_sys::fake::reset();
    let mut s = Services::for_tests(Arc::new(MemDisk::new()));
    let m = manifest(r#"{"id":"app/a","name":"A","version":"1.0.0"}"#, Reader::Player);
    let me = ModId::new("app/a");
    s.mod_starting(&main, &me, &m, &Grants::default(), false);
    fake::set_available(Kind::WebSocket, true);
    let mut h = TestHost::default();
    let mut cx = CallCx::on_main(&main, &me, &mut h);
    let e = s.net_connect(&mut cx, "wss://x.org/a", &Value::Null).unwrap_err();
    assert_eq!((e.class, e.fields[0].as_deref()), (ErrorClass::Permission, Some("net:wss://x.org")));
    assert_eq!(s.net_connect(&mut cx, "https://x.org", &Value::Null).unwrap_err().class, ErrorClass::Argument);
    let bad = Value::Json(Json::parse("[\"a b\"]").unwrap());
    assert_eq!(s.net_connect(&mut cx, "wss://x.org", &bad).unwrap_err().class, ErrorClass::Argument);
    let mut cx = CallCx::elsewhere(Context::Worker, &me, &mut h);
    assert_eq!(s.net_connect(&mut cx, "wss://x.org", &Value::Null).unwrap_err().class, ErrorClass::Context);
    assert!(fake::grants().is_empty() && fake::opens().is_empty());
}

#[test]
fn a_socket_opens_talks_and_closes() {
    let main = MainThread::for_tests();
    let mut s = with_net(&main);
    fake::set_available(Kind::WebSocket, true);
    let me = ModId::new("app/net");
    let mut h = TestHost::default();
    {
        let mut cx = CallCx::on_main(&main, &me, &mut h);
        let protocols = Value::Json(Json::parse("[\"a\",\"b\"]").unwrap());
        assert_eq!(s.net_connect(&mut cx, "wss://x.org/ws", &protocols), Ok(Value::Null));
    }
    let grants = fake::grants();
    assert_eq!(grants.len(), 1);
    assert!(grants[0].1.any);
    let (_, conn, open) = fake::opens().remove(0);
    assert_eq!((open.kind, open.protocols.as_str()), (Kind::WebSocket, "a, b"));
    fake::push(NetEvent { protocol: Some("b".into()), ..event(EventKind::Opened, conn) });
    fake::push(NetEvent { data: b"hi".to_vec(), ..event(EventKind::Data, conn) });
    fake::push(NetEvent { code: 1000, reason: Some("bye".into()), ..event(EventKind::Closed, conn) });
    let mut engine = Engine::default();
    s.net_step(&main, &mut engine);
    let v = engine.settled[0].2.clone().unwrap();
    assert_eq!(
        v,
        Value::List(vec![
            Value::Int(i64::from(conn)),
            Value::String("b".into()),
            Value::String("wss://x.org/ws".into())
        ])
    );
    assert_eq!(engine.delivered[0].1, "net-message");
    assert_eq!(engine.delivered[0].2[1], Value::String("hi".into()));
    assert_eq!(engine.delivered[1].1, "net-close");
    assert_eq!(engine.delivered[1].2[1..], [Value::Int(1000), Value::String("bye".into()), Value::Null]);
}

#[test]
fn a_fetch_gathers_its_answer_and_settles_once_it_ended() {
    let main = MainThread::for_tests();
    let mut s = with_net(&main);
    fake::set_available(Kind::Fetch, true);
    let me = ModId::new("app/net");
    let mut h = TestHost::default();
    {
        let mut cx = CallCx::on_main(&main, &me, &mut h);
        let headers = Value::Json(Json::parse("{\"accept\":\"text/plain\"}").unwrap());
        // (GET sends no body; a header of the network's own is refused)
        let e = s.net_fetch(&mut cx, "https://x.org", "GET", &headers, &Value::String("b".into()), 30.0).unwrap_err();
        assert_eq!(e.class, ErrorClass::Argument);
        let own = Value::Json(Json::parse("{\"Host\":\"y\"}").unwrap());
        assert_eq!(
            s.net_fetch(&mut cx, "https://x.org", "GET", &own, &Value::Null, 30.0).unwrap_err().class,
            ErrorClass::Argument
        );
        assert_eq!(s.net_fetch(&mut cx, "https://x.org/a", "GET", &headers, &Value::Null, 500.0), Ok(Value::Null));
    }
    let (_, conn, open) = fake::opens().remove(0);
    assert_eq!((open.headers.as_str(), open.timeout_ms), ("accept: text/plain\n", 30_000));
    fake::push(NetEvent { status: 200, headers: Some("a: 1\na: 2\n".into()), ..event(EventKind::Opened, conn) });
    fake::push(NetEvent { data: b"body".to_vec(), ..event(EventKind::Data, conn) });
    fake::push(event(EventKind::Closed, conn));
    let mut engine = Engine::default();
    s.net_step(&main, &mut engine);
    let Ok(Value::Record(f)) = engine.settled[0].2.clone() else { panic!("a record") };
    assert_eq!(f[0], ("status".into(), Value::Int(200)));
    assert_eq!(f[2].1, Value::Record(vec![("a".into(), Value::String("1, 2".into()))]));
    assert_eq!(f[4], ("text".into(), Value::String("body".into())));
}

#[test]
fn with_no_engine_a_connect_is_rejected_unavailable() {
    let main = MainThread::for_tests();
    let s = with_net(&main);
    let me = ModId::new("app/net");
    let mut h = TestHost::default();
    let mut cx = CallCx::on_main(&main, &me, &mut h);
    let e = s.net_connect(&mut cx, "wss://x.org", &Value::Null).unwrap_err();
    assert_eq!((e.class, e.fields[1].as_deref()), (ErrorClass::Net, Some("unavailable")));
    assert!(s.net.borrow().conns.is_empty());
}

#[test]
fn the_engine_gone_ends_every_connection() {
    let main = MainThread::for_tests();
    let mut s = with_net(&main);
    fake::set_available(Kind::WebSocket, true);
    fake::set_available(Kind::Fetch, true);
    let me = ModId::new("app/net");
    let mut h = TestHost::default();
    {
        let mut cx = CallCx::on_main(&main, &me, &mut h);
        s.net_connect(&mut cx, "wss://x.org", &Value::Null).unwrap();
        s.net_fetch(&mut cx, "https://x.org", "GET", &Value::Null, &Value::Null, 30.0).unwrap();
    }
    let ws = fake::opens()[0].1;
    fake::push(event(EventKind::Opened, ws));
    fake::push_gone();
    let mut engine = Engine::default();
    s.net_step(&main, &mut engine);
    assert_eq!(engine.delivered.iter().filter(|d| d.1 == "net-close").count(), 1);
    let rejected: Vec<_> = engine.settled.iter().filter_map(|(_, _, r)| r.clone().err()).collect();
    assert_eq!(rejected.len(), 1);
    assert_eq!(rejected[0].fields[1].as_deref(), Some("unavailable"));
    assert!(s.net.borrow().conns.is_empty());
    assert!(s.net.borrow().gone_until > 0);
    // (no link for 10 s: the next connect is refused at once)
    let mut cx = CallCx::on_main(&main, &me, &mut h);
    assert_eq!(s.net_connect(&mut cx, "wss://x.org", &Value::Null).unwrap_err().class, ErrorClass::Net);
}

#[test]
fn ipc_needs_the_permission_and_the_endpoint_declared() {
    let main = MainThread::for_tests();
    host_sys::fake::reset();
    let mut s = Services::for_tests(Arc::new(MemDisk::new()));
    let m = manifest(
        r#"{"id":"system/d","name":"D","version":"1.0.0","api":"0.3","runtime":"js","entry":"main.js","permissions":["ipc"],"ipc":["unix:/tmp/d-{0-9}"]}"#,
        Reader::System,
    );
    let me = ModId::new("system/d");
    s.mod_starting(&main, &me, &m, &Grants::from_names(["ipc"]), true);
    let mut h = TestHost::default();
    let conn = {
        let mut cx = CallCx::on_main(&main, &me, &mut h);
        assert_eq!(s.ipc_connect(&mut cx, "unix:/tmp/other").unwrap_err().class, ErrorClass::Permission);
        assert_eq!(s.ipc_connect(&mut cx, "unix:/tmp/d-{1-2}").unwrap_err().class, ErrorClass::Argument);
        // (no engine: a number at once, closed at the next step)
        let Ok(Value::Int(conn)) = s.ipc_connect(&mut cx, "unix:/tmp/d-3") else { panic!("a connection") };
        assert_eq!(s.ipc_send(&mut cx, &Value::Int(conn), &Value::Bytes(Arc::from(&b"x"[..]))), Ok(Value::Bool(false)));
        conn
    };
    let mut engine = Engine::default();
    s.net_step(&main, &mut engine);
    let (to, kind, args) = &engine.delivered[0];
    assert_eq!((to.as_str(), kind.as_str()), ("system/d", "ipc-closed"));
    assert_eq!(args[0], Value::Int(conn));
    assert_eq!(args[2], Value::String("unavailable".into()));
    assert!(s.net.borrow().conns.is_empty());
}

#[test]
fn a_stopped_mods_connections_close_and_its_grant_is_withdrawn() {
    let main = MainThread::for_tests();
    let mut s = with_net(&main);
    fake::set_available(Kind::WebSocket, true);
    let me = ModId::new("app/net");
    let mut h = TestHost::default();
    {
        let mut cx = CallCx::on_main(&main, &me, &mut h);
        s.net_connect(&mut cx, "wss://x.org", &Value::Null).unwrap();
    }
    let conn = fake::opens()[0].1;
    s.mod_stopped(&main, &me);
    assert_eq!(fake::closes(), vec![(conn, 1001, "the mod stopped".to_string())]);
    let grants = fake::grants();
    let last = &grants.last().expect("withdrawn").1;
    assert!(!last.any && last.origins.is_empty() && last.ipc.is_empty());
}

/// `id` connects to `url` (a fetch for `https:`): the connection's number.
fn opens(s: &Services, main: &MainThread, id: &str, url: &str) -> u32 {
    fake::set_available(Kind::WebSocket, true);
    let (me, mut h) = (ModId::new(id), TestHost::default());
    let mut cx = CallCx::on_main(main, &me, &mut h);
    if url.starts_with("https:") {
        s.net_fetch(&mut cx, url, "GET", &Value::Null, &Value::Null, 30.0).unwrap();
    } else {
        s.net_connect(&mut cx, url, &Value::Null).unwrap();
    }
    fake::opens().last().expect("opened").1
}

/// [`with_net`], and `app/b` running beside it.
fn with_two(main: &MainThread) -> Services {
    let mut s = with_net(main);
    let m = manifest(r#"{"id":"app/b","name":"B","version":"1.0.0","permissions":["net:*"]}"#, Reader::Player);
    s.mod_starting(main, &ModId::new("app/b"), &m, &Grants::from_names(["net:*"]), false);
    s
}

/// Services with `system/d` running, which may reach `unix:/tmp/d-0` to `-9`.
fn with_ipc(main: &MainThread) -> Services {
    host_sys::fake::reset();
    let mut s = Services::for_tests(Arc::new(MemDisk::new()));
    let m = manifest(
        r#"{"id":"system/d","name":"D","version":"1.0.0","api":"0.3","runtime":"js","entry":"main.js","permissions":["ipc"],"ipc":["unix:/tmp/d-{0-9}"]}"#,
        Reader::System,
    );
    s.mod_starting(main, &ModId::new("system/d"), &m, &Grants::from_names(["ipc"]), true);
    s
}

/// `system/d` connects to `to`: the connection's number.
fn reaches(s: &Services, main: &MainThread, to: &str) -> u32 {
    let (me, mut h) = (ModId::new("system/d"), TestHost::default());
    let Ok(Value::Int(conn)) = s.ipc_connect(&mut CallCx::on_main(main, &me, &mut h), to) else {
        panic!("a connection")
    };
    u32::try_from(conn).expect("a number")
}

/// The mod's `close()` of an IPC connection.
fn lets_go(s: &Services, main: &MainThread, id: &ModId, conn: u32) {
    let mut h = TestHost::default();
    s.ipc_close(&mut CallCx::on_main(main, id, &mut h), &Value::Int(i64::from(conn))).unwrap();
}

fn says(conn: u32, text: &str) -> NetEvent {
    NetEvent { data: text.as_bytes().to_vec(), ..event(EventKind::Data, conn) }
}

fn closed(conn: u32, reason: &str) -> NetEvent {
    NetEvent { code: 1000, reason: Some(reason.into()), ..event(EventKind::Closed, conn) }
}

/// What comes for a mod whose frame is spent waits for its next one with time left, in order per connection: a socket
/// that opens, hears a message and closes, and a fetch that succeeds, over two such frames. Another mod's comes at once.
#[test]
fn what_comes_for_a_mod_in_a_spent_frame_is_told_in_order_at_its_next() {
    let main = MainThread::for_tests();
    let mut s = with_two(&main);
    let (ws, get) = (opens(&s, &main, "app/net", "wss://x.org"), opens(&s, &main, "app/net", "https://x.org"));
    let other = opens(&s, &main, "app/b", "wss://y.org");
    let mut engine = Engine { spent: vec!["app/net".into()], ..Engine::default() };
    fake::push(event(EventKind::Opened, ws));
    fake::push(NetEvent { status: 200, ..event(EventKind::Opened, get) });
    fake::push(says(get, "body"));
    fake::push(event(EventKind::Opened, other));
    s.net_step(&main, &mut engine);
    assert_eq!(engine.take_told(), ["app/b connected"]);
    fake::push(says(ws, "hi"));
    fake::push(event(EventKind::Closed, get));
    fake::push(closed(ws, "bye"));
    fake::push(says(other, "you"));
    s.net_step(&main, &mut engine);
    assert_eq!(engine.take_told(), ["app/b net-message you"]);
    engine.spent.clear();
    s.net_step(&main, &mut engine);
    let all =
        ["app/net connected", "app/net net-message hi", "app/net fetched String(\"body\")", "app/net net-close bye"];
    assert_eq!(engine.take_told(), all);
    s.net_step(&main, &mut engine);
    assert!(engine.take_told().is_empty(), "each once");
    assert_eq!(s.net.borrow().conns.keys().copied().collect::<Vec<_>>(), [other]);
}

/// A frame spent by one of them keeps the ones after it, and a socket the mod closes meanwhile still hears what came
/// before its end.
#[test]
fn a_frame_a_message_spends_keeps_the_ones_after_it() {
    let main = MainThread::for_tests();
    let mut s = with_net(&main);
    let ws = opens(&s, &main, "app/net", "wss://x.org");
    let mut engine = Engine { spends_at: Some("one"), ..Engine::default() };
    fake::push(event(EventKind::Opened, ws));
    fake::push(says(ws, "one"));
    fake::push(says(ws, "two"));
    s.net_step(&main, &mut engine);
    assert_eq!(engine.take_told(), ["app/net connected", "app/net net-message one"]);
    engine.spent.clear();
    {
        let (me, mut h) = (ModId::new("app/net"), TestHost::default());
        let mut cx = CallCx::on_main(&main, &me, &mut h);
        let conn = Value::Int(i64::from(ws));
        assert_eq!(s.net_send(&mut cx, &conn, &Value::String("me".into())), Ok(Value::Null));
        s.net_close(&mut cx, &conn, 1000, "bye").unwrap();
    }
    assert_eq!((fake::sends().len(), fake::closes().len()), (1, 1));
    fake::push(closed(ws, "bye"));
    s.net_step(&main, &mut engine);
    assert_eq!(engine.take_told(), ["app/net net-message two", "app/net net-close bye"]);
}

#[test]
fn the_engine_gone_is_told_a_spent_mod_at_its_next_frame() {
    let main = MainThread::for_tests();
    let mut s = with_net(&main);
    let (old, new) = (opens(&s, &main, "app/net", "wss://x.org"), opens(&s, &main, "app/net", "wss://y.org"));
    opens(&s, &main, "app/net", "https://x.org");
    let mut engine = Engine::default();
    fake::push(event(EventKind::Opened, old));
    s.net_step(&main, &mut engine);
    assert_eq!(engine.take_told(), ["app/net connected"]);
    engine.spent.push("app/net".into());
    fake::push(event(EventKind::Opened, new));
    fake::push_gone();
    s.net_step(&main, &mut engine);
    assert!(engine.take_told().is_empty());
    assert!(s.net.borrow().gone_until > 0);
    engine.spent.clear();
    s.net_step(&main, &mut engine);
    let told = engine.take_told();
    assert_eq!(told[0], "app/net connected");
    assert_eq!(told.iter().filter(|t| t.starts_with("app/net net-close")).count(), 2, "{told:?}");
    assert_eq!((told.last().map(String::as_str), told.len()), (Some("app/net failed unavailable"), 4), "{told:?}");
    assert!(s.net.borrow().conns.is_empty());
}

#[test]
fn what_waits_for_a_spent_mod_ends_with_it() {
    let main = MainThread::for_tests();
    let mut s = with_net(&main);
    let ws = opens(&s, &main, "app/net", "wss://x.org");
    let mut engine = Engine { spent: vec!["app/net".into()], ..Engine::default() };
    fake::push(event(EventKind::Opened, ws));
    fake::push(says(ws, "hi"));
    s.net_step(&main, &mut engine);
    s.mod_stopped(&main, &ModId::new("app/net"));
    engine.spent.clear();
    s.net_step(&main, &mut engine);
    assert!(engine.take_told().is_empty());
}

/// No new events are taken from the engine while a frame's worth of them waits.
#[test]
fn no_more_is_taken_from_the_engine_while_a_frames_events_wait() {
    let main = MainThread::for_tests();
    let mut s = with_net(&main);
    let ws = opens(&s, &main, "app/net", "wss://x.org");
    let mut engine = Engine { spent: vec!["app/net".into()], ..Engine::default() };
    fake::push(event(EventKind::Opened, ws));
    (0..EVENTS_A_FRAME).for_each(|i| fake::push(says(ws, &i.to_string())));
    s.net_step(&main, &mut engine);
    s.net_step(&main, &mut engine);
    assert!(engine.take_told().is_empty());
    engine.spent.clear();
    s.net_step(&main, &mut engine);
    let told = engine.take_told();
    assert_eq!(told.len(), EVENTS_A_FRAME + 1);
    assert_eq!(told.last(), Some(&format!("app/net net-message {}", EVENTS_A_FRAME - 1)));
    engine.spent.push("app/net".into());
    (0..=EVENTS_A_FRAME).for_each(|_| fake::push(says(ws, "x")));
    s.net_step(&main, &mut engine);
    s.net_step(&main, &mut engine);
    assert!(matches!(engine::poll(), Poll::Event(_)), "one is left with the engine");
    assert_eq!(engine::poll(), Poll::None);
}

/// Another mod's events stay with the engine as long as a frame's worth waits for the first, and come once it has time
/// again, or has stopped.
#[test]
fn another_mods_events_come_once_a_full_row_is_told_or_dropped() {
    for stops in [false, true] {
        let main = MainThread::for_tests();
        let mut s = with_two(&main);
        let (ws, other) = (opens(&s, &main, "app/net", "wss://x.org"), opens(&s, &main, "app/b", "wss://y.org"));
        let mut engine = Engine { spent: vec!["app/net".into()], ..Engine::default() };
        fake::push(event(EventKind::Opened, ws));
        (1..EVENTS_A_FRAME).for_each(|_| fake::push(says(ws, "x")));
        fake::push(event(EventKind::Opened, other));
        s.net_step(&main, &mut engine);
        s.net_step(&main, &mut engine);
        assert!(engine.take_told().is_empty());
        if stops {
            s.mod_stopped(&main, &ModId::new("app/net"));
        } else {
            engine.spent.clear();
        }
        s.net_step(&main, &mut engine);
        let told = engine.take_told();
        assert_eq!(told.len(), if stops { 1 } else { EVENTS_A_FRAME + 1 });
        assert_eq!(told.last().map(String::as_str), Some("app/b connected"));
    }
}

/// The engine gone with the row one short of full, and with it full (then it is heard of a step later): each mod is told
/// the end of each of its connections once, the spent one's two after all that waited for them, in order.
#[test]
fn the_engine_gone_beside_a_full_row_is_told_once() {
    for waits in [EVENTS_A_FRAME - 1, EVENTS_A_FRAME] {
        let main = MainThread::for_tests();
        let mut s = with_two(&main);
        let two = [opens(&s, &main, "app/net", "wss://x.org"), opens(&s, &main, "app/net", "wss://z.org")];
        let other = opens(&s, &main, "app/b", "wss://y.org");
        let mut engine = Engine::default();
        two.iter().chain([&other]).for_each(|c| fake::push(event(EventKind::Opened, *c)));
        s.net_step(&main, &mut engine);
        engine.spent.push("app/net".into());
        (0..waits).for_each(|i| fake::push(says(two[i % 2], &i.to_string())));
        fake::push_gone();
        s.net_step(&main, &mut engine);
        let heard_of = waits < EVENTS_A_FRAME;
        assert_eq!(engine.delivered.len(), usize::from(heard_of), "the other mod's at once");
        assert_eq!(s.net.borrow().waiting.len(), if heard_of { waits + 2 } else { waits });
        engine.spent.clear();
        s.net_step(&main, &mut engine);
        s.net_step(&main, &mut engine);
        let of = |id: &str| -> Vec<_> {
            let mine = engine.delivered.iter().filter(|(to, ..)| to == id);
            mine.map(|(_, kind, args)| (kind.clone(), args[0].clone(), args[1].clone())).collect()
        };
        let ends = |c: u32| ("net-close".to_owned(), Value::Int(i64::from(c)), Value::Int(1006));
        let said =
            |i: usize| ("net-message".to_owned(), Value::Int(i64::from(two[i % 2])), Value::String(i.to_string()));
        let all: Vec<_> = (0..waits).map(said).chain(two.map(ends)).collect();
        assert!(of("app/net") == all, "each once, in order: {:?}", of("app/net"));
        assert_eq!(of("app/b"), [ends(other)]);
        assert!(s.net.borrow().conns.is_empty());
    }
}

/// A mod that closes its IPC connection hears nothing more of it: not what waited out a spent frame, closed before it is
/// told or from a listener in the middle of it, as in a frame with time left.
#[test]
fn an_ipc_connection_closed_by_its_mod_tells_it_no_more() {
    for (spent, in_listener) in [(false, true), (true, true), (true, false)] {
        let main = MainThread::for_tests();
        let mut s = with_ipc(&main);
        fake::set_available(Kind::Ipc, true);
        let live = reaches(&s, &main, "unix:/tmp/d-2");
        let mut engine = Engine { closes_at: in_listener.then_some(("3 bytes", live)), ..Engine::default() };
        if spent {
            engine.spent.push("system/d".into());
        }
        fake::push(event(EventKind::Opened, live));
        fake::push(says(live, "one"));
        fake::push(says(live, "three"));
        fake::push(closed(live, "done"));
        s.net_step(&main, &mut engine);
        if spent {
            assert!(engine.take_told().is_empty());
            engine.spent.clear();
            if !in_listener {
                lets_go(&s, &main, &ModId::new("system/d"), live);
            }
            s.net_step(&main, &mut engine);
        }
        let told = engine.take_told();
        let heard: &[&str] = if in_listener { &["system/d ipc-open", "system/d ipc-data 3 bytes"] } else { &[] };
        assert_eq!(told, heard, "spent: {spent}");
        assert_eq!(fake::closes().len(), 1);
        assert!(s.net.borrow().conns.is_empty());
    }
}

#[test]
fn ipc_waits_out_a_spent_frame_too() {
    let main = MainThread::for_tests();
    let mut s = with_ipc(&main);
    reaches(&s, &main, "unix:/tmp/d-1"); // (no engine: closed at a step)
    fake::set_available(Kind::Ipc, true);
    let live = reaches(&s, &main, "unix:/tmp/d-2");
    let mut engine = Engine { spent: vec!["system/d".into()], ..Engine::default() };
    fake::push(event(EventKind::Opened, live));
    fake::push(says(live, "four"));
    fake::push(closed(live, "done"));
    s.net_step(&main, &mut engine);
    assert!(engine.take_told().is_empty());
    engine.spent.clear();
    s.net_step(&main, &mut engine);
    let told = engine.take_told();
    let of_live: Vec<&str> = told.iter().map(String::as_str).filter(|t| !t.contains("not available")).collect();
    assert_eq!(of_live, ["system/d ipc-open", "system/d ipc-data 4 bytes", "system/d ipc-closed done"]);
    assert_eq!(told.len(), 4, "the one the engine never got, once: {told:?}");
    assert!(s.net.borrow().conns.is_empty());
}

#[test]
fn the_limits_are_the_guides() {
    let Value::Record(l) = Services::net_limits() else { panic!("a record") };
    assert_eq!(l[0], ("connections".into(), Value::Int(8)));
    let Value::Record(l) = Services::ipc_limits() else { panic!("a record") };
    assert_eq!(l[3], ("connectsPer10s".into(), Value::Int(40)));
}

/// B10: the game sends a running mod's grants within its manifest's required network (`ModManifest::network`, the
/// rule the builder bounds it by), so an optional origin granted in the game is not sent and never costs the
/// required ones there.
#[test]
fn an_optional_origin_granted_is_not_sent_and_the_required_ones_are() {
    let main = MainThread::for_tests();
    host_sys::fake::reset();
    let mut s = Services::for_tests(Arc::new(MemDisk::new()));
    let m = manifest(
        r#"{"id":"app/net","name":"Net","version":"1.0.0","api":"0.3","runtime":"js","entry":"main.js","net":["wss://a.org","wss://b.org"],
            "optionalPermissions":["net:wss://b.org"]}"#,
        Reader::Player,
    );
    assert_eq!(m.network(), ["net:wss://a.org"]);
    let id = ModId::new("app/net");
    s.mod_starting(&main, &id, &m, &Grants::from_names(["net:wss://a.org", "net:wss://b.org"]), false);
    let g = s.grant_of(&id);
    assert_eq!(g.origins, ["wss://a.org"], "{g:?}");
    assert!(!g.any && !g.lan);
}

/// A mod's tests, "tests:<id>", reach what their mod may, as its tests in the game do everything else: its grants, its
/// manifest, and its id, the only one the builder knows a manifest by. No more than the mod, and nothing of another's.
#[test]
fn a_mods_tests_reach_what_the_mod_may_and_no_more() {
    let main = MainThread::for_tests();
    host_sys::fake::reset();
    let mut s = Services::for_tests(Arc::new(MemDisk::new()));
    let m = manifest(
        r#"{"id":"app/net","name":"Net","version":"1.0.0","api":"0.3","runtime":"js","entry":"main.js","net":["wss://a.org","wss://b.org"],
            "optionalPermissions":["net:wss://b.org"]}"#,
        Reader::Player,
    );
    let id = ModId::new("app/net");
    s.mod_starting(&main, &id, &m, &Grants::from_names(["net:wss://a.org", "net:wss://b.org"]), false);
    let tests = ModId::new("tests:app/net");
    let g = s.grant_of(&tests);
    assert!(g.origins.is_empty() && !g.any && !g.lan, "no runner: no grant ({g:?})");
    s.perms.get_mut().runner_of("tests:app/net", "app/net", Grants::from_names(["state.write"]));
    let g = s.grant_of(&tests);
    assert_eq!((g.id.as_str(), &g.origins[..]), ("app/net", &["wss://a.org".to_owned()][..]), "{g:?}");
    assert!(!g.any && !g.lan && g.ipc.is_empty());
    assert_eq!(g.origins, s.grant_of(&id).origins, "as the mod");
    // (another mod's tests: nothing of this one's)
    assert!(s.grant_of(&ModId::new("tests:app/other")).origins.is_empty());
}

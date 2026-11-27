//! Catalog: Extensions and WebSocket.

mod backend_extensions {
    use plover_backend::extensions::App;
    use plover_backend::settings::Settings;

    #[test]
    fn saves_changes_and_forgets() {
        let mut settings = Settings::in_memory();
        let mut a = App {
            id: "00aa".into(),
            name: "FalcoType".into(),
            origin: String::new(),
            key_hash: "ff".into(),
            allow_strokes: true,
            allow_output: true,
            allow_mute: true,
            enabled: true,
            created_at: 5,
            last_seen_at: None,
        };
        settings.save_app(&a).unwrap();
        a.allow_mute = false;
        a.last_seen_at = Some(9);
        settings.save_app(&a).unwrap();
        assert_eq!(settings.apps().unwrap(), vec![a.clone()]);
        settings.forget_app(&a.id).unwrap();
        assert!(settings.apps().unwrap().is_empty());
    }
}

mod frame {
    use plover_frontend::extensions::socket::frame::*;

    const MASK: Option<[u8; 4]> = Some([0x37, 0xfa, 0x21, 0x3d]);

    fn back(bytes: &[u8], masked: bool) -> Result<Frame, Fault> {
        read(&mut &bytes[..], 1 << 16, masked)
    }

    #[test]
    fn reads_what_it_writes() {
        // RFC 6455 §5.7: a masked "Hello".
        assert_eq!(encode(TEXT, b"Hello", MASK), [0x81, 0x85, 0x37, 0xfa, 0x21, 0x3d, 0x7f, 0x9f, 0x4d, 0x51, 0x58]);
        assert_eq!(encode(TEXT, b"Hello", None), [0x81, 0x05, 0x48, 0x65, 0x6c, 0x6c, 0x6f]);
        for len in [0, 125, 126, 65535, 65536] {
            let text = "x".repeat(len);
            assert_eq!(read(&mut &encode(TEXT, text.as_bytes(), MASK)[..], 1 << 17, true).unwrap(), Frame::Text(text));
        }
        assert_eq!(back(&encode(PING, b"hi", MASK), true).unwrap(), Frame::Ping(b"hi".to_vec()));
        assert_eq!(back(&close(4001, "Unknown key", MASK), true).unwrap(), Frame::Close(Some(4001)));
        assert_eq!(back(&close(1000, &"é".repeat(100), None), false).unwrap(), Frame::Close(Some(1000)));
    }

    #[test]
    fn refuses_what_it_does_not_take() {
        let code = |r: Result<Frame, Fault>| match r {
            Err(Fault::Close(code)) => code,
            other => panic!("{other:?}"),
        };
        assert_eq!(code(back(&encode(TEXT, b"x", None), true)), 1002, "a client must mask");
        assert_eq!(code(back(&encode(0x2, b"x", MASK), true)), 1003, "binary");
        let mut piece = encode(TEXT, b"x", MASK);
        piece[0] &= 0x7F;
        assert_eq!(code(back(&piece, true)), 1003, "a piece of a message");
        assert_eq!(code(read(&mut &encode(TEXT, &[b'x'; 100], MASK)[..], 99, true)), 1009);
        assert_eq!(code(back(&encode(TEXT, &[0xff, 0xfe], MASK), true)), 1007);
        assert_eq!(code(back(&encode(0x3, b"", MASK), true)), 1002, "unknown opcode");
        assert!(matches!(back(&encode(TEXT, b"Hel", MASK)[..6], true), Err(Fault::Io(_))));
    }
}

mod handshake {
    use plover_frontend::extensions::socket::handshake::*;

    const REQUEST: &str = "GET /chat HTTP/1.1\r\nHost: 127.0.0.1:8765\r\nUpgrade: websocket\r\nConnection: keep-alive, Upgrade\r\n\
        Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n";

    #[test]
    fn upgrades_and_refuses() {
        assert_eq!(accept_key("dGhlIHNhbXBsZSBub25jZQ=="), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=", "RFC 6455's own example");
        let request = parse(REQUEST).unwrap();
        assert_eq!((request.host.as_str(), request.origin.as_deref()), ("127.0.0.1:8765", None));
        assert!(switching(&request).contains("Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n"));

        let origin = REQUEST.replace("Host:", "Origin: https://example.org\r\nHost:");
        assert_eq!(parse(&origin).unwrap().origin.as_deref(), Some("https://example.org"));
        assert_eq!(parse(&REQUEST.replace("Version: 13", "Version: 8")).unwrap_err().status, 426);
        assert_eq!(parse(&REQUEST.replace("Upgrade: websocket", "Upgrade: h2c")).unwrap_err().status, 400);
        assert_eq!(parse(&REQUEST.replace("GET", "POST")).unwrap_err().status, 400);
        assert_eq!(parse(&REQUEST.replace("dGhlIHNhbXBsZSBub25jZQ==", "short")).unwrap_err().status, 400);

        assert!(is_local_host("127.0.0.1:8765", 8765) && is_local_host("LOCALHOST:8765", 8765));
        assert!(!is_local_host("evil.example:8765", 8765) && !is_local_host("127.0.0.1:9000", 8765));

        let mut read = REQUEST.as_bytes();
        assert_eq!(read_request(&mut read).unwrap().as_deref(), Some(REQUEST));
        let long = format!("GET / HTTP/1.1\r\nX: {}\r\n\r\n", "a".repeat(MAX_REQUEST));
        assert_eq!(read_request(&mut long.as_bytes()).unwrap(), None);
    }
}

mod hash {
    use plover_frontend::extensions::socket::hash::*;

    #[test]
    fn known_answers() {
        assert_eq!(hex(&sha1(b"abc")), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(hex(&sha1(b"")), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(hex(&sha256(b"abc")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(hex(&sha256(b"")), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        let long = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
        assert_eq!(hex(&sha256(long)), "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1");
        assert_eq!(hex(&sha1(long)), "84983e441c3bd26ebaae4aa1f95129e5e54670f1");
        let million = vec![b'a'; 1_000_000];
        assert_eq!(hex(&sha256(&million)), "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0");
        assert_eq!(hex(&sha1(&million)), "34aa973cd4c4daa4f61eeb2bdbad27316534016f");
        for (text, encoded) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("fooba", "Zm9vYmE="), ("foobar", "Zm9vYmFy")] {
            assert_eq!(base64(text.as_bytes()), encoded);
        }
        assert!(same(b"abc", b"abc") && !same(b"abc", b"abd") && !same(b"ab", b"abc"));
    }
}

mod end_to_end {
    //! The extensions' WebSocket end to end (`ALL_md/websocket.md`): a practice
    //! app pairs, the user allows it through the console, and it hears strokes,
    //! asks for practice mute, and is paused and forgotten.

    use std::io::Write;
    use std::net::{TcpListener, TcpStream};
    use std::time::{Duration, Instant};

    use plover_console::hook::Link;
    use plover_frontend::extensions::socket::frame::{self, Frame};
    use plover_frontend::extensions::socket::handshake;
    use plover_frontend::hook::Hook;
    use plover_frontend::reader::{self, Value};
    use plover_tests::{console, done};

    const WORDS: &[(&str, &str)] = &[("plover/main.json", r#"{"KAT": "cat"}"#)];
    const KAT: [&str; 3] = ["KeyS", "KeyC", "KeyP"];

    /// Waits until `ext` shows `what`.
    fn ext_shows(link: &Link, what: &str) -> String {
        let started = Instant::now();
        loop {
            let data = done(link, "ext").data;
            if data.contains(what) {
                return data;
            }
            assert!(started.elapsed() < Duration::from_secs(10), "ext never showed {what}: {data}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn text(value: &Value, key: &str) -> String {
        value.get(key).and_then(Value::as_str).unwrap_or_default().to_owned()
    }

    /// A practice app, as the test plays it.
    struct App(TcpStream);

    /// Opens the WebSocket: the app, or the HTTP status line that refused it.
    fn open(port: u16, host: &str, origin: Option<&str>) -> Result<App, String> {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let origin = origin.map(|o| format!("Origin: {o}\r\n")).unwrap_or_default();
        let request = format!(
            "GET / HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n{origin}\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).unwrap();
        let answer = handshake::read_request(&mut stream).unwrap().unwrap();
        let status = answer.lines().next().unwrap().to_owned();
        if status.starts_with("HTTP/1.1 101") && answer.contains("s3pPLMBiTxaQ9kYGzzhZRbK+xOo=") { Ok(App(stream)) } else { Err(status) }
    }

    impl App {
        fn send(&mut self, json: &str) {
            self.0.write_all(&frame::encode(frame::TEXT, json.as_bytes(), Some([1, 2, 3, 4]))).unwrap();
        }

        fn hello(&mut self, name: &str, key_or_code: &str, value: &str) {
            self.send(&format!(r#"{{"type":"hello","v":1,"app":"{name}","{key_or_code}":"{value}"}}"#));
        }

        /// The next message, pings skipped. `Err` with the close code.
        fn next(&mut self) -> Result<Value, Option<u16>> {
            loop {
                match frame::read(&mut self.0, 1 << 20, false) {
                    Ok(Frame::Text(text)) => return Ok(reader::parse(&text).unwrap()),
                    Ok(Frame::Close(code)) => return Err(code),
                    Ok(_) => {}
                    Err(e) => panic!("the socket broke: {e:?}"),
                }
            }
        }

        /// The next message of this type; others go by.
        fn wait(&mut self, kind: &str) -> Value {
            loop {
                let message = self.next().unwrap_or_else(|code| panic!("closed with {code:?} while waiting for {kind}"));
                if message.get("type").and_then(Value::as_str) == Some(kind) {
                    return message;
                }
            }
        }

        /// The close code it ends with.
        fn closed(&mut self) -> Option<u16> {
            loop {
                if let Err(code) = self.next() {
                    return code;
                }
            }
        }
    }

    #[test]
    fn an_app_pairs_hears_strokes_and_mutes() {
        let mut hook = Hook::new("ext", WORDS);
        hook.start_app();
        let link = console(&hook);
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        done(&link, &format!("ext port {port}"));
        done(&link, "ext on");
        ext_shows(&link, r#""listening":true"#);
        let host = format!("127.0.0.1:{port}");

        // Only this computer's own name, and only paired pages.
        assert_eq!(open(port, &format!("evil.example:{port}"), None).err().as_deref(), Some("HTTP/1.1 403 Forbidden"));
        assert_eq!(open(port, &host, Some("https://evil.example")).err().as_deref(), Some("HTTP/1.1 403 Forbidden"));
        let mut stranger = open(port, &host, None).unwrap();
        stranger.hello("X", "key", &"0".repeat(64));
        assert_eq!(stranger.closed(), Some(4001));

        // A wrong code, then the right one, and the user allows it.
        let code = text(&reader::parse(&done(&link, "ext pair").data).unwrap(), "code");
        let mut guess = open(port, &host, None).unwrap();
        guess.hello("X", "code", "0000-0000");
        assert_eq!(guess.closed(), Some(4002));
        let pairing = std::thread::spawn({
            let (host, code) = (host.clone(), code.to_lowercase());
            move || {
                let mut app = open(port, &host, None).unwrap();
                app.hello("FalcoType", "code", &code);
                let paired = app.wait("paired");
                let welcome = app.wait("welcome");
                assert_eq!(text(&welcome, "appId"), text(&paired, "appId"));
                (app, text(&paired, "key"), text(&paired, "appId"))
            }
        });
        ext_shows(&link, r#""asking":{"app":"FalcoType""#);
        assert!(hook.screens().iter().any(|e| e.starts_with("pair asked FalcoType")), "{:?}", hook.screens());
        done(&link, "ext approve");
        let (mut app, key, id) = pairing.join().unwrap();
        assert_eq!(key.len(), 64);
        assert!(ext_shows(&link, r#""connected":true"#).contains(r#""pending":null"#), "the code is used up");

        // A stroke, then what it typed, under the same id.
        hook.press(&KAT);
        assert_eq!(hook.take_typed().trim(), "cat");
        let stroke = app.wait("stroke");
        assert_eq!(text(&stroke, "outline"), "KAT");
        assert_eq!(stroke.get("keys").map(Value::to_json).as_deref(), Some(r#"["K-","A-","-T"]"#));
        let output = app.wait("output");
        assert_eq!(output.get("id"), stroke.get("id"));
        assert!(output.to_json().contains("cat") && output.to_json().contains(r#""muted":false"#), "{}", output.to_json());

        // Practice mute: translated and heard, never typed.
        app.send(r#"{"type":"mute_os","req":"m1","muted":true}"#);
        let reply = app.wait("reply");
        assert_eq!((text(&reply, "req"), reply.get("muted").and_then(Value::as_bool)), ("m1".into(), Some(true)));
        hook.press(&KAT);
        assert_eq!(hook.take_typed(), "", "muted");
        let output = app.wait("output");
        assert!(output.to_json().contains(r#""muted":true"#) && output.to_json().contains("cat"), "{}", output.to_json());
        app.send(r#"{"type":"lookup","req":"l","text":"cat"}"#);
        assert!(app.wait("reply").to_json().contains("KAT"));

        // Gone: the mute goes with it.
        drop(app);
        ext_shows(&link, r#""muted":false"#);
        hook.press(&KAT);
        assert_eq!(hook.take_typed().trim(), "cat");

        // The key signs in again. Permissions reach it live; pausing closes it;
        // forgetting ends the key.
        let mut again = open(port, &host, None).unwrap();
        again.hello("FalcoType", "key", &key);
        again.wait("welcome");
        done(&link, "ext allow falcotype mute off");
        assert!(again.wait("allow").to_json().contains(r#""mute":false"#));
        again.send(r#"{"type":"mute_os","muted":true}"#);
        assert!(text(&again.wait("reply"), "error").starts_with("Not allowed"));
        done(&link, &format!("ext pause {id}"));
        assert_eq!(again.closed(), Some(4003));
        done(&link, &format!("ext forget {id}"));
        let mut forgotten = open(port, &host, None).unwrap();
        forgotten.hello("FalcoType", "key", &key);
        assert_eq!(forgotten.closed(), Some(4001));

        // The user can say no.
        let code = text(&reader::parse(&done(&link, "ext pair").data).unwrap(), "code");
        let asking = std::thread::spawn(move || {
            let mut app = open(port, &format!("localhost:{port}"), None).unwrap();
            app.hello("Drill", "code", &code);
            app.closed()
        });
        ext_shows(&link, r#""asking":{"app":"Drill""#);
        done(&link, "ext deny");
        assert_eq!(asking.join().unwrap(), Some(4006));
        assert!(ext_shows(&link, r#""apps":[]"#).contains(r#""asking":null"#));

        done(&link, "ext off");
        assert!(TcpStream::connect(("127.0.0.1", port)).is_err(), "the port is closed");
    }
}
